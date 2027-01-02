//! Live E2E tests for the XERJ ChronoVM indexer crate (run against the
//! real ChronoVM Edge).
//!
//! These tests are marked `#[ignore]` by default and require a real
//! `CHRONOVM_API_KEY` (zero-signup trial key:
//! `curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! -H "Content-Type: application/json" \
//! -d '{"agent_name":"xerj-indexer","purpose":"eval"}'`).
//!
//! To execute:
//!
//! ```bash
//! export CHRONOVM_API_KEY="cvm_trk_..."
//! cargo test -- --ignored --test-threads=1
//! ```

#[cfg(test)]
mod live_tests {
    use xerj_chronovm_indexer::{
        CorpusSpec, Error, IndexMode, MemoryEntry, XerjSandboxIndexer, ChronoVmXerjIndexer,
    };

    /// Full lifecycle: prepare_corpus -> ingest_document -> read_document ->
    /// write_memory -> read_memory -> run_index_command (with cwd) ->
    /// snapshot_index -> fork_query_worker -> read_memory on forked worker ->
    /// sleep_corpus -> wake_corpus -> destroy_corpus + idempotent destroy on
    /// unknown corpus. Always destroys all tracked sandboxes on completion.
    #[tokio::test]
    #[ignore]
    async fn test_full_corpus_lifecycle() {
        let indexer = ChronoVmXerjIndexer::from_env_or_demo();

        let result = async {
            // 1. Prepare an isolated KVM microVM corpus.
            let spec = CorpusSpec::new("xerj-e2e-corpus").with_mode(IndexMode::Hybrid);
            let sandbox_id = indexer.prepare_corpus(&spec).await?;
            assert!(!sandbox_id.is_empty());

            // 2. Ingest a document (simulating an untrusted repo file).
            indexer
                .ingest_document(
                    "xerj-e2e-corpus",
                    "/workspace/docs/guide.md",
                    b"# XERJ Guide\nThis is a test document.",
                )
                .await?;

            // 3. Read it back and verify the round-trip.
            let doc = indexer
                .read_document("xerj-e2e-corpus", "/workspace/docs/guide.md")
                .await?;
            assert_eq!(doc, b"# XERJ Guide\nThis is a test document.");

            // 4. Write a /__memory agentic memory entry.
            let mem_entry = MemoryEntry::new("xerj-e2e", "scan-status", "complete");
            indexer.write_memory("xerj-e2e-corpus", &mem_entry).await?;

            // 5. Read it back.
            let mem_value = indexer
                .read_memory("xerj-e2e-corpus", &mem_entry)
                .await?;
            assert_eq!(mem_value, "complete");

            // 6. Run an index command with cwd.
            let out = indexer
                .run_index_command(
                    "xerj-e2e-corpus",
                    "cat docs/guide.md",
                    Some("/workspace"),
                    Some(30),
                )
                .await?;
            assert!(out.is_success(), "index command failed: {out:?}");
            assert!(out.stdout.contains("XERJ Guide"));

            // 7. Capture a Merkle CoW index snapshot.
            let snap = indexer.snapshot_index("xerj-e2e-corpus").await?;
            assert!(!snap.ckpt_id.is_empty());
            assert_eq!(snap.corpus_name, "xerj-e2e-corpus");
            assert_eq!(snap.mode, IndexMode::Hybrid);

            // 8. Fork a query worker from the snapshot.
            let fork_id = indexer
                .fork_query_worker(&snap, "xerj-e2e-query-worker")
                .await?;
            assert!(!fork_id.is_empty());
            assert_ne!(fork_id, sandbox_id);

            // 9. The memory entry must exist on the fork (CoW snapshot).
            let forked_mem = indexer
                .read_memory("xerj-e2e-query-worker", &mem_entry)
                .await?;
            assert_eq!(forked_mem, "complete");

            // 10. Sleep the corpus at $0/hr and wake it.
            indexer.sleep_corpus("xerj-e2e-corpus").await?;
            indexer.wake_corpus("xerj-e2e-corpus").await?;

            // 11. Destroy both corpus and query worker.
            indexer.destroy_corpus("xerj-e2e-corpus").await?;
            indexer.destroy_corpus("xerj-e2e-query-worker").await?;

            // 12. Idempotent destroy on an unknown corpus (should succeed).
            indexer.destroy_corpus("never-existed").await?;

            Ok::<(), Error>(())
        }
        .await;

        // Always destroy anything left over.
        let _ = indexer.engine().destroy_all_sandboxes().await;
        result.expect("live corpus lifecycle");
    }

    /// Idempotent destroy on an unknown corpus and memory path-traversal
    /// rejection on a live corpus.
    #[tokio::test]
    #[ignore]
    async fn test_idempotent_destroy_and_memory_validation() {
        let indexer = ChronoVmXerjIndexer::from_env_or_demo();

        // Idempotent destroy on an unknown corpus (no VM ever created).
        let result = indexer.destroy_corpus("e2e-never-existed").await;
        let _ = indexer.engine().destroy_all_sandboxes().await;
        assert!(result.is_ok(), "idempotent destroy should succeed");

        // Prepare a corpus for memory validation tests.
        let spec = CorpusSpec::new("e2e-validation-corpus");
        indexer.prepare_corpus(&spec).await.expect("prepare");

        // Safe memory key should succeed.
        let safe = MemoryEntry::new("ns", "safe-key", "value");
        indexer
            .write_memory("e2e-validation-corpus", &safe)
            .await
            .expect("safe write should succeed");
        let read_back = indexer
            .read_memory("e2e-validation-corpus", &safe)
            .await
            .expect("safe read should succeed");
        assert_eq!(read_back, "value");

        // Path-traversal key should be rejected.
        let traversal = MemoryEntry::new("ns", "../escape", "value");
        let err = indexer
            .write_memory("e2e-validation-corpus", &traversal)
            .await
            .expect_err("traversal write should be rejected");
        assert!(matches!(err, Error::Invalid(_)), "got: {err:?}");

        indexer
            .destroy_corpus("e2e-validation-corpus")
            .await
            .expect("cleanup");
        indexer
            .engine()
            .destroy_all_sandboxes()
            .await
            .expect("destroy_all should be clean");
    }
}
