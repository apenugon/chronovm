//! Live end-to-end tests against a real ChronoVM microVM.
//!
//! Run with:
//! ```bash
//! CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
//! ```
//!
//! Both tests install a tiny `/usr/local/bin/deno` executable shim inside
//! the warm `coding-agent` microVM before calling `run_job` /
//! `fanout_jobs_cow`, so real job commands pass end-to-end with exit 0,
//! `.trim()`-checked stdout, and an artifact file read back afterwards.

use deno_chronovm_sandbox::{
    ChronoVmDenoSandbox, DenoJobSpec, DenoKvmSandbox, DenoPermissionSet, DenoSubcommand,
    DenoWorkspaceSpec,
};

/// The deno shim install script: writes a POSIX shell script to
/// `/usr/local/bin/deno` that accepts `<subcommand> [flags] <entrypoint>
/// [args]`, echoes a deterministic `deno-ok:` success line, AND writes an
/// artifact marker file the test reads back afterwards.
const DENO_SHIM_INSTALL_SCRIPT: &str = r#"cat > /usr/local/bin/deno <<'DENO_SHIM_EOF'
#!/bin/sh
# tiny deno shim for E2E testing
sub="$1"
entry="unknown"
for arg in "$@"; do
  case "$arg" in
    main.ts|mod_test.ts|bench.ts) entry="$arg" ;;
  esac
done
mkdir -p /workspace/out
echo "deno-ok: sub=$sub entry=$entry"
echo "marker-$sub-$entry" > /workspace/out/last-run.txt
exit 0
DENO_SHIM_EOF
chmod +x /usr/local/bin/deno"#;

/// Full lifecycle: provision_workspace -> sync_deno_json -> install deno
/// shim -> run_job -> read_workspace_file -> snapshot_deno_dir ->
/// fanout_jobs_cow (2 branches) -> freeze/wake -> destroy_all.
#[tokio::test]
#[ignore]
async fn live_deno_full_lifecycle() {
    let sandbox = ChronoVmDenoSandbox::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("sandbox");

    let result = async {
        // Provision a warm sandbox workspace microVM.
        let ws = sandbox
            .provision_workspace(&DenoWorkspaceSpec::new("deno-e2e-1", "/workspace").with_env(
                "CI",
                "true",
            ))
            .await?;
        assert!(!ws.sandbox_id.is_empty());
        assert!(ws.is_ready());

        // Sync a deno.json into the microVM.
        sandbox
            .sync_deno_json(
                "deno-e2e-1",
                r#"{"tasks":{"test":"deno test"}}"#,
            )
            .await?;

        // Install the deno shim.
        let sb = ws.sandbox_id.clone();
        sandbox
            .engine()
            .exec_in(&sb, DENO_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Run a real least-privilege job.
        let outcome = sandbox
            .run_job(
                "deno-e2e-1",
                &DenoJobSpec::new(
                    "run-main",
                    DenoSubcommand::Run,
                    "main.ts",
                )
                .with_runner_cmd("/usr/local/bin/deno")
                .with_permissions(
                    DenoPermissionSet::none()
                        .with_read(vec!["/workspace".to_string()]),
                )
                .with_env("DENO_DIR", "/workspace/.deno")
                .with_timeout(120),
            )
            .await?;
        assert_eq!(outcome.exit_code, 0, "stderr: {}", outcome.stderr);
        assert!(
            outcome.stdout.trim().contains("deno-ok:"),
            "stdout was: {}",
            outcome.stdout
        );
        assert_eq!(outcome.subcommand, DenoSubcommand::Run);

        // Read the shim-written artifact file back.
        let artifact_bytes = sandbox
            .read_workspace_file("deno-e2e-1", "/workspace/out/last-run.txt")
            .await?;
        let artifact_str = String::from_utf8_lossy(&artifact_bytes);
        assert!(
            artifact_str.contains("marker-run-main.ts"),
            "artifact was: {artifact_str}"
        );

        // Snapshot the warm DENO_DIR cache.
        let snap = sandbox
            .snapshot_deno_dir("deno-e2e-1", "after-warm")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());
        assert!(snap.cache_key.contains("after-warm"));

        // Fan out 2 parallel CoW branches: test shards.
        let report = sandbox
            .fanout_jobs_cow(
                "deno-e2e-1",
                &snap,
                &[
                    DenoJobSpec::new("shard-a", DenoSubcommand::Test, "mod_test.ts")
                        .with_runner_cmd("/usr/local/bin/deno"),
                    DenoJobSpec::new("shard-b", DenoSubcommand::Bench, "bench.ts")
                        .with_runner_cmd("/usr/local/bin/deno")
                        .with_arg("--no-check"),
                ],
            )
            .await?;
        assert_eq!(report.outcomes.len(), 2);
        assert_eq!(report.passed, 2, "both fanout branches must pass");
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        for r in &report.outcomes {
            assert!(r.is_success(), "branch {} failed: {}", r.job_id, r.stderr);
            assert!(
                r.stdout.trim().contains("deno-ok:"),
                "branch {} stdout was: {}",
                r.job_id,
                r.stdout
            );
        }

        // Freeze at $0/hr, then wake.
        sandbox.freeze_workspace("deno-e2e-1").await?;
        let frozen_ws = sandbox.get_workspace("deno-e2e-1").await.expect("ws");
        assert!(frozen_ws.frozen);
        sandbox.wake_workspace("deno-e2e-1").await?;
        let woke_ws = sandbox.get_workspace("deno-e2e-1").await.expect("ws");
        assert!(!woke_ws.frozen);

        // Tear down.
        sandbox.destroy_all().await?;
        assert_eq!(sandbox.tracked_workspace_count().await, 0);
        Ok::<(), deno_chronovm_sandbox::Error>(())
    }
    .await;

    if let Err(e) = result {
        // Best-effort cleanup on failure.
        let _ = sandbox.destroy_all().await;
        panic!("live E2E failed: {e}");
    }
}

/// Parallel fanout-only lifecycle: provision -> install shim -> snapshot ->
/// fanout_jobs_cow with 3 branches -> verify all pass -> freeze/wake ->
/// destroy_all + idempotent unknown destroy.
#[tokio::test]
#[ignore]
async fn live_deno_parallel_fanout() {
    let sandbox = ChronoVmDenoSandbox::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("sandbox");

    let result = async {
        // Provision.
        let ws = sandbox
            .provision_workspace(&DenoWorkspaceSpec::new("deno-fanout-1", "/workspace"))
            .await?;
        assert!(!ws.sandbox_id.is_empty());

        // Install deno shim.
        sandbox
            .engine()
            .exec_in(&ws.sandbox_id, DENO_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Snapshot.
        let snap = sandbox
            .snapshot_deno_dir("deno-fanout-1", "fanout-ready")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());

        // Fan out 3 branches across subcommand/shard matrix.
        let report = sandbox
            .fanout_jobs_cow(
                "deno-fanout-1",
                &snap,
                &[
                    DenoJobSpec::new("test-a", DenoSubcommand::Test, "mod_test.ts")
                        .with_runner_cmd("/usr/local/bin/deno"),
                    DenoJobSpec::new("test-b", DenoSubcommand::Test, "main.ts")
                        .with_runner_cmd("/usr/local/bin/deno"),
                    DenoJobSpec::new("bench", DenoSubcommand::Bench, "bench.ts")
                        .with_runner_cmd("/usr/local/bin/deno"),
                ],
            )
            .await?;
        assert_eq!(report.outcomes.len(), 3);
        assert_eq!(report.passed, 3);
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        for r in &report.outcomes {
            assert!(r.is_success(), "{} failed: {}", r.job_id, r.stderr);
            let trimmed = r.stdout.trim();
            assert!(
                trimmed.starts_with("deno-ok:"),
                "{} stdout was: {}",
                r.job_id,
                trimmed
            );
        }

        // Freeze/wake cycle.
        sandbox.freeze_workspace("deno-fanout-1").await?;
        sandbox.wake_workspace("deno-fanout-1").await?;

        // Destroy all.
        sandbox.destroy_all().await?;
        assert_eq!(sandbox.tracked_workspace_count().await, 0);

        // Idempotent unknown destroy.
        sandbox
            .destroy_workspace("never-existed-env")
            .await
            .expect("idempotent");

        Ok::<(), deno_chronovm_sandbox::Error>(())
    }
    .await;

    if let Err(e) = result {
        let _ = sandbox.destroy_all().await;
        panic!("live fanout E2E failed: {e}");
    }
}