//! Live end-to-end tests against a real ChronoVM microVM.
//!
//! Run with:
//! ```bash
//! CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
//! ```
//!
//! Both tests install a tiny `/usr/local/bin/ratatui-demo` executable shim
//! inside the warm `coding-agent` microVM before calling `run_scenario` /
//! `fanout_matrix_cow`, so real headless PTY snapshot commands pass
//! end-to-end with exit 0, a written `snapshot_out` file, and `.trim()`-checked
//! stdout.

use ratatui_chronovm_harness::{
    build_tui_snapshot_command, ChronoVmRatatuiHarness, RatatuiKvmHarness, RatatuiWorkspaceSpec,
    TerminalColorProfile, TuiSnapshotSpec,
};

/// The ratatui-demo shim install script: writes a POSIX shell script to
/// `/usr/local/bin/ratatui-demo` that appends a deterministic render line to
/// `$COLUMNSx$LINES` snapshot file and exits 0.
const RATATUI_DEMO_SHIM_INSTALL_SCRIPT: &str = r#"mkdir -p /usr/local/bin
cat > /usr/local/bin/ratatui-demo <<'RATTUI_DEMO_EOF'
#!/bin/sh
# tiny ratatui PTY demo shim for E2E testing
printf 'ratatui-demo-ok: %sx%s term=%s\n' "${COLUMNS:-80}" "${LINES:-24}" "${TERM:-dumb}"
exit 0
RATTUI_DEMO_EOF
chmod +x /usr/local/bin/ratatui-demo"#;

/// Full lifecycle: provision_workspace -> sync_scenario_file -> install
/// shim -> run_scenario -> read_snapshot_file -> snapshot_build_workspace ->
/// fanout_matrix_cow (2 branches) -> freeze/wake -> destroy_all.
#[tokio::test]
#[ignore]
async fn live_ratatui_full_lifecycle() {
    let harness = ChronoVmRatatuiHarness::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("harness");

    let result = async {
        // Provision a warm workspace microVM.
        let ws = harness
            .provision_workspace(
                &RatatuiWorkspaceSpec::new("ratatui-e2e-1", "/workspace")
                    .with_env("CI", "true"),
            )
            .await?;
        assert!(!ws.sandbox_id.is_empty());
        assert!(ws.is_ready());

        // Sync a scenario file into the microVM.
        harness
            .sync_scenario_file(
                "ratatui-e2e-1",
                "/workspace/scenario.txt",
                "scenario=full-lifecycle\n",
            )
            .await?;

        // Install the ratatui-demo shim.
        let sb = ws.sandbox_id.clone();
        harness
            .engine()
            .exec_in(&sb, RATATUI_DEMO_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Run a real headless PTY snapshot scenario.
        let scenario = TuiSnapshotSpec::new(
            "smoke-80x24",
            "/usr/local/bin/ratatui-demo",
            "/workspace/snapshot.txt",
        )
        .with_size(80, 24)
        .with_color_profile(TerminalColorProfile::Ansi16)
        .with_keystrokes(vec!["q".into()])
        .with_timeout(60);
        let outcome = harness.run_scenario("ratatui-e2e-1", &scenario).await?;
        assert_eq!(outcome.exit_code, 0, "stderr: {}", outcome.stderr);
        assert!(
            outcome.stdout.trim().contains("ratatui-demo-ok: 80x24"),
            "stdout was: {}",
            outcome.stdout
        );

        // Read the snapshot render back via base64 transport.
        let snapshot_bytes = harness
            .read_snapshot_file("ratatui-e2e-1", "/workspace/snapshot.txt")
            .await?;
        let snapshot_str = String::from_utf8_lossy(&snapshot_bytes);
        assert!(
            snapshot_str.contains("ratatui-demo-ok: 80x24"),
            "snapshot was: {snapshot_str}"
        );

        // Snapshot the warm build workspace.
        let snap = harness
            .snapshot_build_workspace("ratatui-e2e-1", "after-sync")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());
        assert!(snap.cache_key.contains("after-sync"));

        // Fan out 2 parallel CoW matrix cells (different terminal sizes).
        let report = harness
            .fanout_matrix_cow(
                "ratatui-e2e-1",
                &snap,
                &[
                    TuiSnapshotSpec::new(
                        "small-40x10",
                        "/usr/local/bin/ratatui-demo",
                        "/workspace/snap-small.txt",
                    )
                    .with_size(40, 10),
                    TuiSnapshotSpec::new(
                        "large-120x40",
                        "/usr/local/bin/ratatui-demo",
                        "/workspace/snap-large.txt",
                    )
                    .with_size(120, 40)
                    .with_color_profile(TerminalColorProfile::TrueColor),
                ],
            )
            .await?;
        assert_eq!(report.outcomes.len(), 2);
        assert_eq!(report.passed, 2, "both fanout branches must pass");
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        for r in &report.outcomes {
            assert!(r.is_success(), "branch {} failed: {}", r.scenario_id, r.stderr);
            assert!(
                r.stdout.trim().contains("ratatui-demo-ok:"),
                "branch {} stdout was: {}",
                r.scenario_id,
                r.stdout
            );
        }

        // Freeze at $0/hr, then wake.
        harness.freeze_workspace("ratatui-e2e-1").await?;
        let frozen_ws = harness.get_workspace("ratatui-e2e-1").await.expect("ws");
        assert!(frozen_ws.frozen);
        harness.wake_workspace("ratatui-e2e-1").await?;
        let woke_ws = harness.get_workspace("ratatui-e2e-1").await.expect("ws");
        assert!(!woke_ws.frozen);

        // Tear down.
        harness.destroy_all().await?;
        assert_eq!(harness.tracked_workspace_count().await, 0);
        Ok::<(), ratatui_chronovm_harness::Error>(())
    }
    .await;

    if let Err(e) = result {
        // Best-effort cleanup on failure.
        let _ = harness.destroy_all().await;
        panic!("live E2E failed: {e}");
    }
}

/// Parallel fanout-only lifecycle: provision -> install shim -> snapshot ->
/// fanout_matrix_cow with 3 cells across color profiles -> verify all pass ->
/// freeze/wake -> destroy_all + idempotent unknown destroy.
#[tokio::test]
#[ignore]
async fn live_ratatui_parallel_fanout() {
    let harness = ChronoVmRatatuiHarness::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("harness");

    let result = async {
        // Provision.
        let ws = harness
            .provision_workspace(&RatatuiWorkspaceSpec::new("ratatui-fanout-1", "/workspace"))
            .await?;
        assert!(!ws.sandbox_id.is_empty());

        // Install ratatui-demo shim.
        harness
            .engine()
            .exec_in(&ws.sandbox_id, RATATUI_DEMO_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Snapshot.
        let snap = harness
            .snapshot_build_workspace("ratatui-fanout-1", "fanout-ready")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());

        // Fan out 3 branches across terminal sizes and color profiles.
        let scenarios = [
            TuiSnapshotSpec::new(
                "mono-dumb",
                "/usr/local/bin/ratatui-demo",
                "/workspace/snap-mono.txt",
            )
            .with_size(80, 24)
            .with_color_profile(TerminalColorProfile::Mono),
            TuiSnapshotSpec::new(
                "ansi256",
                "/usr/local/bin/ratatui-demo",
                "/workspace/snap-256.txt",
            )
            .with_size(100, 30)
            .with_color_profile(TerminalColorProfile::Ansi256),
            TuiSnapshotSpec::new(
                "truecolor",
                "/usr/local/bin/ratatui-demo",
                "/workspace/snap-true.txt",
            )
            .with_size(200, 50)
            .with_color_profile(TerminalColorProfile::TrueColor)
            .with_keystrokes(vec!["\u{1b}".into(), "q".into()]),
        ];
        // Sanity-check the rendered commands before forking anything.
        for s in &scenarios {
            let cmd = build_tui_snapshot_command(s)?;
            assert!(cmd.contains("COLUMNS="), "cmd was: {cmd}");
            assert!(cmd.contains("LINES="), "cmd was: {cmd}");
        }
        let report = harness
            .fanout_matrix_cow("ratatui-fanout-1", &snap, &scenarios)
            .await?;
        assert_eq!(report.outcomes.len(), 3);
        assert_eq!(report.passed, 3);
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        for r in &report.outcomes {
            assert!(r.is_success(), "{} failed: {}", r.scenario_id, r.stderr);
            let trimmed = r.stdout.trim();
            assert!(
                trimmed.contains("ratatui-demo-ok:"),
                "{} stdout was: {}",
                r.scenario_id,
                trimmed
            );
        }

        // Freeze/wake cycle.
        harness.freeze_workspace("ratatui-fanout-1").await?;
        harness.wake_workspace("ratatui-fanout-1").await?;

        // Destroy all.
        harness.destroy_all().await?;
        assert_eq!(harness.tracked_workspace_count().await, 0);

        // Idempotent unknown destroy.
        harness
            .destroy_workspace("never-existed-env")
            .await
            .expect("idempotent");

        Ok::<(), ratatui_chronovm_harness::Error>(())
    }
    .await;

    if let Err(e) = result {
        let _ = harness.destroy_all().await;
        panic!("live fanout E2E failed: {e}");
    }
}