use nushell_chronovm_plugin::{ChronoVmNu, ChronoVmNuPlugin, Error, NuCommandSpec};

/// Full lifecycle: create -> upload -> exec -> download -> snapshot ->
/// parallel 2x CoW fanout -> exec on forks -> sleep/wake -> destroy.
///
/// Run with: `CHRONOVM_API_KEY=<key> cargo test --test live_e2e -- --ignored`
#[tokio::test]
#[ignore]
async fn live_nushell_full_swarm_lifecycle() {
    let plugin = ChronoVmNuPlugin::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("plugin");

    let result = async {
        // Create a microVM sandbox.
        let row = plugin.create("nushell-e2e", "coding-agent", 2, 2048).await?;
        assert_eq!(row.state, "created");

        // Upload a script.
        let payload = b"echo nushell-e2e-ok\n";
        plugin.upload("nushell-e2e", "/workspace/script.sh", payload).await?;

        // Download it back.
        let downloaded = plugin.download("nushell-e2e", "/workspace/script.sh").await?;
        assert_eq!(downloaded, payload);

        // Execute the script with cwd + env + timeout.
        let spec = NuCommandSpec::new("sh script.sh && echo nushell-e2e")
            .with_cwd("/workspace")
            .with_env_var("TASK", "demo")
            .with_timeout(30);
        let exec_row = plugin.exec("nushell-e2e", &spec).await?;
        assert!(exec_row.is_success());
        let stdout_lines = exec_row.trimmed_stdout_lines();
        assert!(
            stdout_lines.lines().any(|l| l.trim() == "nushell-e2e"),
            "expected marker line in stdout: {:?}",
            exec_row.stdout
        );

        // Checkpoint (Merkle CoW).
        let ckpt_id = plugin.snapshot("nushell-e2e").await?;
        assert!(!ckpt_id.is_empty());
        assert_eq!(
            plugin.last_checkpoint_id("nushell-e2e").await.as_deref(),
            Some(ckpt_id.as_str())
        );

        // Parallel 2x CoW fanout: each fork inherits the uploaded script.
        let names = vec![
            "nushell-e2e-fork-1".to_string(),
            "nushell-e2e-fork-2".to_string(),
        ];
        let branch_spec = NuCommandSpec::new("cat /workspace/script.sh")
            .with_cwd("/workspace")
            .with_timeout(30);
        let report = plugin
            .swarm_fanout(&ckpt_id, &names, &branch_spec, 2, 2048)
            .await?;
        assert_eq!(report.rows.len(), 2);
        assert_eq!(report.passed, 2);
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        for exec_row in &report.rows {
            let stdout = exec_row.trimmed_stdout_lines();
            assert!(
                stdout.contains("nushell-e2e-ok"),
                "unexpected fork stdout: {stdout}"
            );
        }

        // Park the parent at $0/hr, then wake it.
        plugin.sleep("nushell-e2e").await?;
        plugin.wake("nushell-e2e").await?;

        // Destroy everything.
        for name in [
            "nushell-e2e",
            "nushell-e2e-fork-1",
            "nushell-e2e-fork-2",
        ] {
            plugin.destroy(name).await?;
        }

        Ok::<(), Error>(())
    }
    .await;

    // Always cleanup on completion.
    let _ = plugin.teardown_all().await;
    result.expect("live lifecycle");
}

/// Destroying an unknown sandbox must be idempotent (no error).
#[tokio::test]
#[ignore]
async fn live_nushell_idempotent_destroy_unknown_sandbox() {
    let plugin = ChronoVmNuPlugin::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("plugin");

    let result = plugin.destroy("nushell-does-not-exist").await;
    let _ = plugin.teardown_all().await;
    assert!(result.is_ok());
}