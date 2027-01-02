//! Live end-to-end integration tests for the ChronoVM exo backend.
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
//! 1. `create_managed_agent` — provision a microVM
//! 2. `write_artifact` / `read_artifact` — file I/O round-trip
//! 3. `configure_thread` — materialize a thread
//! 4. `exec_in_agent` — run a command
//! 5. `checkpoint_agent` — take a Merkle CoW snapshot
//! 6. `fork_agent` — create a child VM from checkpoint
//! 7. `sleep_agent` / `wake_agent` — hibernate and resume
//! 8. **ALWAYS** destroy all created VMs, even on failure (cleanup block)

use exo_chronovm_backend::{
    backend::ChronoVmAgentBackend,
    contract::{AgentBackend, AgentDefinition, SessionEnd, SessionId, ThreadOptions},
    error::BackendError,
};

/// Create a test config from environment variables.
///
/// # Panics
///
/// Panics when `CHRONOVM_API_KEY` is unset or empty.
fn test_config() -> exo_chronovm_backend::client::ChronoVmConfig {
    let api_key = std::env::var("CHRONOVM_API_KEY")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .expect("CHRONOVM_API_KEY must be set for live E2E tests");
    exo_chronovm_backend::client::ChronoVmConfig::new("https://chronovm.com", api_key)
}

/// Cleanup helper: destroy all sandboxes in the list.
async fn cleanup_sandboxes(backend: &ChronoVmAgentBackend, sandboxes: &[String]) {
    for sandbox_id in sandboxes {
        let _ = backend.destroy_sandbox_by_id(sandbox_id).await;
    }
}

#[tokio::test]
#[ignore]
#[allow(unused_assignments)]
async fn test_full_agent_lifecycle() {
    let cfg = test_config();
    let backend = ChronoVmAgentBackend::new(cfg).expect("backend construction");

    let mut created_sandboxes: Vec<String> = Vec::new();
    let mut result: Result<(), BackendError> = Ok(());

    // ---- 1. create_managed_agent ----
    let definition = AgentDefinition::new("test-agent")
        .with_workspace_dir("/workspace")
        .with_env("TEST_VAR", "test_value");
    let handle = match backend
        .create_managed_agent(&definition, "test-agent", "test-agent")
        .await
    {
        Ok(h) => {
            created_sandboxes.push(h.sandbox_id.clone());
            h
        }
        Err(e) => {
            result = Err(e);
            panic!("create_managed_agent failed: {result:?}");
        }
    };

    // ---- 2. write_artifact / read_artifact ----
    let test_content = b"Hello, ChronoVM from exo backend!";
    if let Err(e) = backend
        .write_artifact(&handle, "/workspace/test.txt", test_content)
        .await
    {
        result = Err(e);
        cleanup_sandboxes(&backend, &created_sandboxes).await;
        panic!("write_artifact failed: {result:?}");
    }

    let read_bytes = match backend.read_artifact(&handle, "/workspace/test.txt").await {
        Ok(bytes) => bytes,
        Err(e) => {
            result = Err(e);
            cleanup_sandboxes(&backend, &created_sandboxes).await;
            panic!("read_artifact failed: {result:?}");
        }
    };
    if read_bytes != test_content {
        result = Err(BackendError::Invalid(format!(
            "artifact round-trip mismatch: expected {test_content:?}, got {read_bytes:?}"
        )));
        cleanup_sandboxes(&backend, &created_sandboxes).await;
        panic!("artifact round-trip mismatch");
    }

    // ---- 3. configure_thread ----
    let thread_options = ThreadOptions::from_harness("claude-code").with_timeout(300);
    if let Err(e) = backend
        .configure_thread(&handle, "thread-1", true, &thread_options)
        .await
    {
        result = Err(e);
        cleanup_sandboxes(&backend, &created_sandboxes).await;
        panic!("configure_thread failed: {result:?}");
    }

    // ---- 4. exec_in_agent ----
    let exec_opts = ThreadOptions::from_harness("claude-code");
    let outcome = match backend
        .exec_in_agent(&handle, "echo 'exec test success'", &exec_opts)
        .await
    {
        Ok(o) => o,
        Err(e) => {
            result = Err(e);
            cleanup_sandboxes(&backend, &created_sandboxes).await;
            panic!("exec_in_agent failed: {result:?}");
        }
    };
    if !outcome.is_success() {
        result = Err(BackendError::Process(format!(
            "exec_in_agent returned non-zero exit: {}",
            outcome.exit_code
        )));
        cleanup_sandboxes(&backend, &created_sandboxes).await;
        panic!("exec_in_agent failed");
    }

    // ---- 5. checkpoint_agent ----
    let _ckpt_id = match backend.checkpoint_agent(&handle).await {
        Ok(id) => id,
        Err(e) => {
            result = Err(e);
            cleanup_sandboxes(&backend, &created_sandboxes).await;
            panic!("checkpoint_agent failed: {result:?}");
        }
    };

    // ---- 6. fork_agent ----
    let fork_handle = match backend.fork_agent(&handle, "test-fork").await {
        Ok(h) => {
            created_sandboxes.push(h.sandbox_id.clone());
            h
        }
        Err(e) => {
            result = Err(e);
            cleanup_sandboxes(&backend, &created_sandboxes).await;
            panic!("fork_agent failed: {result:?}");
        }
    };

    // ---- 7. sleep_agent / wake_agent ----
    if let Err(e) = backend.sleep_agent(&handle).await {
        result = Err(e);
        cleanup_sandboxes(&backend, &created_sandboxes).await;
        panic!("sleep_agent failed: {result:?}");
    }

    if let Err(e) = backend.wake_agent(&handle).await {
        result = Err(e);
        cleanup_sandboxes(&backend, &created_sandboxes).await;
        panic!("wake_agent failed: {result:?}");
    }

    // ---- 8. end_session (destroy fork) ----
    let session_id = SessionId::new("test-session");
    if let Err(e) = backend
        .end_session(&fork_handle, &session_id, SessionEnd::Destroy)
        .await
    {
        result = Err(e);
        cleanup_sandboxes(&backend, &created_sandboxes).await;
        panic!("end_session (fork) failed: {result:?}");
    }

    // ---- Final cleanup ----
    cleanup_sandboxes(&backend, &created_sandboxes).await;

    // If we made it here, the test passed.
    if let Err(e) = result {
        panic!("unexpected error: {e:?}");
    }
}

#[tokio::test]
#[ignore]
async fn test_validation_without_http() {
    let cfg = test_config();
    let backend = ChronoVmAgentBackend::new(cfg).expect("backend construction");

    // Test that validation happens BEFORE any HTTP request.
    let definition = AgentDefinition::default(); // empty name = invalid
    let result = backend.create_managed_agent(&definition, "", "").await;
    assert!(result.is_err());
    if let Err(e) = result {
        assert_eq!(e.kind(), exo_chronovm_backend::BackendErrorKind::Invalid);
    }
}

#[tokio::test]
#[ignore]
async fn test_destroy_idempotent() {
    let cfg = test_config();
    let backend = ChronoVmAgentBackend::new(cfg).expect("backend construction");

    // Destroy a sandbox id that was never created — should succeed (404 is OK).
    let result = backend
        .destroy_sandbox_by_id("sbx-nonexistent-12345")
        .await;
    assert!(
        result.is_ok(),
        "destroy of nonexistent sandbox should be idempotent"
    );
}