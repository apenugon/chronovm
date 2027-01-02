//! Live end-to-end tests against a real ChronoVM microVM.
//!
//! Run with:
//! ```bash
//! CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
//! ```
//!
//! Both tests install a tiny `/usr/local/bin/biome` executable shim inside the
//! warm `coding-agent` microVM before calling `run_check` /
//! `fanout_shards_cow`, so real `biome check|lint|format|ci` commands pass
//! end-to-end with exit 0 and `.trim()`-checked stdout.

use biome_chronovm_check::{
    BiomeCheckSpec, BiomeKvmRunner, BiomeMode, BiomeWorkspaceSpec, ChronoVmBiomeRunner,
};

/// The biome shim: a POSIX shell script that accepts `biome check|lint|format|ci
/// [flags] paths...` and echoes a deterministic success line naming the mode.
#[allow(dead_code)]
const BIOME_SHIM: &str = r#"#!/bin/sh
# tiny biome shim for E2E testing
mode=""
for arg in "$@"; do
  case "$arg" in
    check|lint|format|ci) mode="$arg"; break ;;
  esac
done
if [ -n "$mode" ]; then
  echo "biome-run-ok: $mode"
  exit 0
fi
echo "biome-shim: unsupported invocation: $*"
exit 1
"#;

const SHIM_INSTALL_SCRIPT: &str = r#"cat > /usr/local/bin/biome <<'BIOME_SHIM_EOF'
#!/bin/sh
mode=""
for arg in "$@"; do
  case "$arg" in
    check|lint|format|ci) mode="$arg"; break ;;
  esac
done
if [ -n "$mode" ]; then
  echo "biome-run-ok: $mode"
  exit 0
fi
echo "biome-shim: unsupported invocation: $*"
exit 1
BIOME_SHIM_EOF
chmod +x /usr/local/bin/biome"#;

/// Full lifecycle: provision_workspace -> sync_biome_config -> install biome
/// shim -> run_check -> read_workspace_file -> snapshot_workspace ->
/// fanout_shards_cow (2 branches) -> freeze/wake -> destroy_all.
#[tokio::test]
#[ignore]
async fn live_biome_full_lifecycle() {
    let runner = ChronoVmBiomeRunner::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("runner");

    let result = async {
        // Provision a warm workspace microVM.
        let ws = runner
            .provision_workspace(
                &BiomeWorkspaceSpec::new("biome-e2e-1", "/workspace")
                    .with_env("CI", "true"),
            )
            .await?;
        assert!(!ws.sandbox_id.is_empty());
        assert!(ws.is_ready());

        // Sync a biome.json into the microVM.
        runner
            .sync_biome_config(
                "biome-e2e-1",
                r#"{"linter":{"enabled":true},"formatter":{"enabled":true}}"#,
            )
            .await?;

        // Install the biome shim.
        let sb = ws.sandbox_id.clone();
        runner
            .engine()
            .exec_in(&sb, SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Run a real `biome check`.
        let outcome = runner
            .run_check(
                "biome-e2e-1",
                &BiomeCheckSpec::new("shard-0", BiomeMode::Check, vec!["src".into()])
                    .with_env("BIOME_ENV", "remote-kvm")
                    .with_timeout(60),
            )
            .await?;
        assert_eq!(outcome.exit_code, 0, "stderr: {}", outcome.stderr);
        assert!(
            outcome.stdout.trim().contains("biome-run-ok: check"),
            "stdout was: {}",
            outcome.stdout
        );

        // Read the biome.json back.
        let config_bytes = runner
            .read_workspace_file("biome-e2e-1", "/workspace/biome.json")
            .await?;
        let config_str = String::from_utf8_lossy(&config_bytes);
        assert!(
            config_str.contains("linter"),
            "biome.json was: {config_str}"
        );

        // Snapshot the warm workspace.
        let snap = runner
            .snapshot_workspace("biome-e2e-1", "after-sync")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());
        assert!(snap.cache_key.contains("after-sync"));

        // Fan out 2 parallel CoW branches.
        let report = runner
            .fanout_shards_cow(
                "biome-e2e-1",
                &snap,
                &[
                    BiomeCheckSpec::new(
                        "lint-core",
                        BiomeMode::Lint,
                        vec!["packages/core".into()],
                    ),
                    BiomeCheckSpec::new(
                        "fmt-web",
                        BiomeMode::Format,
                        vec!["packages/web".into()],
                    ),
                ],
            )
            .await?;
        assert_eq!(report.outcomes.len(), 2);
        assert_eq!(report.passed, 2, "both fanout branches must pass");
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        for r in &report.outcomes {
            assert!(r.is_success(), "branch {} failed: {}", r.shard_id, r.stderr);
            assert!(
                r.stdout.trim().contains("biome-run-ok:"),
                "branch {} stdout was: {}",
                r.shard_id,
                r.stdout
            );
        }

        // Freeze at $0/hr, then wake.
        runner.freeze_workspace("biome-e2e-1").await?;
        let frozen_ws = runner.get_workspace("biome-e2e-1").await.expect("ws");
        assert!(frozen_ws.frozen);
        runner.wake_workspace("biome-e2e-1").await?;
        let woke_ws = runner.get_workspace("biome-e2e-1").await.expect("ws");
        assert!(!woke_ws.frozen);

        // Tear down.
        runner.destroy_all().await?;
        assert_eq!(runner.tracked_workspace_count().await, 0);
        Ok::<(), biome_chronovm_check::Error>(())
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
async fn live_biome_parallel_fanout() {
    let runner = ChronoVmBiomeRunner::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("runner");

    let result = async {
        // Provision.
        let ws = runner
            .provision_workspace(&BiomeWorkspaceSpec::new("biome-fanout-1", "/workspace"))
            .await?;
        assert!(!ws.sandbox_id.is_empty());

        // Install biome shim.
        runner
            .engine()
            .exec_in(&ws.sandbox_id, SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Snapshot.
        let snap = runner
            .snapshot_workspace("biome-fanout-1", "fanout-ready")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());

        // Fan out 3 branches across monorepo package shards.
        let report = runner
            .fanout_shards_cow(
                "biome-fanout-1",
                &snap,
                &[
                    BiomeCheckSpec::new("lint", BiomeMode::Lint, vec!["packages/core".into()]),
                    BiomeCheckSpec::new("format", BiomeMode::Format, vec!["packages/web".into()]),
                    BiomeCheckSpec::new("ci", BiomeMode::Ci, vec![".".into()]),
                ],
            )
            .await?;
        assert_eq!(report.outcomes.len(), 3);
        assert_eq!(report.passed, 3);
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        for r in &report.outcomes {
            assert!(r.is_success(), "{} failed: {}", r.shard_id, r.stderr);
            let trimmed = r.stdout.trim();
            assert!(
                trimmed.starts_with("biome-run-ok:"),
                "{} stdout was: {}",
                r.shard_id,
                trimmed
            );
        }

        // Freeze/wake cycle.
        runner.freeze_workspace("biome-fanout-1").await?;
        runner.wake_workspace("biome-fanout-1").await?;

        // Destroy all.
        runner.destroy_all().await?;
        assert_eq!(runner.tracked_workspace_count().await, 0);

        // Idempotent unknown destroy.
        runner
            .destroy_workspace("never-existed-env")
            .await
            .expect("idempotent");

        Ok::<(), biome_chronovm_check::Error>(())
    }
    .await;

    if let Err(e) = result {
        let _ = runner.destroy_all().await;
        panic!("live fanout E2E failed: {e}");
    }
}