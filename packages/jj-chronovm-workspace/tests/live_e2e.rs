//! Live end-to-end tests against a real ChronoVM microVM.
//!
//! Run with:
//! ```bash
//! CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
//! ```
//!
//! Both tests install a tiny `/usr/local/bin/jj` executable shim inside the
//! warm `coding-agent` microVM before calling `run_task` / `fanout_changes_cow`,
//! so real `jj` commands pass end-to-end with exit 0 and `.trim()`-checked
//! `jj-ok:` stdout.

use jj_chronovm_workspace::{
    ChronoVmJjWorkspace, JjKvmWorkspace, JjOperation, JjTaskSpec, JjWorkspaceSpec,
};

/// The jj shim install script: writes a POSIX shell script to
/// `/usr/local/bin/jj` that accepts any subcommand (status, diff, log, rebase)
/// plus optional `-r <rev>`, `-d <dest>`, `--ignore-working-copy`, echoes a
/// deterministic `jj-ok:` line naming the subcommand, AND writes a marker file
/// the test reads back afterwards.
const JJ_SHIM_INSTALL_SCRIPT: &str = r#"cat > /usr/local/bin/jj <<'JJ_SHIM_EOF'
#!/bin/sh
# tiny jj shim for E2E testing
subcmd=""
for arg in "$@"; do
  case "$arg" in
    status|diff|log|rebase)
      subcmd="$arg"
      ;;
    -r|-d)
      # consume the following flag value
      skip_next=1
      ;;
    --ignore-working-copy) ;;
    *)
      if [ "${skip_next:-0}" = "1" ]; then
        skip_next=0
      fi
      ;;
  esac
done
[ -z "$subcmd" ] && subcmd="status"
mkdir -p /workspace/.jj/artifacts
echo "jj-ok: $subcmd"
echo "marker-$subcmd" > /workspace/.jj/artifacts/last-run.txt
exit 0
JJ_SHIM_EOF
chmod +x /usr/local/bin/jj"#;

/// Full lifecycle: provision_workspace -> sync_jj_config -> install jj
/// shim -> run_task (status) -> read_workspace_file ->
/// snapshot_repo_workspace -> fanout_changes_cow (2 branches) -> freeze/wake ->
/// destroy_all.
#[tokio::test]
#[ignore]
async fn live_jj_full_lifecycle() {
    let runner = ChronoVmJjWorkspace::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("runner");

    let result = async {
        // Provision a warm repo workspace microVM.
        let ws = runner
            .provision_workspace(&JjWorkspaceSpec::new("jj-e2e-1", "/workspace").with_env(
                "CI",
                "true",
            ))
            .await?;
        assert!(!ws.sandbox_id.is_empty());
        assert!(ws.is_ready());

        // Sync a jj config into the microVM.
        runner
            .sync_jj_config(
                "jj-e2e-1",
                "[user]\nname = \"Test Agent\"\nemail = \"agent@example.com\"\n",
            )
            .await?;

        // Install the jj shim.
        let sb = ws.sandbox_id.clone();
        runner
            .engine()
            .exec_in(&sb, JJ_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Run a real status task.
        let status = runner
            .run_task(
                "jj-e2e-1",
                &JjTaskSpec::new("status-0", JjOperation::Status, "jj")
                    .with_env("JJ_REPO", "/workspace/repo")
                    .with_timeout(120),
            )
            .await?;
        assert_eq!(status.exit_code, 0, "stderr: {}", status.stderr);
        assert!(
            status.stdout.trim().contains("jj-ok:"),
            "stdout was: {}",
            status.stdout
        );

        // Run a diff task with revset.
        let diff = runner
            .run_task(
                "jj-e2e-1",
                &JjTaskSpec::new("diff-0", JjOperation::Diff, "jj")
                    .with_revset("@")
                    .with_ignore_working_copy(),
            )
            .await?;
        assert_eq!(diff.exit_code, 0, "stderr: {}", diff.stderr);
        assert!(
            diff.stdout.trim().contains("jj-ok:"),
            "stdout was: {}",
            diff.stdout
        );

        // Read the shim-written artifact file back.
        let artifact_bytes = runner
            .read_workspace_file("jj-e2e-1", "/workspace/.jj/artifacts/last-run.txt")
            .await?;
        let artifact_str = String::from_utf8_lossy(&artifact_bytes);
        assert!(artifact_str.contains("marker-"), "artifact was: {artifact_str}");

        // Snapshot the warm repo workspace.
        let snap = runner
            .snapshot_repo_workspace("jj-e2e-1", "after-warm")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());
        assert!(snap.cache_key.contains("after-warm"));

        // Fan out 2 parallel CoW branches: eval_change + rebase.
        let report = runner
            .fanout_changes_cow(
                "jj-e2e-1",
                &snap,
                &[
                    JjTaskSpec::new("eval-change", JjOperation::EvalChange, "jj")
                        .with_revset("@")
                        .with_verify_cmd("echo verified"),
                    JjTaskSpec::new("rebase-test", JjOperation::Rebase, "jj")
                        .with_destination_rev("main"),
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
                r.stdout.trim().contains("jj-ok:"),
                "branch {} stdout was: {}",
                r.job_id,
                r.stdout
            );
        }

        // Freeze at $0/hr, then wake.
        runner.freeze_workspace("jj-e2e-1").await?;
        let frozen_ws = runner.get_workspace("jj-e2e-1").await.expect("ws");
        assert!(frozen_ws.frozen);
        runner.wake_workspace("jj-e2e-1").await?;
        let woke_ws = runner.get_workspace("jj-e2e-1").await.expect("ws");
        assert!(!woke_ws.frozen);

        // Tear down.
        runner.destroy_all().await?;
        assert_eq!(runner.tracked_workspace_count().await, 0);
        Ok::<(), jj_chronovm_workspace::Error>(())
    }
    .await;

    if let Err(e) = result {
        // Best-effort cleanup on failure.
        let _ = runner.destroy_all().await;
        panic!("live E2E failed: {e}");
    }
}

/// Parallel fanout-only lifecycle: provision -> install shim -> snapshot ->
/// fanout_changes_cow with 3 branches -> verify all pass -> freeze/wake ->
/// destroy_all + idempotent unknown destroy.
#[tokio::test]
#[ignore]
async fn live_jj_parallel_fanout() {
    let runner = ChronoVmJjWorkspace::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("runner");

    let result = async {
        // Provision.
        let ws = runner
            .provision_workspace(&JjWorkspaceSpec::new("jj-fanout-1", "/workspace"))
            .await?;
        assert!(!ws.sandbox_id.is_empty());

        // Install jj shim.
        runner
            .engine()
            .exec_in(&ws.sandbox_id, JJ_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Snapshot.
        let snap = runner
            .snapshot_repo_workspace("jj-fanout-1", "fanout-ready")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());

        // Fan out 3 branches across the change-evaluation matrix.
        let report = runner
            .fanout_changes_cow(
                "jj-fanout-1",
                &snap,
                &[
                    JjTaskSpec::new("eval-change-a", JjOperation::EvalChange, "jj")
                        .with_revset("@"),
                    JjTaskSpec::new("eval-change-b", JjOperation::EvalChange, "jj")
                        .with_revset("trunk()"),
                    JjTaskSpec::new("rebase-test", JjOperation::Rebase, "jj")
                        .with_destination_rev("main")
                        .with_ignore_working_copy(),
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
                trimmed.starts_with("jj-ok:"),
                "{} stdout was: {}",
                r.job_id,
                trimmed
            );
        }

        // Freeze/wake cycle.
        runner.freeze_workspace("jj-fanout-1").await?;
        runner.wake_workspace("jj-fanout-1").await?;

        // Destroy all.
        runner.destroy_all().await?;
        assert_eq!(runner.tracked_workspace_count().await, 0);

        // Idempotent unknown destroy.
        runner
            .destroy_workspace("never-existed-repo")
            .await
            .expect("idempotent");

        Ok::<(), jj_chronovm_workspace::Error>(())
    }
    .await;

    if let Err(e) = result {
        let _ = runner.destroy_all().await;
        panic!("live fanout E2E failed: {e}");
    }
}