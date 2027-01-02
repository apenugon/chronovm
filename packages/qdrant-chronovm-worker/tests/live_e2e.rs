//! Live end-to-end tests against a real ChronoVM microVM.
//!
//! Run with:
//! ```bash
//! CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
//! ```
//!
//! Both tests install a tiny `/usr/local/bin/qdrant-bench` executable shim
//! inside the warm `coding-agent` microVM before calling `run_bench` /
//! `fanout_benches_cow`, so real bench commands pass end-to-end with exit 0
//! and `.trim()`-checked stdout.

use qdrant_chronovm_worker::{
    ChronoVmQdrantWorker, QdrantBenchSpec, QdrantDistance, QdrantKvmWorker, QdrantWorkspaceSpec,
};

/// The qdrant-bench shim install script: writes a POSIX shell script to
/// `/usr/local/bin/qdrant-bench` that accepts `--collection/--distance/--dim/
/// --top-k [--ef] [--filter]` flags and echoes a deterministic success line.
const QDRANT_BENCH_SHIM_INSTALL_SCRIPT: &str = r#"cat > /usr/local/bin/qdrant-bench <<'QDRANT_SHIM_EOF'
#!/bin/sh
# tiny qdrant-bench shim for E2E testing
collection=""
prev=""
for arg in "$@"; do
  if [ "$prev" = "--collection" ]; then
    collection="$arg"
  fi
  prev="$arg"
done
if [ -n "$collection" ]; then
  echo "qdrant-bench-run-ok: $collection"
  exit 0
fi
echo "qdrant-bench-shim: unsupported invocation: $*"
exit 1
QDRANT_SHIM_EOF
chmod +x /usr/local/bin/qdrant-bench"#;

/// Full lifecycle: provision_workspace -> sync_collection_config -> install
/// qdrant-bench shim -> run_bench -> read_workspace_file ->
/// snapshot_collection_workspace -> fanout_benches_cow (2 branches) ->
/// freeze/wake -> destroy_all.
#[tokio::test]
#[ignore]
async fn live_qdrant_full_lifecycle() {
    let worker = ChronoVmQdrantWorker::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("worker");

    let result = async {
        // Provision a warm workspace microVM.
        let ws = worker
            .provision_workspace(
                &QdrantWorkspaceSpec::new("qdrant-e2e-1", "/data/qdrant", "/workspace")
                    .with_env("CI", "true"),
            )
            .await?;
        assert!(!ws.sandbox_id.is_empty());
        assert!(ws.is_ready());

        // Sync a collection config into the microVM.
        worker
            .sync_collection_config(
                "qdrant-e2e-1",
                r#"{"vectors":{"size":384,"distance":"Cosine"}}"#,
            )
            .await?;

        // Install the qdrant-bench shim.
        let sb = ws.sandbox_id.clone();
        worker
            .engine()
            .exec_in(&sb, QDRANT_BENCH_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Run a real RAG retrieval bench.
        let outcome = worker
            .run_bench(
                "qdrant-e2e-1",
                &QdrantBenchSpec::new("retrieval-0", "/usr/local/bin/qdrant-bench", "docs")
                    .with_distance(QdrantDistance::Cosine)
                    .with_vector_dim(384)
                    .with_top_k(10)
                    .with_env("RAG_ENV", "remote-kvm")
                    .with_timeout(60),
            )
            .await?;
        assert_eq!(outcome.exit_code, 0, "stderr: {}", outcome.stderr);
        assert!(
            outcome.stdout.trim().contains("qdrant-bench-run-ok: docs"),
            "stdout was: {}",
            outcome.stdout
        );

        // Read the collection config back.
        let config_bytes = worker
            .read_workspace_file("qdrant-e2e-1", "/workspace/qdrant-collection.json")
            .await?;
        let config_str = String::from_utf8_lossy(&config_bytes);
        assert!(config_str.contains("\"Cosine\""), "config was: {config_str}");

        // Snapshot the warm workspace.
        let snap = worker
            .snapshot_collection_workspace("qdrant-e2e-1", "after-seed")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());
        assert!(snap.cache_key.contains("after-seed"));

        // Fan out 2 parallel CoW branches: retrieval + quantization bench.
        let report = worker
            .fanout_benches_cow(
                "qdrant-e2e-1",
                &snap,
                &[
                    QdrantBenchSpec::new(
                        "rag-eval",
                        "/usr/local/bin/qdrant-bench",
                        "rag-corpus",
                    )
                    .with_top_k(5),
                    QdrantBenchSpec::new("quant-bench", "/usr/local/bin/qdrant-bench", "docs")
                        .with_ef_search(128),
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
                r.stdout.trim().contains("qdrant-bench-run-ok:"),
                "branch {} stdout was: {}",
                r.job_id,
                r.stdout
            );
        }

        // Freeze at $0/hr, then wake.
        worker.freeze_workspace("qdrant-e2e-1").await?;
        let frozen_ws = worker.get_workspace("qdrant-e2e-1").await.expect("ws");
        assert!(frozen_ws.frozen);
        worker.wake_workspace("qdrant-e2e-1").await?;
        let woke_ws = worker.get_workspace("qdrant-e2e-1").await.expect("ws");
        assert!(!woke_ws.frozen);

        // Tear down.
        worker.destroy_all().await?;
        assert_eq!(worker.tracked_workspace_count().await, 0);
        Ok::<(), qdrant_chronovm_worker::Error>(())
    }
    .await;

    if let Err(e) = result {
        // Best-effort cleanup on failure.
        let _ = worker.destroy_all().await;
        panic!("live E2E failed: {e}");
    }
}

/// Parallel fanout-only lifecycle: provision -> install shim -> snapshot ->
/// fanout_benches_cow with 3 branches -> verify all pass -> freeze/wake ->
/// destroy_all + idempotent unknown destroy.
#[tokio::test]
#[ignore]
async fn live_qdrant_parallel_fanout() {
    let worker = ChronoVmQdrantWorker::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("worker");

    let result = async {
        // Provision.
        let ws = worker.provision_workspace(&QdrantWorkspaceSpec::new(
            "qdrant-fanout-1",
            "/data/qdrant",
            "/workspace",
        ))
        .await?;
        assert!(!ws.sandbox_id.is_empty());

        // Install qdrant-bench shim.
        worker
            .engine()
            .exec_in(&ws.sandbox_id, QDRANT_BENCH_SHIM_INSTALL_SCRIPT, None, Some(60))
            .await?;

        // Snapshot.
        let snap = worker
            .snapshot_collection_workspace("qdrant-fanout-1", "fanout-ready")
            .await?;
        assert!(!snap.checkpoint_id.is_empty());

        // Fan out 3 branches across eval shards.
        let report = worker
            .fanout_benches_cow(
                "qdrant-fanout-1",
                &snap,
                &[
                    QdrantBenchSpec::new("rag-eval", "/usr/local/bin/qdrant-bench", "rag")
                        .with_top_k(5),
                    QdrantBenchSpec::new(
                        "quant-bench",
                        "/usr/local/bin/qdrant-bench",
                        "quant",
                    )
                    .with_distance(QdrantDistance::Euclid),
                    QdrantBenchSpec::new(
                        "agent-eval",
                        "/usr/local/bin/qdrant-bench",
                        "agents",
                    )
                    .with_filter_json(r#"{"must":[{"key":"split","match":"eval"}]}"#),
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
                trimmed.starts_with("qdrant-bench-run-ok:"),
                "{} stdout was: {}",
                r.job_id,
                trimmed
            );
        }

        // Freeze/wake cycle.
        worker.freeze_workspace("qdrant-fanout-1").await?;
        worker.wake_workspace("qdrant-fanout-1").await?;

        // Destroy all.
        worker.destroy_all().await?;
        assert_eq!(worker.tracked_workspace_count().await, 0);

        // Idempotent unknown destroy.
        worker
            .destroy_workspace("never-existed-env")
            .await
            .expect("idempotent");

        Ok::<(), qdrant_chronovm_worker::Error>(())
    }
    .await;

    if let Err(e) = result {
        let _ = worker.destroy_all().await;
        panic!("live fanout E2E failed: {e}");
    }
}