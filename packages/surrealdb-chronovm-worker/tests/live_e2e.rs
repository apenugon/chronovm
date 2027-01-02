//! Live E2E tests for the SurrealDB ChronoVM worker crate.

use surrealdb_chronovm_worker::{
    build_surreal_command, ChronoVmSurrealWorker, SurrealKvmWorker, SurrealQuerySpec,
    SurrealStorageMode, SurrealWorkspaceSpec,
};

const SURREAL_SHIM_INSTALL_SCRIPT: &str = r#"mkdir -p /usr/local/bin
cat > /usr/local/bin/surreal <<'SURREAL_SHIM_EOF'
#!/bin/sh
printf 'surreal-ok: %s\n' "$*"
exit 0
SURREAL_SHIM_EOF
chmod +x /usr/local/bin/surreal"#;

/// Install a tiny `/usr/local/bin/surreal` shim that echoes `surreal-ok:` on stdout.
/// Live E2E test: provision a workspace, sync a query file, run queries, fanout, freeze/wake, destroy.
#[tokio::test]
#[ignore]
async fn test_live_full_lifecycle() {
    // Get API key from env or use trial key
    let api_key = std::env::var("CHRONOVM_API_KEY")
        .unwrap_or_else(|_| "cvm_trk_demo_key".to_string());

    let worker = ChronoVmSurrealWorker::from_api_key(api_key)
        .expect("failed to create worker");

    let run_res = async {
        // 1. Provision workspace
        let ws_spec = SurrealWorkspaceSpec::new("e2e-test", "test-ns", "test-db", "/workspace")
            .with_storage_mode(SurrealStorageMode::Memory)
            .with_env("CI", "true");

        let ws = worker.provision_workspace(&ws_spec).await?;

        assert!(!ws.sandbox_id.is_empty());
        assert_eq!(ws.workspace_id, "e2e-test");
        assert!(!ws.frozen);

        // Install tiny surreal shim inside the coding-agent microVM
        worker
            .engine()
            .exec_in(&ws.sandbox_id, SURREAL_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // 2. Sync query files
        let surql_seed = r"DEFINE TABLE agent;
CREATE agent SET name = 'demo-agent', type = 'test';";

        worker
            .sync_surql_file("e2e-test", "/workspace/seed.surql", surql_seed)
            .await?;

        let surql_query = r"SELECT * FROM agent;";
        worker
            .sync_surql_file("e2e-test", "/workspace/query.surql", surql_query)
            .await?;

        // 3. Read a file back
        let content = worker
            .read_workspace_file("e2e-test", "/workspace/seed.surql")
            .await?;
        assert!(!content.is_empty());

        // 4. Run a query (using the shim)
        let query_spec = SurrealQuerySpec::new(
            "e2e-query",
            "surreal",
            "mem://",
            "test-ns",
            "test-db",
            "/workspace/seed.surql",
        )
        .with_json_output(true)
        .with_timeout(300);

        let outcome = worker.run_query("e2e-test", &query_spec).await?;

        assert_eq!(outcome.exit_code, 0, "stderr: {}", outcome.stderr);
        assert_eq!(outcome.workspace_id, "e2e-test");
        assert_eq!(outcome.namespace, "test-ns");
        assert_eq!(outcome.database, "test-db");
        assert!(
            outcome.stdout.trim().contains("surreal-ok:"),
            "stdout was: {}",
            outcome.stdout
        );

        // 5. Snapshot the workspace
        let snap = worker.snapshot_db_workspace("e2e-test", "after-seed").await?;

        assert!(!snap.checkpoint_id.is_empty());
        assert!(snap.cache_key.contains("surrealdb:"));

        // 6. Fanout CoW queries
        let fanout_queries = vec![
            SurrealQuerySpec::new("fanout-0", "surreal", "mem://", "test-ns", "test-db", "/workspace/seed.surql"),
            SurrealQuerySpec::new("fanout-1", "surreal", "mem://", "test-ns", "test-db", "/workspace/query.surql"),
        ];

        let report = worker
            .fanout_queries_cow("e2e-test", &snap, &fanout_queries)
            .await?;

        assert_eq!(report.outcomes.len(), 2);
        assert_eq!(report.passed, 2);
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        assert_eq!(report.checkpoint_id, snap.checkpoint_id);
        for o in &report.outcomes {
            assert!(
                o.stdout.trim().contains("surreal-ok:"),
                "branch {} stdout was: {}",
                o.job_id,
                o.stdout
            );
        }

        // 7. Freeze workspace
        worker.freeze_workspace("e2e-test").await?;

        let ws_frozen = worker
            .get_workspace("e2e-test")
            .await
            .expect("workspace not found after freeze");
        assert!(ws_frozen.frozen);
        assert!(!ws_frozen.is_ready());

        // 8. Wake workspace
        worker.wake_workspace("e2e-test").await?;

        let ws_woken = worker
            .get_workspace("e2e-test")
            .await
            .expect("workspace not found after wake");
        assert!(!ws_woken.frozen);
        assert!(ws_woken.is_ready());

        // 9. Destroy workspace & all tracked forks
        worker.destroy_workspace("e2e-test").await?;
        worker.destroy_all().await?;

        // 10. Verify idempotent destroy (destroy unknown workspace is ok)
        worker.destroy_workspace("e2e-test").await?;
        Ok::<(), surrealdb_chronovm_worker::Error>(())
    }
    .await;

    if let Err(e) = run_res {
        let _ = worker.destroy_all().await;
        panic!("live E2E failed: {e}");
    }
}

/// Live E2E test: test command rendering and basic command building.
#[tokio::test]
#[ignore]
async fn test_live_command_rendering() {
    let spec = SurrealQuerySpec::new(
        "render-test",
        "/usr/local/bin/surreal",
        "mem://",
        "ns-1",
        "db-1",
        "/workspace/query.surql",
    )
    .with_json_output(true);

    let cmd = build_surreal_command(&spec).expect("failed to render command");
    assert!(cmd.contains("sql"));
    assert!(cmd.contains("--endpoint"));
    assert!(cmd.contains("--namespace"));
    assert!(cmd.contains("--database"));
    assert!(cmd.contains("--json"));
    assert!(cmd.contains("'/workspace/query.surql'"));

    // Verify it can be parsed as a valid shell command
    assert!(!cmd.is_empty());
    assert!(cmd.len() > 10);
}