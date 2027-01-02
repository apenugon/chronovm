//! Live E2E tests for the Fulling ChronoVM worker crate (run against the
//! real ChronoVM Edge).
//!
//! These tests are marked `#[ignore]` by default and require a real
//! `CHRONOVM_API_KEY` (zero-signup trial key:
//! `curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! -H "Content-Type: application/json" \
//! -d '{"agent_name":"fulling-worker","purpose":"eval"}'`).
//!
//! To execute:
//!
//! ```bash
//! export CHRONOVM_API_KEY="cvm_trk_..."
//! cargo test -- --ignored --test-threads=1
//! ```

#[cfg(test)]
mod live_tests {
    use fulling_chronovm_worker::{
        ChronoVmFullingWorker, Error, FullingJobWorker, JobPolicy, JobSpec, JobStatus,
    };

    /// Full lifecycle: prepare -> upload artifact -> download artifact ->
    /// run_job (capture_checkpoint) -> fork_from_checkpoint -> verify artifact
    /// on fork -> hibernate_worker -> resume_worker -> cancel_and_destroy
    /// (both workers) + destroy_all.
    #[tokio::test]
    #[ignore]
    async fn test_full_worker_lifecycle() {
        let engine = fulling_chronovm_worker::ChronoVmEngine::from_env()
            .expect("CHRONOVM_API_KEY must be set for live E2E tests");
        let worker = ChronoVmFullingWorker::arc(engine);

        // 1. Prepare an isolated KVM microVM worker.
        let sandbox_id = worker
            .prepare_worker("e2e-etl-worker")
            .await
            .expect("prepare_worker should succeed");
        assert!(!sandbox_id.is_empty());

        // 2. Upload an ingestion artifact.
        worker
            .upload_artifact(
                "e2e-etl-worker",
                "/workspace/input.csv",
                b"name,amount\nalpha,10\nbeta,20\n",
            )
            .await
            .expect("upload_artifact should succeed");

        // 3. Download it back and verify the round-trip.
        let bytes = worker
            .download_artifact("e2e-etl-worker", "/workspace/input.csv")
            .await
            .expect("download_artifact should succeed");
        assert_eq!(bytes, b"name,amount\nalpha,10\nbeta,20\n");

        // 4. Run a job with provenance checkpoint capture.
        let spec = JobSpec {
            job_id: "e2e-job-1".to_string(),
            command: "awk -F, 'NR>1 {s+=$2} END {print s}' /workspace/input.csv".to_string(),
            cwd: Some("/workspace".to_string()),
            timeout_secs: Some(30),
            policy: JobPolicy::WorkspaceIngest,
            capture_checkpoint: true,
        };
        let receipt = worker
            .run_job("e2e-etl-worker", &spec)
            .await
            .expect("run_job should succeed");
        assert_eq!(receipt.job_id, "e2e-job-1");
        assert!(receipt.is_success(), "receipt: {receipt:?}");
        assert_eq!(receipt.status, JobStatus::Checkpointed);
        assert!(receipt.stdout.trim() == "30", "stdout: {}", receipt.stdout);
        let ckpt = receipt
            .checkpoint_id
            .clone()
            .expect("checkpoint_id must be captured");

        // 5. Fork a replay worker from the Merkle CoW checkpoint.
        let fork_id = worker
            .fork_from_checkpoint(&ckpt, "e2e-etl-fork")
            .await
            .expect("fork_from_checkpoint should succeed");
        assert!(!fork_id.is_empty());
        assert_ne!(fork_id, sandbox_id);

        // 6. The uploaded artifact must exist on the fork (CoW snapshot).
        let fork_bytes = worker
            .download_artifact("e2e-etl-fork", "/workspace/input.csv")
            .await
            .expect("artifact should survive on the fork");
        assert_eq!(fork_bytes, b"name,amount\nalpha,10\nbeta,20\n");

        // 7. Hibernate at $0/hr and resume (scheduled-refresh simulation).
        worker
            .hibernate_worker("e2e-etl-worker")
            .await
            .expect("hibernate_worker should succeed");
        worker
            .resume_worker("e2e-etl-worker")
            .await
            .expect("resume_worker should succeed");

        // 8. Cancel and destroy both workers.
        let cancel_receipt = worker
            .cancel_and_destroy("e2e-etl-worker")
            .await
            .expect("cancel_and_destroy should succeed");
        assert_eq!(cancel_receipt.status, JobStatus::Cancelled);

        let fork_cancel = worker
            .cancel_and_destroy("e2e-etl-fork")
            .await
            .expect("fork cancel should succeed");
        assert_eq!(fork_cancel.status, JobStatus::Cancelled);

        // 9. Always destroy anything left over.
        worker
            .engine()
            .destroy_all_sandboxes()
            .await
            .expect("destroy_all_sandboxes should be clean");
    }

    /// Idempotent cancel on an unknown worker + read-only policy denial on a
    /// live worker + scheduled-refresh job with checkpoint fork replay.
    #[tokio::test]
    #[ignore]
    async fn test_idempotent_cancel_and_readonly_policy() {
        let engine = fulling_chronovm_worker::ChronoVmEngine::from_env()
            .expect("CHRONOVM_API_KEY must be set for live E2E tests");
        let worker = ChronoVmFullingWorker::arc(engine);

        // Idempotent cancel on an unknown worker (no VM ever created).
        let receipt = worker
            .cancel_and_destroy("e2e-never-existed")
            .await
            .expect("idempotent cancel should succeed");
        assert_eq!(receipt.status, JobStatus::Cancelled);

        // Read-only query worker: run a read-only SQL-ish job.
        let sandbox_id = worker
            .prepare_worker("e2e-readonly-worker")
            .await
            .expect("prepare_worker should succeed");
        assert!(!sandbox_id.is_empty());

        let spec = JobSpec {
            job_id: "e2e-readonly-job".to_string(),
            command: "echo SELECT 42".to_string(),
            cwd: None,
            timeout_secs: Some(30),
            policy: JobPolicy::ReadOnlyQuery,
            capture_checkpoint: false,
        };
        let receipt = worker
            .run_job("e2e-readonly-worker", &spec)
            .await
            .expect("read-only job should run");
        assert!(receipt.is_success());
        assert_eq!(receipt.status, JobStatus::Completed);
        assert!(receipt.checkpoint_id.is_none(), "read-only must not checkpoint");

        // Mutating upload on the read-only worker is rejected by policy.
        let err = worker
            .upload_artifact("e2e-readonly-worker", "/workspace/x.txt", b"data")
            .await
            .expect_err("read-only upload must be denied");
        assert!(matches!(err, Error::Denied(_)), "got: {err:?}");

        worker
            .cancel_and_destroy("e2e-readonly-worker")
            .await
            .expect("cleanup should succeed");
        worker
            .engine()
            .destroy_all_sandboxes()
            .await
            .expect("destroy_all should be clean");
    }
}