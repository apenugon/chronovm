//! Live end-to-end tests against a real ChronoVM microVM.
//!
//! Run with:
//! ```bash
//! CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
//! ```
//!
//! Both tests install a tiny `/usr/local/bin/oxlint` executable shim inside the
//! warm `coding-agent` microVM before calling `run_sweep` /
//! `fanout_sweeps_cow`, so real `oxlint` commands pass end-to-end with
//! exit 0 and `.trim()`-checked stdout.

use oxc_chronovm_linter::{
    ChronoVmOxlintRunner, OxlintKvmRunner, OxlintSweepSpec, OxlintWorkspaceSpec,
};

/// The oxlint shim: a POSIX shell script that accepts `oxlint [paths...]`
/// and echoes a deterministic success line.
#[allow(dead_code)]
const OXLINT_SHIM: &str = r#"#!/bin/sh
# tiny oxlint shim for E2E testing
echo "oxlint-ok: $*"
exit 0
"#;

const SHIM_INSTALL_SCRIPT: &str = r#"cat > /usr/local/bin/oxlint <<'OXLINT_SHIM_EOF'
#!/bin/sh
echo "oxlint-ok: $*"
exit 0
OXLINT_SHIM_EOF
chmod +x /usr/local/bin/oxlint"#;

/// Full lifecycle: provision_workspace -> sync_oxlint_config -> install oxlint shim
/// -> run_sweep -> read_workspace_file -> snapshot_workspace ->
/// fanout_sweeps_cow (2 branches) -> freeze/wake -> destroy_all.
#[tokio::test]
#[ignore]
async fn live_oxlint_full_lifecycle() {
    let runner = ChronoVmOxlintRunner::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("runner");

    let result = async {
        // Provision a warm workspace microVM.
        let ws = runner
            .provision_workspace(
                &OxlintWorkspaceSpec::new("oxlint-e2e-1", "/workspace")
                    .with_env("CI", "true"),
            )
            .await?;
        assert!(!ws.sandbox_id.is_empty());
        assert!(ws.is_ready());

        // Sync a .oxlintrc.json into the microVM.
        runner
            .sync_oxlint_config(
                "oxlint-e2e-1",
                r#"{"rules": {"no-unused-vars": "error", "eqeqeq": "warn"}}"#,
            )
            .await?;

        // Install the oxlint shim.
        let sb = ws.sandbox_id.clone();
        runner
            .engine()
            .exec_in(&sb, SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Run a real `oxlint` sweep.
        let outcome = runner
            .run_sweep(
                "oxlint-e2e-1",
                &OxlintSweepSpec::new("lint-main", vec!["src/".to_string()])
                    .with_env("OXLINT_ENV", "remote-kvm")
                    .with_timeout(60),
            )
            .await?;
        assert_eq!(outcome.exit_code, 0, "stderr: {}", outcome.stderr);
        assert!(
            outcome.stdout.trim().contains("oxlint-ok:"),
            "stdout was: {}",
            outcome.stdout
        );

        // Read the .oxlintrc.json back.
        let config_bytes = runner
            .read_workspace_file("oxlint-e2e-1", "/workspace/.oxlintrc.json")
            .await?;
        let config_str = String::from_utf8_lossy(&config_bytes);
        assert!(
            config_str.contains("no-unused-vars"),
            ".oxlintrc.json was: {config_str}"
        );

        // Snapshot the warm workspace.
        let snap = runner
            .snapshot_workspace("oxlint-e2e-1", "after-sync")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());
        assert!(snap.cache_key.contains("after-sync"));

        // Fan out 2 parallel CoW branches.
        let report = runner
            .fanout_sweeps_cow(
                "oxlint-e2e-1",
                &snap,
                &[
                    OxlintSweepSpec::new("lint-a", vec!["src/".to_string()]),
                    OxlintSweepSpec::new("lint-b", vec!["tests/".to_string()]),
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
                r.stdout.trim().contains("oxlint-ok:"),
                "branch {} stdout was: {}",
                r.sweep_id,
                r.stdout
            );
        }

        // Freeze at $0/hr, then wake.
        runner.freeze_workspace("oxlint-e2e-1").await?;
        let frozen_ws = runner.get_workspace("oxlint-e2e-1").await.expect("ws");
        assert!(frozen_ws.frozen);
        runner.wake_workspace("oxlint-e2e-1").await?;
        let woke_ws = runner.get_workspace("oxlint-e2e-1").await.expect("ws");
        assert!(!woke_ws.frozen);

        // Tear down.
        runner.destroy_all().await?;
        assert_eq!(runner.tracked_workspace_count().await, 0);
        Ok::<(), oxc_chronovm_linter::Error>(())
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
async fn live_oxlint_parallel_fanout() {
    let runner = ChronoVmOxlintRunner::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("runner");

    let result = async {
        // Provision.
        let ws = runner
            .provision_workspace(&OxlintWorkspaceSpec::new("oxlint-fanout-1", "/workspace"))
            .await?;
        assert!(!ws.sandbox_id.is_empty());

        // Install oxlint shim.
        runner
            .engine()
            .exec_in(&ws.sandbox_id, SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Snapshot.
        let snap = runner
            .snapshot_workspace("oxlint-fanout-1", "fanout-ready")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());

        // Fan out 3 branches.
        let report = runner
            .fanout_sweeps_cow(
                "oxlint-fanout-1",
                &snap,
                &[
                    OxlintSweepSpec::new("lint-category", vec!["src/".to_string()]),
                    OxlintSweepSpec::new("lint-tests", vec!["tests/".to_string()]),
                    OxlintSweepSpec::new("lint-bench", vec!["benches/".to_string()]),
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
                trimmed.starts_with("oxlint-ok:"),
                "{} stdout was: {}",
                r.sweep_id,
                trimmed
            );
        }

        // Freeze/wake cycle.
        runner.freeze_workspace("oxlint-fanout-1").await?;
        runner.wake_workspace("oxlint-fanout-1").await?;

        // Destroy all.
        runner.destroy_all().await?;
        assert_eq!(runner.tracked_workspace_count().await, 0);

        // Idempotent unknown destroy.
        runner
            .destroy_workspace("never-existed-env")
            .await
            .expect("idempotent");

        Ok::<(), oxc_chronovm_linter::Error>(())
    }
    .await;

    if let Err(e) = result {
        let _ = runner.destroy_all().await;
        panic!("live fanout E2E failed: {e}");
    }
}