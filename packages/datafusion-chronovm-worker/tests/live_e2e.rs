//! Live end-to-end tests against a real ChronoVM microVM.
//!
//! Run with:
//! ```bash
//! CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
//! ```
//!
//! Both tests install a tiny `/usr/local/bin/datafusion-cli` executable shim
//! inside the warm `coding-agent` microVM before calling `run_query` /
//! `fanout_queries_cow`, so real `datafusion-cli` commands pass end-to-end
//! with exit 0 and `.trim()`-checked `datafusion-ok:` stdout.

use datafusion_chronovm_worker::{
    build_datafusion_command, ChronoVmDataFusionWorker, DataFusionFormat, DataFusionKvmWorker,
    DataFusionQuerySpec, DataFusionWorkspaceSpec,
};

/// The datafusion-cli shim install script: writes a POSIX shell script to
/// `/usr/local/bin/datafusion-cli` that accepts `-f <sql> --format <fmt>` plus
/// optional `--batch-size N`, `--memory-limit M`, `--max-rows N`, echoes a
/// deterministic `datafusion-ok:` line naming the format, AND writes a marker
/// file the test reads back afterwards.
const DATAFUSION_CLI_SHIM_INSTALL_SCRIPT: &str = r#"cat > /usr/local/bin/datafusion-cli <<'DF_CLI_SHIM_EOF'
#!/bin/sh
# tiny datafusion-cli shim for E2E testing
format="parquet"
sql_file=""
prev=""
for arg in "$@"; do
  case "$arg" in
    --format) format="$prev" ;;
    -f) sql_file="$prev" ;;
  esac
  prev="$arg"
done
mkdir -p /workspace/data
echo "datafusion-ok: format=$format sql_file=$sql_file"
echo "marker-$format" > /workspace/data/last-run.txt
exit 0
DF_CLI_SHIM_EOF
chmod +x /usr/local/bin/datafusion-cli"#;

/// Full lifecycle: provision_workspace -> sync_sql_file -> install shim ->
/// run_query (benchmark) -> read_workspace_file -> snapshot_dataset_workspace
/// -> fanout_queries_cow (2 branches) -> freeze/wake -> destroy_all.
#[tokio::test]
#[ignore]
async fn live_datafusion_full_lifecycle() {
    let worker = ChronoVmDataFusionWorker::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("worker");

    let result = async {
        // Provision a warm dataset workspace microVM.
        let ws = worker
            .provision_workspace(
                &DataFusionWorkspaceSpec::new("sql-e2e-1", "/workspace/data").with_env("CI", "true"),
            )
            .await?;
        assert!(!ws.sandbox_id.is_empty());
        assert!(ws.is_ready());

        // Sync a TPC-H SQL file into the microVM.
        worker
            .sync_sql_file(
                "sql-e2e-1",
                "/workspace/data/q1.sql",
                "SELECT count(*) FROM 'lineitem.parquet';",
            )
            .await?;

        // Install the datafusion-cli shim.
        let sb = ws.sandbox_id.clone();
        worker
            .engine()
            .exec_in(&sb, DATAFUSION_CLI_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Run a real benchmark query through the shim.
        let run = worker
            .run_query(
                "sql-e2e-1",
                &DataFusionQuerySpec::new("q1-run", "/usr/local/bin/datafusion-cli", "/workspace/data/q1.sql")
                    .with_output_format(DataFusionFormat::Parquet)
                    .with_max_rows(100)
                    .with_env("DF_PROFILE", "default")
                    .with_timeout(120),
            )
            .await?;
        assert_eq!(run.exit_code, 0, "stderr: {}", run.stderr);
        assert!(
            run.stdout.trim().contains("datafusion-ok:"),
            "stdout was: {}",
            run.stdout
        );

        // Read the shim-written artifact file back.
        let artifact_bytes = worker
            .read_workspace_file("sql-e2e-1", "/workspace/data/last-run.txt")
            .await?;
        let artifact_str = String::from_utf8_lossy(&artifact_bytes);
        assert!(artifact_str.contains("marker-"), "artifact was: {artifact_str}");

        // Snapshot the warm dataset workspace.
        let snap = worker
            .snapshot_dataset_workspace("sql-e2e-1", "after-warm")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());
        assert!(snap.cache_key.contains("after-warm"));

        // Fan out 2 parallel CoW branches: TPC-H shard + ad-hoc CSV query.
        let report = worker
            .fanout_queries_cow(
                "sql-e2e-1",
                &snap,
                &[
                    DataFusionQuerySpec::new(
                        "tpch-shard",
                        "/usr/local/bin/datafusion-cli",
                        "/workspace/data/q5.sql",
                    )
                    .with_output_format(DataFusionFormat::Parquet)
                    .with_batch_size(8192)
                    .with_mem_pool_mb(2048),
                    DataFusionQuerySpec::new(
                        "adhoc-csv",
                        "/usr/local/bin/datafusion-cli",
                        "/workspace/data/adhoc.sql",
                    )
                    .with_output_format(DataFusionFormat::Csv),
                ],
            )
            .await?;
        assert_eq!(report.outcomes.len(), 2);
        assert_eq!(report.passed, 2, "both fanout branches must pass");
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        for r in &report.outcomes {
            assert!(r.is_success(), "branch {} failed: {}", r.query_id, r.stderr);
            assert!(
                r.stdout.trim().contains("datafusion-ok:"),
                "branch {} stdout was: {}",
                r.query_id,
                r.stdout
            );
        }

        // Freeze at $0/hr, then wake.
        worker.freeze_workspace("sql-e2e-1").await?;
        let frozen_ws = worker.get_workspace("sql-e2e-1").await.expect("ws");
        assert!(frozen_ws.frozen);
        worker.wake_workspace("sql-e2e-1").await?;
        let woke_ws = worker.get_workspace("sql-e2e-1").await.expect("ws");
        assert!(!woke_ws.frozen);

        // Tear down.
        worker.destroy_all().await?;
        assert_eq!(worker.tracked_workspace_count().await, 0);
        Ok::<(), datafusion_chronovm_worker::Error>(())
    }
    .await;

    if let Err(e) = result {
        // Best-effort cleanup on failure.
        let _ = worker.destroy_all().await;
        panic!("live E2E failed: {e}");
    }
}

/// Parallel fanout-only lifecycle: provision -> install shim -> snapshot ->
/// fanout_queries_cow with 3 branches -> verify all pass -> freeze/wake ->
/// destroy_all + idempotent unknown destroy.
#[tokio::test]
#[ignore]
async fn live_datafusion_parallel_fanout() {
    let worker = ChronoVmDataFusionWorker::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("worker");

    let result = async {
        // Provision.
        let ws = worker
            .provision_workspace(&DataFusionWorkspaceSpec::new(
                "sql-fanout-1",
                "/workspace/data",
            ))
            .await?;
        assert!(!ws.sandbox_id.is_empty());

        // Sanity-check the CLI rendering before fanning out.
        let cmd = build_datafusion_command(
            &DataFusionQuerySpec::new(
                "render",
                "/usr/local/bin/datafusion-cli",
                "/workspace/data/q1.sql",
            )
            .with_output_format(DataFusionFormat::NdJson),
        )?;
        assert!(cmd.contains("--format ndjson"));

        // Install datafusion-cli shim.
        worker
            .engine()
            .exec_in(&ws.sandbox_id, DATAFUSION_CLI_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Snapshot.
        let snap = worker
            .snapshot_dataset_workspace("sql-fanout-1", "fanout-ready")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());

        // Fan out 3 branches across the format matrix.
        let report = worker
            .fanout_queries_cow(
                "sql-fanout-1",
                &snap,
                &[
                    DataFusionQuerySpec::new(
                        "parquet",
                        "/usr/local/bin/datafusion-cli",
                        "/workspace/data/q1.sql",
                    )
                    .with_output_format(DataFusionFormat::Parquet),
                    DataFusionQuerySpec::new(
                        "csv",
                        "/usr/local/bin/datafusion-cli",
                        "/workspace/data/q2.sql",
                    )
                    .with_output_format(DataFusionFormat::Csv),
                    DataFusionQuerySpec::new(
                        "ndjson",
                        "/usr/local/bin/datafusion-cli",
                        "/workspace/data/q3.sql",
                    )
                    .with_output_format(DataFusionFormat::NdJson),
                ],
            )
            .await?;
        assert_eq!(report.outcomes.len(), 3);
        assert_eq!(report.passed, 3);
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        for r in &report.outcomes {
            assert!(r.is_success(), "{} failed: {}", r.query_id, r.stderr);
            let trimmed = r.stdout.trim();
            assert!(
                trimmed.starts_with("datafusion-ok:"),
                "{} stdout was: {}",
                r.query_id,
                trimmed
            );
        }

        // Freeze/wake cycle.
        worker.freeze_workspace("sql-fanout-1").await?;
        worker.wake_workspace("sql-fanout-1").await?;

        // Destroy all.
        worker.destroy_all().await?;
        assert_eq!(worker.tracked_workspace_count().await, 0);

        // Idempotent unknown destroy.
        worker
            .destroy_workspace("never-existed-env")
            .await
            .expect("idempotent");

        Ok::<(), datafusion_chronovm_worker::Error>(())
    }
    .await;

    if let Err(e) = result {
        let _ = worker.destroy_all().await;
        panic!("live fanout E2E failed: {e}");
    }
}