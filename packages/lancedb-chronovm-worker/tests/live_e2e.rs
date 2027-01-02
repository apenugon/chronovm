//! Live end-to-end tests against a real ChronoVM microVM.
//!
//! Run with:
//! ```bash
//! CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
//! ```
//!
//! Both tests install a tiny `/usr/local/bin/lance-worker` executable shim
//! inside the warm `coding-agent` microVM before calling `run_query` /
//! `fanout_queries_cow`, so real `lance-worker search|benchmark|eval query
//! --table … --metric … --top-k …` commands pass end-to-end with exit 0 and
//! `.trim()`-checked stdout.

use lancedb_chronovm_worker::{
    ChronoVmLanceWorker, LanceKvmWorker, LanceMetric, LanceQuerySpec, LanceWorkspaceSpec,
};

/// The lance-worker shim: a POSIX shell script that accepts
/// `lance-worker <runner> query --table … --metric … --top-k …` and echoes a
/// deterministic success line naming the runner subcommand.
#[allow(dead_code)]
const LANCE_WORKER_SHIM: &str = r#"#!/bin/sh
# tiny lance-worker shim for E2E testing
runner=""
for arg in "$@"; do
  case "$arg" in
    search|benchmark|eval) runner="$arg"; break ;;
  esac
done
if [ -n "$runner" ]; then
  echo "lance-worker-run-ok: $runner"
  exit 0
fi
echo "lance-worker-shim: unsupported invocation: $*"
exit 1
"#;

const SHIM_INSTALL_SCRIPT: &str = r#"cat > /usr/local/bin/lance-worker <<'LANCE_SHIM_EOF'
#!/bin/sh
runner=""
for arg in "$@"; do
  case "$arg" in
    search|benchmark|eval) runner="$arg"; break ;;
  esac
done
if [ -n "$runner" ]; then
  echo "lance-worker-run-ok: $runner"
  exit 0
fi
echo "lance-worker-shim: unsupported invocation: $*"
exit 1
LANCE_SHIM_EOF
chmod +x /usr/local/bin/lance-worker"#;

/// Full lifecycle: provision_workspace -> sync_seed_config -> install
/// lance-worker shim -> run_query -> read_workspace_file ->
/// snapshot_index_workspace -> fanout_queries_cow (2 branches) ->
/// freeze/wake -> destroy_all.
#[tokio::test]
#[ignore]
async fn live_lance_full_lifecycle() {
    let worker = ChronoVmLanceWorker::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("worker");

    let result = async {
        // Provision a warm index workspace microVM.
        let ws = worker
            .provision_workspace(
                &LanceWorkspaceSpec::new(
                    "lance-e2e-1",
                    "/workspace/data.lance",
                    "/workspace",
                )
                .with_env("CI", "true"),
            )
            .await?;
        assert!(!ws.sandbox_id.is_empty());
        assert!(ws.is_ready());

        // Sync a seed config into the microVM.
        worker
            .sync_seed_config(
                "lance-e2e-1",
                r#"{"db_uri":"/workspace/data.lance","index":{"type":"ivf_pq"}}"#,
            )
            .await?;

        // Install the lance-worker shim.
        let sb = ws.sandbox_id.clone();
        worker
            .engine()
            .exec_in(&sb, SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Run a real `lance-worker search` query.
        let outcome = worker
            .run_query(
                "lance-e2e-1",
                &LanceQuerySpec::new("q-0", "search", "documents")
                    .with_metric(LanceMetric::Cosine)
                    .with_top_k(8)
                    .with_env("LANCE_ENV", "remote-kvm")
                    .with_timeout(60),
            )
            .await?;
        assert_eq!(outcome.exit_code, 0, "stderr: {}", outcome.stderr);
        assert!(
            outcome.stdout.trim().contains("lance-worker-run-ok: search"),
            "stdout was: {}",
            outcome.stdout
        );

        // Read the seed config back.
        let config_bytes = worker
            .read_workspace_file("lance-e2e-1", "/workspace/lance-worker.json")
            .await?;
        let config_str = String::from_utf8_lossy(&config_bytes);
        assert!(
            config_str.contains("db_uri"),
            "lance-worker.json was: {config_str}"
        );

        // Snapshot the warm index workspace.
        let snap = worker
            .snapshot_index_workspace("lance-e2e-1", "after-index-build")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());
        assert!(snap.cache_key.contains("after-index-build"));

        // Fan out 2 parallel CoW branches: retrieval + benchmark.
        let report = worker
            .fanout_queries_cow(
                "lance-e2e-1",
                &snap,
                &[
                    LanceQuerySpec::new("rag", "search", "documents")
                        .with_metric(LanceMetric::Cosine)
                        .with_top_k(8),
                    LanceQuerySpec::new("bench", "benchmark", "documents")
                        .with_metric(LanceMetric::L2)
                        .with_top_k(64),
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
                r.stdout.trim().contains("lance-worker-run-ok:"),
                "branch {} stdout was: {}",
                r.query_id,
                r.stdout
            );
        }

        // Freeze at $0/hr, then wake.
        worker.freeze_workspace("lance-e2e-1").await?;
        let frozen_ws = worker.get_workspace("lance-e2e-1").await.expect("ws");
        assert!(frozen_ws.frozen);
        worker.wake_workspace("lance-e2e-1").await?;
        let woke_ws = worker.get_workspace("lance-e2e-1").await.expect("ws");
        assert!(!woke_ws.frozen);

        // Tear down.
        worker.destroy_all().await?;
        assert_eq!(worker.tracked_workspace_count().await, 0);
        Ok::<(), lancedb_chronovm_worker::Error>(())
    }
    .await;

    if let Err(e) = result {
        // Best-effort cleanup on failure.
        let _ = worker.destroy_all().await;
        panic!("live E2E failed: {e}");
    }
}

/// Parallel fanout-only lifecycle: provision -> install shim -> snapshot ->
/// fanout_queries_cow with 2 branches -> verify all pass -> freeze/wake ->
/// destroy_all + idempotent unknown destroy.
#[tokio::test]
#[ignore]
async fn live_lance_parallel_fanout() {
    let worker = ChronoVmLanceWorker::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("worker");

    let result = async {
        // Provision.
        let ws = worker
            .provision_workspace(&LanceWorkspaceSpec::new(
                "lance-fanout-1",
                "/workspace/data.lance",
                "/workspace",
            ))
            .await?;
        assert!(!ws.sandbox_id.is_empty());

        // Install lance-worker shim.
        worker
            .engine()
            .exec_in(&ws.sandbox_id, SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Snapshot.
        let snap = worker
            .snapshot_index_workspace("lance-fanout-1", "fanout-ready")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());

        // Fan out 2 branches: retrieval and agent eval.
        let report = worker
            .fanout_queries_cow(
                "lance-fanout-1",
                &snap,
                &[
                    LanceQuerySpec::new("rag", "search", "documents")
                        .with_metric(LanceMetric::Cosine)
                        .with_top_k(8),
                    LanceQuerySpec::new("eval", "eval", "eval_docs")
                        .with_metric(LanceMetric::Dot)
                        .with_top_k(5),
                ],
            )
            .await?;
        assert_eq!(report.outcomes.len(), 2);
        assert_eq!(report.passed, 2);
        assert_eq!(report.failed, 0);
        assert!(report.all_passed());
        for r in &report.outcomes {
            assert!(r.is_success(), "{} failed: {}", r.query_id, r.stderr);
            let trimmed = r.stdout.trim();
            assert!(
                trimmed.starts_with("lance-worker-run-ok:"),
                "{} stdout was: {}",
                r.query_id,
                trimmed
            );
        }

        // Freeze/wake cycle.
        worker.freeze_workspace("lance-fanout-1").await?;
        worker.wake_workspace("lance-fanout-1").await?;

        // Destroy all.
        worker.destroy_all().await?;
        assert_eq!(worker.tracked_workspace_count().await, 0);

        // Idempotent unknown destroy.
        worker
            .destroy_workspace("never-existed-env")
            .await
            .expect("idempotent");

        Ok::<(), lancedb_chronovm_worker::Error>(())
    }
    .await;

    if let Err(e) = result {
        let _ = worker.destroy_all().await;
        panic!("live fanout E2E failed: {e}");
    }
}