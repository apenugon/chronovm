//! Live end-to-end integration tests for the zeroshot ChronoVM cluster worker backend.
//!
//! These tests run against the real ChronoVM Edge REST service. They are
//! ignored by default (`#[ignore]`) and only run when `CHRONOVM_API_KEY` is
//! set in the environment.
//!
//! # Running
//!
//! ```bash
//! CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored --nocapture
//! ```
//!
//! # Lifecycle
//!
//! The full test sequence:
//! 1. `spawn_worker` — provision a microVM
//! 2. `put_artifact` / `get_artifact` — file I/O round-trip
//! 3. `run_task` — run a command
//! 4. `checkpoint_worker` — take a Merkle CoW snapshot
//! 5. `fork_worker` — create a child VM from checkpoint
//! 6. `sleep_worker` / `wake_worker` — hibernate and resume
//! 7. **ALWAYS** destroy all created VMs, even on failure (cleanup block)

use zeroshot_chronovm_worker::{
    contract::{ClusterWorkerBackend, WorkerSpec},
    error::Error,
    ChronoVmWorkerBackend,
};

/// Create a test config from environment variables.
///
/// # Panics
///
/// Panics when `CHRONOVM_API_KEY` is unset or empty.
fn test_backend() -> ChronoVmWorkerBackend {
    let api_key = std::env::var("CHRONOVM_API_KEY")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .expect("CHRONOVM_API_KEY must be set for live E2E tests");
    ChronoVmWorkerBackend::from_api_key(api_key).expect("backend construction")
}

/// Cleanup helper: destroy all workers in the list.
async fn cleanup_workers(backend: &ChronoVmWorkerBackend, worker_ids: &[String]) {
    for worker_id in worker_ids {
        let _ = backend.terminate_worker(worker_id).await;
    }
}

#[tokio::test]
#[ignore]
#[allow(unused_assignments)]
async fn test_full_worker_lifecycle() {
    let backend = test_backend();

    let mut created_workers: Vec<String> = Vec::new();
    let mut result: Result<(), Error> = Ok(());

    // ---- 1. spawn_worker ----
    let spec = WorkerSpec::new("live-e2e-worker")
        .with_workspace_dir("/workspace")
        .with_env("TEST_VAR", "test_value");
    let handle = match backend.spawn_worker(&spec).await {
        Ok(h) => {
            created_workers.push(h.worker_id.clone());
            h
        }
        Err(e) => {
            result = Err(e);
            panic!("spawn_worker failed: {result:?}");
        }
    };

    assert!(!handle.sandbox_id.is_empty(), "sandbox_id should not be empty");
    assert_eq!(
        handle.protocol_version,
        "openengine.cluster/v6",
        "protocol_version should match"
    );

    // ---- 2. put_artifact / get_artifact ----
    let test_content = b"Hello, ChronoVM from zeroshot backend!";
    if let Err(e) = backend
        .put_artifact(&handle.worker_id, "/workspace/test.txt", test_content)
        .await
    {
        result = Err(e);
        cleanup_workers(&backend, &created_workers).await;
        panic!("put_artifact failed: {result:?}");
    }

    let read_bytes = match backend
        .get_artifact(&handle.worker_id, "/workspace/test.txt")
        .await
    {
        Ok(bytes) => bytes,
        Err(e) => {
            result = Err(e);
            cleanup_workers(&backend, &created_workers).await;
            panic!("get_artifact failed: {result:?}");
        }
    };
    if read_bytes != test_content {
        result = Err(Error::Invalid(format!(
            "artifact round-trip mismatch: wrote {} bytes, read {} bytes",
            test_content.len(),
            read_bytes.len()
        )));
        cleanup_workers(&backend, &created_workers).await;
        panic!("artifact round-trip failed: {result:?}");
    }

    // ---- 3. run_task ----
    let run_req =
        zeroshot_chronovm_worker::contract::RunRequest::new(&handle.worker_id, "echo hello")
            .with_timeout(60);
    let observation = match backend.run_task(&run_req).await {
        Ok(obs) => obs,
        Err(e) => {
            result = Err(e);
            cleanup_workers(&backend, &created_workers).await;
            panic!("run_task failed: {result:?}");
        }
    };

    if observation.exit_code != 0 {
        result = Err(Error::Process(format!(
            "run_task exited {}: {}",
            observation.exit_code, observation.stderr
        )));
        cleanup_workers(&backend, &created_workers).await;
        panic!("run_task failed: {result:?}");
    }

    // ---- 4. checkpoint_worker ----
    let checkpoint = match backend.checkpoint_worker(&handle.worker_id).await {
        Ok(ckpt) => ckpt,
        Err(e) => {
            result = Err(e);
            cleanup_workers(&backend, &created_workers).await;
            panic!("checkpoint_worker failed: {result:?}");
        }
    };
    assert!(
        !checkpoint.checkpoint_id.is_empty(),
        "checkpoint_id should not be empty"
    );

    // ---- 5. fork_worker ----
    let fork_handle = match backend
        .fork_worker(&checkpoint, "live-e2e-fork")
        .await
    {
        Ok(h) => {
            created_workers.push(h.worker_id.clone());
            h
        }
        Err(e) => {
            result = Err(e);
            cleanup_workers(&backend, &created_workers).await;
            panic!("fork_worker failed: {result:?}");
        }
    };
    assert!(
        !fork_handle.sandbox_id.is_empty(),
        "fork sandbox_id should not be empty"
    );

    // ---- 6. sleep_worker / wake_worker ----
    if let Err(e) = backend.sleep_worker(&handle.worker_id).await {
        result = Err(e);
        cleanup_workers(&backend, &created_workers).await;
        panic!("sleep_worker failed: {result:?}");
    }

    if let Err(e) = backend.wake_worker(&handle.worker_id).await {
        result = Err(e);
        cleanup_workers(&backend, &created_workers).await;
        panic!("wake_worker failed: {result:?}");
    }

    // ---- 7. terminate_worker (idempotent) ----
    for worker_id in &created_workers {
        if let Err(e) = backend.terminate_worker(worker_id).await {
            // Log but don't fail the test on cleanup errors.
            eprintln!("WARNING: terminate_worker({worker_id}) failed: {e}");
        }
    }
}

#[tokio::test]
#[ignore]
async fn test_terminate_is_idempotent() {
    let backend = test_backend();

    let spec = WorkerSpec::new("idempotent-test");
    let handle = backend
        .spawn_worker(&spec)
        .await
        .expect("spawn_worker");

    // First terminate should succeed.
    backend
        .terminate_worker(&handle.worker_id)
        .await
        .expect("first terminate");

    // Second terminate should also succeed (idempotent).
    backend
        .terminate_worker(&handle.worker_id)
        .await
        .expect("second terminate (idempotent)");
}