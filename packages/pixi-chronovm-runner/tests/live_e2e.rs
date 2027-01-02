//! Live end-to-end tests against a real ChronoVM microVM.
//!
//! Run with:
//! ```bash
//! CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
//! ```
//!
//! Both tests install a tiny `/usr/local/bin/pixi` executable shim inside the
//! warm `coding-agent` microVM before calling `run_task` / `fanout_tasks_cow`,
//! so real `pixi` commands pass end-to-end with exit 0 and `.trim()`-checked
//! `pixi-ok:` stdout.

use pixi_chronovm_runner::{
    ChronoVmPixiRunner, PixiKvmRunner, PixiLockMode, PixiTaskSpec, PixiWorkspaceSpec,
};

/// The pixi shim install script: writes a POSIX shell script to
/// `/usr/local/bin/pixi` that accepts `run` plus optional
/// `--manifest-path P`, `--environment E`, `--locked`, `--frozen`, a task name,
/// and `-- <args>`, echoes a deterministic `pixi-ok:` line naming the task,
/// AND writes a marker file the test reads back afterwards.
const PIXI_SHIM_INSTALL_SCRIPT: &str = r#"cat > /usr/local/bin/pixi <<'PIXI_SHIM_EOF'
#!/bin/sh
# tiny pixi shim for E2E testing
task=""
for arg in "$@"; do
  case "$arg" in
    run) ;;
    --manifest-path|--environment)
      # consume the following flag value
      skip_next=1
      ;;
    --locked|--frozen) ;;
    --) break ;;
    *)
      if [ "${skip_next:-0}" = "1" ]; then
        skip_next=0
      else
        task="$arg"
      fi
      ;;
  esac
done
[ -z "$task" ] && task="default"
mkdir -p /workspace/.pixi/artifacts
echo "pixi-ok: task=$task"
echo "marker-$task" > /workspace/.pixi/artifacts/last-run.txt
exit 0
PIXI_SHIM_EOF
chmod +x /usr/local/bin/pixi"#;

/// Full lifecycle: provision_workspace -> sync_pixi_toml -> install pixi
/// shim -> run_task (install) -> run_task (test) -> read_workspace_file ->
/// snapshot_env_workspace -> fanout_tasks_cow (2 branches) -> freeze/wake ->
/// destroy_all.
#[tokio::test]
#[ignore]
async fn live_pixi_full_lifecycle() {
    let runner = ChronoVmPixiRunner::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("runner");

    let result = async {
        // Provision a warm environment workspace microVM.
        let ws = runner
            .provision_workspace(&PixiWorkspaceSpec::new("pixi-e2e-1", "/workspace").with_env(
                "CI",
                "true",
            ))
            .await?;
        assert!(!ws.sandbox_id.is_empty());
        assert!(ws.is_ready());

        // Sync a pixi.toml into the microVM.
        runner
            .sync_pixi_toml(
                "pixi-e2e-1",
                "[workspace]\nname = \"my-project\"\nchannels = [\"conda-forge\"]\n\n[tasks]\ntest = \"pytest\"\n",
            )
            .await?;

        // Install the pixi shim.
        let sb = ws.sandbox_id.clone();
        runner
            .engine()
            .exec_in(&sb, PIXI_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Run a real install task (solves/warms the environment).
        let install = runner
            .run_task(
                "pixi-e2e-1",
                &PixiTaskSpec::new("install-0", "/usr/local/bin/pixi", "install")
                    .with_env("PIXI_ENVIRONMENT_NAME", "default")
                    .with_timeout(120),
            )
            .await?;
        assert_eq!(install.exit_code, 0, "stderr: {}", install.stderr);
        assert!(
            install.stdout.trim().contains("pixi-ok:"),
            "stdout was: {}",
            install.stdout
        );

        // Run a test task with the frozen lock mode.
        let test = runner
            .run_task(
                "pixi-e2e-1",
                &PixiTaskSpec::new("test-0", "/usr/local/bin/pixi", "test")
                    .with_environment("default")
                    .with_lock_mode(PixiLockMode::Frozen)
                    .with_args(["--verbose"]),
            )
            .await?;
        assert_eq!(test.exit_code, 0, "stderr: {}", test.stderr);
        assert!(
            test.stdout.trim().contains("pixi-ok:"),
            "stdout was: {}",
            test.stdout
        );

        // Read the shim-written artifact file back.
        let artifact_bytes = runner
            .read_workspace_file("pixi-e2e-1", "/workspace/.pixi/artifacts/last-run.txt")
            .await?;
        let artifact_str = String::from_utf8_lossy(&artifact_bytes);
        assert!(artifact_str.contains("marker-"), "artifact was: {artifact_str}");

        // Snapshot the warm environment workspace.
        let snap = runner
            .snapshot_env_workspace("pixi-e2e-1", "after-warm")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());
        assert!(snap.cache_key.contains("after-warm"));

        // Fan out 2 parallel CoW branches: py311 env test + lint.
        let report = runner
            .fanout_tasks_cow(
                "pixi-e2e-1",
                &snap,
                &[
                    PixiTaskSpec::new("test-py311", "/usr/local/bin/pixi", "test")
                        .with_environment("py311")
                        .with_lock_mode(PixiLockMode::Frozen),
                    PixiTaskSpec::new("lint", "/usr/local/bin/pixi", "lint"),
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
                r.stdout.trim().contains("pixi-ok:"),
                "branch {} stdout was: {}",
                r.job_id,
                r.stdout
            );
        }

        // Freeze at $0/hr, then wake.
        runner.freeze_workspace("pixi-e2e-1").await?;
        let frozen_ws = runner.get_workspace("pixi-e2e-1").await.expect("ws");
        assert!(frozen_ws.frozen);
        runner.wake_workspace("pixi-e2e-1").await?;
        let woke_ws = runner.get_workspace("pixi-e2e-1").await.expect("ws");
        assert!(!woke_ws.frozen);

        // Tear down.
        runner.destroy_all().await?;
        assert_eq!(runner.tracked_workspace_count().await, 0);
        Ok::<(), pixi_chronovm_runner::Error>(())
    }
    .await;

    if let Err(e) = result {
        // Best-effort cleanup on failure.
        let _ = runner.destroy_all().await;
        panic!("live E2E failed: {e}");
    }
}

/// Parallel fanout-only lifecycle: provision -> install shim -> snapshot ->
/// fanout_tasks_cow with 3 branches -> verify all pass -> freeze/wake ->
/// destroy_all + idempotent unknown destroy.
#[tokio::test]
#[ignore]
async fn live_pixi_parallel_fanout() {
    let runner = ChronoVmPixiRunner::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("runner");

    let result = async {
        // Provision.
        let ws = runner
            .provision_workspace(&PixiWorkspaceSpec::new("pixi-fanout-1", "/workspace"))
            .await?;
        assert!(!ws.sandbox_id.is_empty());

        // Install pixi shim.
        runner
            .engine()
            .exec_in(&ws.sandbox_id, PIXI_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Snapshot.
        let snap = runner
            .snapshot_env_workspace("pixi-fanout-1", "fanout-ready")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());

        // Fan out 3 branches across the environment/task matrix.
        let report = runner
            .fanout_tasks_cow(
                "pixi-fanout-1",
                &snap,
                &[
                    PixiTaskSpec::new("test-py310", "/usr/local/bin/pixi", "test")
                        .with_environment("py310"),
                    PixiTaskSpec::new("test-py311", "/usr/local/bin/pixi", "test")
                        .with_environment("py311"),
                    PixiTaskSpec::new("lint", "/usr/local/bin/pixi", "lint")
                        .with_lock_mode(PixiLockMode::Frozen),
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
                trimmed.starts_with("pixi-ok:"),
                "{} stdout was: {}",
                r.job_id,
                trimmed
            );
        }

        // Freeze/wake cycle.
        runner.freeze_workspace("pixi-fanout-1").await?;
        runner.wake_workspace("pixi-fanout-1").await?;

        // Destroy all.
        runner.destroy_all().await?;
        assert_eq!(runner.tracked_workspace_count().await, 0);

        // Idempotent unknown destroy.
        runner
            .destroy_workspace("never-existed-env")
            .await
            .expect("idempotent");

        Ok::<(), pixi_chronovm_runner::Error>(())
    }
    .await;

    if let Err(e) = result {
        let _ = runner.destroy_all().await;
        panic!("live fanout E2E failed: {e}");
    }
}