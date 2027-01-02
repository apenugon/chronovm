//! Live end-to-end tests against a real ChronoVM microVM.
//!
//! Run with:
//! ```bash
//! CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
//! ```
//!
//! Both tests install a tiny `/usr/local/bin/just` executable shim inside the
//! warm `coding-agent` microVM before calling `run_recipe` /
//! `fanout_recipes_cow`, so real `just <recipe>` commands pass end-to-end with
//! exit 0 and `.trim()`-checked stdout.

use just_chronovm_runner::{
    ChronoVmJustRunner, JustKvmRunner, JustRecipeSpec, JustWorkspaceSpec,
};

/// The just shim: a POSIX shell script that accepts `just [var=val ...]
/// <recipe> [args...]` and echoes a deterministic success line.
#[allow(dead_code)]
const JUST_SHIM: &str = r#"#!/bin/sh
# tiny just shim for E2E testing
recipe=""
for arg in "$@"; do
  case "$arg" in
    *=*) ;;
    *) recipe="$arg"; break ;;
  esac
done
if [ -n "$recipe" ]; then
  echo "just-run-ok: $recipe"
  exit 0
fi
echo "just-shim: unsupported invocation: $*"
exit 1
"#;

const SHIM_INSTALL_SCRIPT: &str = r#"cat > /usr/local/bin/just <<'JUST_SHIM_EOF'
#!/bin/sh
recipe=""
for arg in "$@"; do
  case "$arg" in
    *=*) ;;
    *) recipe="$arg"; break ;;
  esac
done
if [ -n "$recipe" ]; then
  echo "just-run-ok: $recipe"
  exit 0
fi
echo "just-shim: unsupported invocation: $*"
exit 1
JUST_SHIM_EOF
chmod +x /usr/local/bin/just"#;

/// Full lifecycle: provision_workspace -> sync_justfile -> install just shim
/// -> run_recipe -> read_workspace_file -> snapshot_workspace ->
/// fanout_recipes_cow (2 branches) -> freeze/wake -> destroy_all.
#[tokio::test]
#[ignore]
async fn live_just_full_lifecycle() {
    let runner = ChronoVmJustRunner::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("runner");

    let result = async {
        // Provision a warm workspace microVM.
        let ws = runner
            .provision_workspace(
                &JustWorkspaceSpec::new("just-e2e-1", "/workspace")
                    .with_env("CI", "true"),
            )
            .await?;
        assert!(!ws.sandbox_id.is_empty());
        assert!(ws.is_ready());

        // Sync a justfile into the microVM.
        runner
            .sync_justfile(
                "just-e2e-1",
                "build:\n    echo building {{target}}\n",
            )
            .await?;

        // Install the just shim.
        let sb = ws.sandbox_id.clone();
        runner
            .engine()
            .exec_in(&sb, SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Run a real `just` recipe.
        let outcome = runner
            .run_recipe(
                "just-e2e-1",
                &JustRecipeSpec::new("build")
                    .with_var("target", "release")
                    .with_env("JUST_ENV", "remote-kvm")
                    .with_timeout(60),
            )
            .await?;
        assert_eq!(outcome.exit_code, 0, "stderr: {}", outcome.stderr);
        assert!(
            outcome.stdout.trim().contains("just-run-ok: build"),
            "stdout was: {}",
            outcome.stdout
        );

        // Read the justfile back.
        let justfile_bytes = runner
            .read_workspace_file("just-e2e-1", "/workspace/justfile")
            .await?;
        let justfile_str = String::from_utf8_lossy(&justfile_bytes);
        assert!(
            justfile_str.contains("build:"),
            "justfile was: {justfile_str}"
        );

        // Snapshot the warm workspace.
        let snap = runner
            .snapshot_workspace("just-e2e-1", "after-build")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());
        assert!(snap.cache_key.contains("after-build"));

        // Fan out 2 parallel CoW branches.
        let report = runner
            .fanout_recipes_cow(
                "just-e2e-1",
                &snap,
                &[
                    JustRecipeSpec::new("test-a"),
                    JustRecipeSpec::new("test-b"),
                ],
            )
            .await?;
        assert_eq!(report.outcomes.len(), 2);
        assert_eq!(report.passed, 2, "both fanout branches must pass");
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        for r in &report.outcomes {
            assert!(r.is_success(), "branch {} failed: {}", r.recipe, r.stderr);
            assert!(
                r.stdout.trim().contains("just-run-ok:"),
                "branch {} stdout was: {}",
                r.recipe,
                r.stdout
            );
        }

        // Freeze at $0/hr, then wake.
        runner.freeze_workspace("just-e2e-1").await?;
        let frozen_ws = runner.get_workspace("just-e2e-1").await.expect("ws");
        assert!(frozen_ws.frozen);
        runner.wake_workspace("just-e2e-1").await?;
        let woke_ws = runner.get_workspace("just-e2e-1").await.expect("ws");
        assert!(!woke_ws.frozen);

        // Tear down.
        runner.destroy_all().await?;
        assert_eq!(runner.tracked_workspace_count().await, 0);
        Ok::<(), just_chronovm_runner::Error>(())
    }
    .await;

    if let Err(e) = result {
        // Best-effort cleanup on failure.
        let _ = runner.destroy_all().await;
        panic!("live E2E failed: {e}");
    }
}

/// Parallel fanout-only lifecycle: provision -> install shim -> snapshot ->
/// fanout_recipes_cow with 3 branches -> verify all pass -> freeze/wake ->
/// destroy_all + idempotent unknown destroy.
#[tokio::test]
#[ignore]
async fn live_just_parallel_fanout() {
    let runner = ChronoVmJustRunner::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("runner");

    let result = async {
        // Provision.
        let ws = runner
            .provision_workspace(&JustWorkspaceSpec::new("just-fanout-1", "/workspace"))
            .await?;
        assert!(!ws.sandbox_id.is_empty());

        // Install just shim.
        runner
            .engine()
            .exec_in(&ws.sandbox_id, SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Snapshot.
        let snap = runner
            .snapshot_workspace("just-fanout-1", "fanout-ready")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());

        // Fan out 3 branches.
        let report = runner
            .fanout_recipes_cow(
                "just-fanout-1",
                &snap,
                &[
                    JustRecipeSpec::new("lint"),
                    JustRecipeSpec::new("test-unit"),
                    JustRecipeSpec::new("test-integration").with_args(["--verbose"]),
                ],
            )
            .await?;
        assert_eq!(report.outcomes.len(), 3);
        assert_eq!(report.passed, 3);
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        for r in &report.outcomes {
            assert!(r.is_success(), "{} failed: {}", r.recipe, r.stderr);
            let trimmed = r.stdout.trim();
            assert!(
                trimmed.starts_with("just-run-ok:"),
                "{} stdout was: {}",
                r.recipe,
                trimmed
            );
        }

        // Freeze/wake cycle.
        runner.freeze_workspace("just-fanout-1").await?;
        runner.wake_workspace("just-fanout-1").await?;

        // Destroy all.
        runner.destroy_all().await?;
        assert_eq!(runner.tracked_workspace_count().await, 0);

        // Idempotent unknown destroy.
        runner
            .destroy_workspace("never-existed-env")
            .await
            .expect("idempotent");

        Ok::<(), just_chronovm_runner::Error>(())
    }
    .await;

    if let Err(e) = result {
        let _ = runner.destroy_all().await;
        panic!("live fanout E2E failed: {e}");
    }
}