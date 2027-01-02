//! Live end-to-end tests against a real ChronoVM microVM.
//!
//! Run with:
//! ```bash
//! CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
//! ```
//!
//! Both tests install a tiny `/usr/local/bin/hx` executable shim inside the
//! warm `coding-agent` microVM before calling `run_task` / `fanout_tasks_cow`,
//! so real task commands pass end-to-end with exit 0 and `.trim()`-checked
//! stdout echoing a clear `hx-ok:` line.

use helix_chronovm_workspace::{
    ChronoVmHelixWorkspace, HelixKvmWorkspace, HelixTaskKind, HelixTaskSpec, HelixWorkspaceSpec,
};

/// The `hx` shim install script: writes a POSIX shell script to
/// `/usr/local/bin/hx` that echoes a deterministic `hx-ok:` success line
/// regardless of the arguments it is handed.
const HX_SHIM_INSTALL_SCRIPT: &str = r#"cat > /usr/local/bin/hx <<'HX_SHIM_EOF'
#!/bin/sh
# tiny hx shim for E2E testing: echoes a clear success line
echo "hx-ok: $*"
exit 0
HX_SHIM_EOF
chmod +x /usr/local/bin/hx"#;

/// Full lifecycle: provision_workspace -> sync_languages_toml -> install hx
/// shim -> run_task -> read_workspace_file -> snapshot_lsp_workspace ->
/// fanout_tasks_cow (2x CoW branches) -> freeze/wake -> destroy_all +
/// idempotent unknown destroy.
#[tokio::test]
#[ignore]
async fn live_helix_full_lifecycle() {
    let worker = ChronoVmHelixWorkspace::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("worker");

    let result = async {
        // Provision a warm workspace microVM.
        let ws = worker
            .provision_workspace(
                &HelixWorkspaceSpec::new("helix-e2e-1", "/workspace")
                    .with_env("CI", "true"),
            )
            .await?;
        assert!(!ws.sandbox_id.is_empty());
        assert!(ws.is_ready());

        // Sync a Helix languages.toml into the microVM.
        worker
            .sync_languages_toml(
                "helix-e2e-1",
                r#"[language]
name = "rust"

[language-server.rust-analyzer]
command = "rust-analyzer""#,
            )
            .await?;

        // Install the hx shim.
        let sb = ws.sandbox_id.clone();
        worker
            .engine()
            .exec_in(&sb, HX_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Run a real health-check task.
        let outcome = worker
            .run_task(
                "helix-e2e-1",
                &HelixTaskSpec::new("health-0", HelixTaskKind::HealthCheck, "/usr/local/bin/hx")
                    .with_env("HELIX_ENV", "remote-kvm")
                    .with_timeout(60),
            )
            .await?;
        assert_eq!(outcome.exit_code, 0, "stderr: {}", outcome.stderr);
        assert!(
            outcome.stdout.trim().contains("hx-ok:"),
            "stdout was: {}",
            outcome.stdout
        );

        // Read the languages.toml back.
        let config_bytes = worker
            .read_workspace_file("helix-e2e-1", "/workspace/languages.toml")
            .await?;
        let config_str = String::from_utf8_lossy(&config_bytes);
        assert!(config_str.contains("rust-analyzer"), "config was: {config_str}");

        // Snapshot the warm LSP/index workspace.
        let snap = worker
            .snapshot_lsp_workspace("helix-e2e-1", "after-sync")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());
        assert!(snap.cache_key.contains("after-sync"));

        // Fan out 2 parallel CoW branches: formatter + LSP check.
        let report = worker
            .fanout_tasks_cow(
                "helix-e2e-1",
                &snap,
                &[
                    HelixTaskSpec::new("fmt", HelixTaskKind::Custom, "/usr/local/bin/hx")
                        .with_args(&["--", "-f"])
                        .with_language("rust"),
                    HelixTaskSpec::new("lsp", HelixTaskKind::LspCheck, "/usr/local/bin/hx")
                        .with_language("rust"),
                ],
            )
            .await?;
        assert_eq!(report.outcomes.len(), 2);
        assert_eq!(report.passed, 2, "both fanout branches must pass");
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        for r in &report.outcomes {
            assert!(r.is_success(), "branch {} failed: {}", r.task_id, r.stderr);
            assert!(
                r.stdout.trim().contains("hx-ok:"),
                "branch {} stdout was: {}",
                r.task_id,
                r.stdout
            );
        }

        // Freeze at $0/hr, then wake.
        worker.freeze_workspace("helix-e2e-1").await?;
        let frozen_ws = worker.get_workspace("helix-e2e-1").await.expect("ws");
        assert!(frozen_ws.frozen);
        worker.wake_workspace("helix-e2e-1").await?;
        let woke_ws = worker.get_workspace("helix-e2e-1").await.expect("ws");
        assert!(!woke_ws.frozen);

        // Tear down.
        worker.destroy_all().await?;
        assert_eq!(worker.tracked_workspace_count().await, 0);

        // Idempotent unknown destroy after teardown.
        worker
            .destroy_workspace("never-existed-workspace")
            .await
            .expect("idempotent");
        Ok::<(), helix_chronovm_workspace::Error>(())
    }
    .await;

    if let Err(e) = result {
        // Best-effort cleanup on failure.
        let _ = worker.destroy_all().await;
        panic!("live E2E failed: {e}");
    }
}

/// Parallel fanout-only lifecycle: provision -> install shim -> snapshot ->
/// fanout_tasks_cow with 3 branches -> verify all pass -> freeze/wake ->
/// destroy_all + idempotent unknown destroy.
#[tokio::test]
#[ignore]
async fn live_helix_parallel_fanout() {
    let worker = ChronoVmHelixWorkspace::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("worker");

    let result = async {
        // Provision.
        let ws = worker
            .provision_workspace(&HelixWorkspaceSpec::new("helix-fanout-1", "/workspace"))
            .await?;
        assert!(!ws.sandbox_id.is_empty());

        // Install hx shim.
        worker
            .engine()
            .exec_in(&ws.sandbox_id, HX_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Snapshot.
        let snap = worker
            .snapshot_lsp_workspace("helix-fanout-1", "fanout-ready")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());

        // Fan out 3 branches across formatter / grammar / LSP tasks.
        let report = worker
            .fanout_tasks_cow(
                "helix-fanout-1",
                &snap,
                &[
                    HelixTaskSpec::new("fmt", HelixTaskKind::Custom, "/usr/local/bin/hx")
                        .with_args(&["--", "-f"]),
                    HelixTaskSpec::new("grammar", HelixTaskKind::GrammarBuild, "/usr/local/bin/hx")
                        .with_language("python"),
                    HelixTaskSpec::new("lsp", HelixTaskKind::LspCheck, "/usr/local/bin/hx")
                        .with_language("rust"),
                ],
            )
            .await?;
        assert_eq!(report.outcomes.len(), 3);
        assert_eq!(report.passed, 3);
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        for r in &report.outcomes {
            assert!(r.is_success(), "{} failed: {}", r.task_id, r.stderr);
            let trimmed = r.stdout.trim();
            assert!(
                trimmed.contains("hx-ok:"),
                "{} stdout was: {}",
                r.task_id,
                trimmed
            );
        }

        // Freeze/wake cycle.
        worker.freeze_workspace("helix-fanout-1").await?;
        worker.wake_workspace("helix-fanout-1").await?;

        // Destroy all.
        worker.destroy_all().await?;
        assert_eq!(worker.tracked_workspace_count().await, 0);

        // Idempotent unknown destroy.
        worker
            .destroy_workspace("never-existed-env")
            .await
            .expect("idempotent");

        Ok::<(), helix_chronovm_workspace::Error>(())
    }
    .await;

    if let Err(e) = result {
        let _ = worker.destroy_all().await;
        panic!("live fanout E2E failed: {e}");
    }
}