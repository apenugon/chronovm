//! Live end-to-end tests against a real ChronoVM microVM.
//!
//! Run with:
//! ```bash
//! CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
//! ```
//!
//! Both tests install a tiny `/usr/local/bin/ruff` executable shim inside the
//! warm `coding-agent` microVM before calling `run_sweep` /
//! `fanout_sweeps_cow`, so real `ruff check`/`ruff format` commands pass
//! end-to-end with exit 0 and `.trim()`-checked stdout.

use ruff_chronovm_runner::{
    ChronoVmRuffRunner, RuffKvmRunner, RuffMode, RuffSweepSpec, RuffWorkspaceSpec,
};

/// The ruff shim install script: writes a POSIX shell script to
/// `/usr/local/bin/ruff` that accepts `ruff check|format [flags] paths...`
/// and echoes a deterministic success line naming the mode.
const RUFF_SHIM_INSTALL_SCRIPT: &str = r#"cat > /usr/local/bin/ruff <<'RUFF_SHIM_EOF'
#!/bin/sh
# tiny ruff shim for E2E testing
mode=""
for arg in "$@"; do
  case "$arg" in
    check|format) mode="$arg"; break ;;
  esac
done
if [ -n "$mode" ]; then
  echo "ruff-run-ok: $mode"
  exit 0
fi
echo "ruff-shim: unsupported invocation: $*"
exit 1
RUFF_SHIM_EOF
chmod +x /usr/local/bin/ruff"#;

/// Full lifecycle: provision_workspace -> sync_ruff_config -> install ruff
/// shim -> run_sweep -> read_workspace_file -> snapshot_workspace ->
/// fanout_sweeps_cow (2 branches) -> freeze/wake -> destroy_all.
#[tokio::test]
#[ignore]
async fn live_ruff_full_lifecycle() {
    let runner = ChronoVmRuffRunner::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("runner");

    let result = async {
        // Provision a warm workspace microVM.
        let ws = runner
            .provision_workspace(
                &RuffWorkspaceSpec::new("ruff-e2e-1", "/workspace")
                    .with_env("CI", "true"),
            )
            .await?;
        assert!(!ws.sandbox_id.is_empty());
        assert!(ws.is_ready());

        // Sync a ruff.toml into the microVM.
        runner
            .sync_ruff_config(
                "ruff-e2e-1",
                "[lint]\nselect = [\"E\", \"F\"]\nline-length = 100\n",
            )
            .await?;

        // Install the ruff shim.
        let sb = ws.sandbox_id.clone();
        runner
            .engine()
            .exec_in(&sb, RUFF_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Run a real `ruff check`.
        let outcome = runner
            .run_sweep(
                "ruff-e2e-1",
                &RuffSweepSpec::new("shard-0", RuffMode::Check, vec!["src".into()])
                    .with_env("RUFF_ENV", "remote-kvm")
                    .with_timeout(60),
            )
            .await?;
        assert_eq!(outcome.exit_code, 0, "stderr: {}", outcome.stderr);
        assert!(
            outcome.stdout.trim().contains("ruff-run-ok: check"),
            "stdout was: {}",
            outcome.stdout
        );

        // Read the ruff.toml back.
        let config_bytes = runner
            .read_workspace_file("ruff-e2e-1", "/workspace/ruff.toml")
            .await?;
        let config_str = String::from_utf8_lossy(&config_bytes);
        assert!(config_str.contains("[lint]"), "ruff.toml was: {config_str}");

        // Snapshot the warm workspace.
        let snap = runner
            .snapshot_workspace("ruff-e2e-1", "after-sync")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());
        assert!(snap.cache_key.contains("after-sync"));

        // Fan out 2 parallel CoW branches.
        let report = runner
            .fanout_sweeps_cow(
                "ruff-e2e-1",
                &snap,
                &[
                    RuffSweepSpec::new(
                        "lint-core",
                        RuffMode::Check,
                        vec!["packages/core".into()],
                    ),
                    RuffSweepSpec::new(
                        "fmt-web",
                        RuffMode::FormatCheck,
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
            assert!(r.is_success(), "branch {} failed: {}", r.sweep_id, r.stderr);
            assert!(
                r.stdout.trim().contains("ruff-run-ok:"),
                "branch {} stdout was: {}",
                r.sweep_id,
                r.stdout
            );
        }

        // Freeze at $0/hr, then wake.
        runner.freeze_workspace("ruff-e2e-1").await?;
        let frozen_ws = runner.get_workspace("ruff-e2e-1").await.expect("ws");
        assert!(frozen_ws.frozen);
        runner.wake_workspace("ruff-e2e-1").await?;
        let woke_ws = runner.get_workspace("ruff-e2e-1").await.expect("ws");
        assert!(!woke_ws.frozen);

        // Tear down.
        runner.destroy_all().await?;
        assert_eq!(runner.tracked_workspace_count().await, 0);
        Ok::<(), ruff_chronovm_runner::Error>(())
    }
    .await;

    if let Err(e) = result {
        // Best-effort cleanup on failure.
        let _ = runner.destroy_all().await;
        panic!("live E2E failed: {e}");
    }
}

/// Parallel fanout-only lifecycle: provision -> install shim -> snapshot ->
/// fanout_sweeps_cow with 3 branches -> verify all pass -> freeze/wake ->
/// destroy_all + idempotent unknown destroy.
#[tokio::test]
#[ignore]
async fn live_ruff_parallel_fanout() {
    let runner = ChronoVmRuffRunner::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("runner");

    let result = async {
        // Provision.
        let ws = runner
            .provision_workspace(&RuffWorkspaceSpec::new("ruff-fanout-1", "/workspace"))
            .await?;
        assert!(!ws.sandbox_id.is_empty());

        // Install ruff shim.
        runner
            .engine()
            .exec_in(&ws.sandbox_id, RUFF_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Snapshot.
        let snap = runner
            .snapshot_workspace("ruff-fanout-1", "fanout-ready")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());

        // Fan out 3 branches across monorepo package shards.
        let report = runner
            .fanout_sweeps_cow(
                "ruff-fanout-1",
                &snap,
                &[
                    RuffSweepSpec::new("check", RuffMode::Check, vec!["packages/core".into()]),
                    RuffSweepSpec::new(
                        "format-check",
                        RuffMode::FormatCheck,
                        vec!["packages/web".into()],
                    ),
                    RuffSweepSpec::new(
                        "format-write",
                        RuffMode::FormatWrite,
                        vec![".".into()],
                    ),
                ],
            )
            .await?;
        assert_eq!(report.outcomes.len(), 3);
        assert_eq!(report.passed, 3);
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        for r in &report.outcomes {
            assert!(r.is_success(), "{} failed: {}", r.sweep_id, r.stderr);
            let trimmed = r.stdout.trim();
            assert!(
                trimmed.starts_with("ruff-run-ok:"),
                "{} stdout was: {}",
                r.sweep_id,
                trimmed
            );
        }

        // Freeze/wake cycle.
        runner.freeze_workspace("ruff-fanout-1").await?;
        runner.wake_workspace("ruff-fanout-1").await?;

        // Destroy all.
        runner.destroy_all().await?;
        assert_eq!(runner.tracked_workspace_count().await, 0);

        // Idempotent unknown destroy.
        runner
            .destroy_workspace("never-existed-env")
            .await
            .expect("idempotent");

        Ok::<(), ruff_chronovm_runner::Error>(())
    }
    .await;

    if let Err(e) = result {
        let _ = runner.destroy_all().await;
        panic!("live fanout E2E failed: {e}");
    }
}