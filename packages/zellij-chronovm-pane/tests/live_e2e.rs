use zellij_chronovm_pane::{
    ChronoVmConfig, ChronoVmEngine, ChronoVmPaneProvider, ChronoVmZellijManager, PaneSpec,
    PaneSplitPlan, DEFAULT_TEMPLATE,
};

fn api_key() -> String {
    std::env::var("CHRONOVM_API_KEY")
        .unwrap_or_else(|_| "missing-key".to_string())
}

fn manager() -> ChronoVmZellijManager {
    ChronoVmZellijManager::new(
        ChronoVmEngine::new(ChronoVmConfig::new("https://chronovm.com", api_key()))
            .expect("engine"),
    )
}

#[tokio::test]
#[ignore]
async fn live_zellij_pane_full_lifecycle() {
    let manager = manager();

    let result = async {
        // Open an isolated microVM pane.
        let spec = PaneSpec::new("zellij-e2e-pane")
            .with_tab_name("e2e")
            .with_template(DEFAULT_TEMPLATE)
            .with_cwd("/workspace")
            .with_vcpus(2)
            .with_mem_mib(2048);
        let handle = manager.open_pane(&spec).await?;
        assert!(handle.is_runnable());
        assert_eq!(handle.pane_id, "zellij-e2e-pane");

        // Sync a file into the pane.
        let bytes = b"chrono pane payload\n";
        manager
            .sync_file_to_pane("zellij-e2e-pane", "/workspace/pane.txt", bytes)
            .await?;

        // Run a command reading the synced file.
        let receipt = manager
            .run_in_pane("zellij-e2e-pane", "cat pane.txt", Some(30))
            .await?;
        assert_eq!(receipt.exit_code, 0);
        assert_eq!(receipt.stdout.trim(), "chrono pane payload");

        // Snapshot the pane (Merkle CoW).
        let ckpt_id = manager.snapshot_pane("zellij-e2e-pane").await?;
        assert!(!ckpt_id.is_empty());

        // 1-call CoW split into a sibling pane.
        let plan = PaneSplitPlan::new(
            "zellij-e2e-pane",
            vec!["zellij-e2e-split".to_string()],
            2,
            2048,
        )?;
        let siblings = manager.split_pane_cow(&plan).await?;
        assert_eq!(siblings.len(), 1);

        // The fork inherited the pane filesystem.
        let forked = manager
            .read_file_from_pane("zellij-e2e-split", "/workspace/pane.txt")
            .await?;
        assert_eq!(forked, bytes);

        // Detach: freeze at $0/hr; attach: wake.
        manager.detach_pane_freeze("zellij-e2e-pane").await?;
        manager.attach_pane_wake("zellij-e2e-pane").await?;

        // Close everything idempotently.
        manager.close_pane("zellij-e2e-pane").await?;
        for sibling in siblings {
            manager.close_pane(&sibling.pane_id).await?;
        }

        Ok::<(), zellij_chronovm_pane::Error>(())
    }
    .await;

    // Always cleanup on completion.
    let _ = manager.close_all_panes().await;
    result.expect("live lifecycle");
}

#[tokio::test]
#[ignore]
async fn live_zellij_pane_idempotent_close_unknown_pane() {
    let manager = manager();

    let result = manager.close_pane("does-not-exist").await;
    let _ = manager.close_all_panes().await;
    assert!(result.is_ok());
}