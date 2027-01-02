//! Live end-to-end tests against a real ChronoVM microVM.
//!
//! Run with:
//! ```bash
//! CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
//! ```
//!
//! Both tests install a tiny `/usr/local/bin/mise` executable shim inside the
//! warm `coding-agent` microVM before calling `run_mise_task` /
//! `fanout_tasks_cow`, so real `mise run` commands pass end-to-end with
//! exit 0 and `.trim()`-checked stdout.

use mise_chronovm_runner::{
    ChronoVmMiseRunner, MiseKvmRunner, MiseTaskSpec, MiseToolchainSpec,
};

/// The mise shim: a POSIX shell script that accepts `mise run <task> [args...]`
/// and echoes a deterministic success line.
const MISE_SHIM: &str = r#"#!/bin/sh
# tiny mise shim for E2E testing
if [ "$1" = "run" ]; then
  shift
  task="$1"
  shift
  echo "mise-run-ok: $task $*"
  exit 0
fi
echo "mise-shim: unsupported invocation: $*"
exit 1
"#;

const SHIM_INSTALL_SCRIPT: &str = r#"cat > /usr/local/bin/mise <<'MISE_SHIM_EOF'
#!/bin/sh
if [ "$1" = "run" ]; then
  shift
  task="$1"
  shift
  echo "mise-run-ok: $task $*"
  exit 0
fi
echo "mise-shim: unsupported invocation: $*"
exit 1
MISE_SHIM_EOF
chmod +x /usr/local/bin/mise"#;

/// Full lifecycle: provision_toolchain -> sync_mise_toml -> install mise shim
/// -> run_mise_task -> read_workspace_file -> snapshot_toolchain ->
/// fanout_tasks_cow (2 branches) -> freeze/wake -> destroy_all.
#[tokio::test]
#[ignore]
async fn live_mise_full_lifecycle() {
    let runner = ChronoVmMiseRunner::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("runner");

    let result = async {
        // Provision a warm toolchain microVM.
        let tc = runner
            .provision_toolchain(
                &MiseToolchainSpec::new("mise-e2e-1", "/workspace")
                    .with_tool("node", "22")
                    .with_env("CI", "true"),
            )
            .await?;
        assert!(!tc.sandbox_id.is_empty());
        assert!(tc.is_ready());

        // Sync mise.toml into the microVM.
        let spec = MiseToolchainSpec::new("mise-e2e-1", "/workspace")
            .with_tool("node", "22")
            .with_env("CI", "true");
        runner.sync_mise_toml("mise-e2e-1", &spec).await?;

        // Install the mise shim.
        let sb = tc.sandbox_id.clone();
        runner
            .engine()
            .exec_in(&sb, SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Run a real `mise run` task.
        let outcome = runner
            .run_mise_task(
                "mise-e2e-1",
                &MiseTaskSpec::new("build")
                    .with_args(["--release"])
                    .with_env("MISE_ENV", "remote-kvm")
                    .with_timeout(60),
            )
            .await?;
        assert_eq!(outcome.exit_code, 0, "stderr: {}", outcome.stderr);
        assert!(
            outcome.stdout.trim().contains("mise-run-ok: build"),
            "stdout was: {}",
            outcome.stdout
        );

        // Read mise.toml back.
        let toml_bytes = runner
            .read_workspace_file("mise-e2e-1", "/workspace/mise.toml")
            .await?;
        let toml_str = String::from_utf8_lossy(&toml_bytes);
        assert!(toml_str.contains("'node' = '22'"), "toml was: {toml_str}");

        // Snapshot the warm toolchain.
        let snap = runner
            .snapshot_toolchain("mise-e2e-1", "after-build")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());
        assert!(snap.cache_key.contains("after-build"));

        // Fan out 2 parallel CoW branches.
        let report = runner
            .fanout_tasks_cow(
                "mise-e2e-1",
                &snap,
                &[
                    MiseTaskSpec::new("test-a"),
                    MiseTaskSpec::new("test-b"),
                ],
            )
            .await?;
        assert_eq!(report.outcomes.len(), 2);
        assert_eq!(report.passed, 2, "both fanout branches must pass");
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        for r in &report.outcomes {
            assert!(r.is_success(), "branch {} failed: {}", r.task_name, r.stderr);
            assert!(
                r.stdout.trim().contains("mise-run-ok:"),
                "branch {} stdout was: {}",
                r.task_name,
                r.stdout
            );
        }

        // Freeze at $0/hr, then wake.
        runner.freeze_toolchain("mise-e2e-1").await?;
        let frozen_tc = runner.get_toolchain("mise-e2e-1").await.expect("tc");
        assert!(frozen_tc.frozen);
        runner.wake_toolchain("mise-e2e-1").await?;
        let woke_tc = runner.get_toolchain("mise-e2e-1").await.expect("tc");
        assert!(!woke_tc.frozen);

        // Tear down.
        runner.destroy_all().await?;
        assert_eq!(runner.tracked_toolchain_count().await, 0);
        Ok::<(), mise_chronovm_runner::Error>(())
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
async fn live_mise_parallel_fanout() {
    let runner = ChronoVmMiseRunner::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("runner");

    let result = async {
        // Provision.
        let tc = runner
            .provision_toolchain(
                &MiseToolchainSpec::new("mise-fanout-1", "/workspace")
                    .with_tool("python", "3.12"),
            )
            .await?;
        assert!(!tc.sandbox_id.is_empty());

        // Install mise shim.
        runner
            .engine()
            .exec_in(&tc.sandbox_id, SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Snapshot.
        let snap = runner
            .snapshot_toolchain("mise-fanout-1", "fanout-ready")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());

        // Fan out 3 branches.
        let report = runner
            .fanout_tasks_cow(
                "mise-fanout-1",
                &snap,
                &[
                    MiseTaskSpec::new("lint"),
                    MiseTaskSpec::new("test-unit"),
                    MiseTaskSpec::new("test-integration").with_args(["--verbose"]),
                ],
            )
            .await?;
        assert_eq!(report.outcomes.len(), 3);
        assert_eq!(report.passed, 3);
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        for r in &report.outcomes {
            assert!(r.is_success(), "{} failed: {}", r.task_name, r.stderr);
            let trimmed = r.stdout.trim();
            assert!(
                trimmed.starts_with("mise-run-ok:"),
                "{} stdout was: {}",
                r.task_name,
                trimmed
            );
        }

        // Freeze/wake cycle.
        runner.freeze_toolchain("mise-fanout-1").await?;
        runner.wake_toolchain("mise-fanout-1").await?;

        // Destroy all.
        runner.destroy_all().await?;
        assert_eq!(runner.tracked_toolchain_count().await, 0);

        // Idempotent unknown destroy.
        runner
            .destroy_toolchain("never-existed-env")
            .await
            .expect("idempotent");

        Ok::<(), mise_chronovm_runner::Error>(())
    }
    .await;

    if let Err(e) = result {
        let _ = runner.destroy_all().await;
        panic!("live fanout E2E failed: {e}");
    }
}

// Keep the shim constant referenced so it is not flagged as dead code.
#[allow(dead_code)]
fn _shim_is_used() -> &'static str {
    MISE_SHIM
}