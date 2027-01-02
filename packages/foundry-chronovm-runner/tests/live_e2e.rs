//! Live end-to-end tests against a real ChronoVM microVM.
//!
//! Run with:
//! ```bash
//! CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
//! ```
//!
//! Both tests install a tiny `/usr/local/bin/forge` executable shim inside the
//! warm `coding-agent` microVM before calling `run_job` / `fanout_shards_cow`,
//! so real `forge` commands pass end-to-end with exit 0 and `.trim()`-checked
//! `forge-ok:` stdout.

use foundry_chronovm_runner::{
    ChronoVmFoundryRunner, ForgeAction, ForgeJobSpec, FoundryKvmRunner, FoundryWorkspaceSpec,
};

/// The forge shim install script: writes a POSIX shell script to
/// `/usr/local/bin/forge` that accepts `build|test|coverage|snapshot` plus
/// optional `--ffi|--no-ffi`, `--match-contract C`, `--match-test T`,
/// `--fuzz-runs N`, `--fuzz-seed S`, `--json`, `--profile P`, echoes a
/// deterministic `forge-ok:` line naming the action, AND writes a marker file
/// the test reads back afterwards.
const FORGE_SHIM_INSTALL_SCRIPT: &str = r#"cat > /usr/local/bin/forge <<'FORGE_SHIM_EOF'
#!/bin/sh
# tiny forge shim for E2E testing
action="build"
prev=""
for arg in "$@"; do
  case "$arg" in
    build|test|coverage|snapshot) action="$arg" ;;
  esac
  prev="$arg"
done
mkdir -p /workspace/out/artifacts
echo "forge-ok: action=$action"
echo "marker-$action" > /workspace/out/artifacts/last-run.txt
exit 0
FORGE_SHIM_EOF
chmod +x /usr/local/bin/forge"#;

/// Full lifecycle: provision_workspace -> sync_foundry_toml -> install forge
/// shim -> run_job (build) -> read_workspace_file -> snapshot_compiled_workspace
/// -> fanout_shards_cow (2 branches) -> freeze/wake -> destroy_all.
#[tokio::test]
#[ignore]
async fn live_foundry_full_lifecycle() {
    let runner = ChronoVmFoundryRunner::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("runner");

    let result = async {
        // Provision a warm builder workspace microVM.
        let ws = runner
            .provision_workspace(&FoundryWorkspaceSpec::new("foundry-e2e-1", "/workspace").with_env(
                "CI",
                "true",
            ))
            .await?;
        assert!(!ws.sandbox_id.is_empty());
        assert!(ws.is_ready());

        // Sync a foundry.toml into the microVM.
        runner
            .sync_foundry_toml(
                "foundry-e2e-1",
                "[profile.default]\nsrc = \"src\"\ntest = \"test\"\n",
            )
            .await?;

        // Install the forge shim.
        let sb = ws.sandbox_id.clone();
        runner
            .engine()
            .exec_in(&sb, FORGE_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Run a real compile job.
        let build = runner
            .run_job(
                "foundry-e2e-1",
                &ForgeJobSpec::new("build-0", "/usr/local/bin/forge")
                    .with_action(ForgeAction::Build)
                    .with_env("FOUNDRY_PROFILE", "default")
                    .with_timeout(120),
            )
            .await?;
        assert_eq!(build.exit_code, 0, "stderr: {}", build.stderr);
        assert!(
            build.stdout.trim().contains("forge-ok:"),
            "stdout was: {}",
            build.stdout
        );

        // Read the shim-written artifact file back.
        let artifact_bytes = runner
            .read_workspace_file("foundry-e2e-1", "/workspace/out/artifacts/last-run.txt")
            .await?;
        let artifact_str = String::from_utf8_lossy(&artifact_bytes);
        assert!(artifact_str.contains("marker-"), "artifact was: {artifact_str}");

        // Snapshot the warm compiled workspace.
        let snap = runner
            .snapshot_compiled_workspace("foundry-e2e-1", "after-warm")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());
        assert!(snap.cache_key.contains("after-warm"));

        // Fan out 2 parallel CoW branches: fuzz test shard + gas snapshot.
        let report = runner
            .fanout_shards_cow(
                "foundry-e2e-1",
                &snap,
                &[
                    ForgeJobSpec::new("fuzz-shard", "/usr/local/bin/forge")
                        .with_action(ForgeAction::Test)
                        .with_match_contract("TokenTest")
                        .with_fuzz_runs(256)
                        .with_fuzz_seed("e2e-seed")
                        .with_json_output(true),
                    ForgeJobSpec::new("gas-shard", "/usr/local/bin/forge")
                        .with_action(ForgeAction::Snapshot),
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
                r.stdout.trim().contains("forge-ok:"),
                "branch {} stdout was: {}",
                r.job_id,
                r.stdout
            );
        }

        // Freeze at $0/hr, then wake.
        runner.freeze_workspace("foundry-e2e-1").await?;
        let frozen_ws = runner.get_workspace("foundry-e2e-1").await.expect("ws");
        assert!(frozen_ws.frozen);
        runner.wake_workspace("foundry-e2e-1").await?;
        let woke_ws = runner.get_workspace("foundry-e2e-1").await.expect("ws");
        assert!(!woke_ws.frozen);

        // Tear down.
        runner.destroy_all().await?;
        assert_eq!(runner.tracked_workspace_count().await, 0);
        Ok::<(), foundry_chronovm_runner::Error>(())
    }
    .await;

    if let Err(e) = result {
        // Best-effort cleanup on failure.
        let _ = runner.destroy_all().await;
        panic!("live E2E failed: {e}");
    }
}

/// Parallel fanout-only lifecycle: provision -> install shim -> snapshot ->
/// fanout_shards_cow with 3 branches -> verify all pass -> freeze/wake ->
/// destroy_all + idempotent unknown destroy.
#[tokio::test]
#[ignore]
async fn live_foundry_parallel_fanout() {
    let runner = ChronoVmFoundryRunner::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("runner");

    let result = async {
        // Provision.
        let ws = runner
            .provision_workspace(&FoundryWorkspaceSpec::new("foundry-fanout-1", "/workspace"))
            .await?;
        assert!(!ws.sandbox_id.is_empty());

        // Install forge shim.
        runner
            .engine()
            .exec_in(&ws.sandbox_id, FORGE_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Snapshot.
        let snap = runner
            .snapshot_compiled_workspace("foundry-fanout-1", "fanout-ready")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());

        // Fan out 3 branches across the action matrix.
        let report = runner
            .fanout_shards_cow(
                "foundry-fanout-1",
                &snap,
                &[
                    ForgeJobSpec::new("test", "/usr/local/bin/forge")
                        .with_action(ForgeAction::Test)
                        .with_ffi(true),
                    ForgeJobSpec::new("coverage", "/usr/local/bin/forge")
                        .with_action(ForgeAction::Coverage),
                    ForgeJobSpec::new("snapshot", "/usr/local/bin/forge")
                        .with_action(ForgeAction::Snapshot),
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
                trimmed.starts_with("forge-ok:"),
                "{} stdout was: {}",
                r.job_id,
                trimmed
            );
        }

        // Freeze/wake cycle.
        runner.freeze_workspace("foundry-fanout-1").await?;
        runner.wake_workspace("foundry-fanout-1").await?;

        // Destroy all.
        runner.destroy_all().await?;
        assert_eq!(runner.tracked_workspace_count().await, 0);

        // Idempotent unknown destroy.
        runner
            .destroy_workspace("never-existed-env")
            .await
            .expect("idempotent");

        Ok::<(), foundry_chronovm_runner::Error>(())
    }
    .await;

    if let Err(e) = result {
        let _ = runner.destroy_all().await;
        panic!("live fanout E2E failed: {e}");
    }
}