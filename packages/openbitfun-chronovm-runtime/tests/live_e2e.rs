//! Live end-to-end integration tests for the ChronoVM OpenBitFun PTC runtime.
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
//! 1. `execute` (file upload) — provision a microVM, seed files, run code
//! 2. `execute` (read_file) — verify round-trip
//! 3. `snapshot_session` — take a Merkle CoW checkpoint
//! 4. `fork_session` — create a child VM from checkpoint
//! 5. `sleep_session` / `wake_session` — hibernate and resume
//! 6. **ALWAYS** destroy all created VMs, even on failure (cleanup block)

use openbitfun_chronovm_runtime::{
    client::ChronoVmConfig,
    contract::{Error, PtcExecutionRequest, PtcRuntime},
    ChronoVmPtcRuntime,
};

/// Create a test config from environment variables.
///
/// # Panics
///
/// Panics when `CHRONOVM_API_KEY` is unset or empty.
fn test_config() -> ChronoVmConfig {
    let api_key = std::env::var("CHRONOVM_API_KEY")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .expect("CHRONOVM_API_KEY must be set for live E2E tests");
    ChronoVmConfig::new("https://chronovm.com", api_key)
}

/// Cleanup helper: destroy all sessions.
async fn cleanup_sessions(runtime: &ChronoVmPtcRuntime, sessions: &[String]) {
    for session_id in sessions {
        let _ = runtime.destroy_session(session_id).await;
    }
}

#[tokio::test]
#[ignore]
#[allow(unused_assignments)]
async fn test_full_ptc_lifecycle() {
    let cfg = test_config();
    let runtime = ChronoVmPtcRuntime::new(cfg).expect("runtime construction");

    let mut created_sessions: Vec<String> = Vec::new();
    let mut result: Result<(), Error> = Ok(());

    // ---- 1. Execute with file upload ----
    let session_id = "e2e-test-session";
    let request = PtcExecutionRequest::new(session_id, "cat /workspace/input.txt", "bash")
        .with_file("/workspace/input.txt", b"Hello from E2E test!".to_vec())
        .with_cwd("/workspace")
        .with_timeout(60);

    let response = match runtime.execute(request).await {
        Ok(r) => {
            created_sessions.push(session_id.to_string());
            r
        }
        Err(e) => {
            result = Err(e);
            panic!("execute (file upload) failed: {result:?}");
        }
    };

    if !response.is_success() {
        result = Err(Error::Process(format!(
            "execute returned non-zero exit: {}",
            response.exit_code
        )));
        cleanup_sessions(&runtime, &created_sessions).await;
        panic!("execute (file upload) failed");
    }

    if !response.stdout.contains("Hello from E2E test!") {
        result = Err(Error::Invalid(
            "file round-trip mismatch: stdout missing expected content".to_string(),
        ));
        cleanup_sessions(&runtime, &created_sessions).await;
        panic!("file round-trip mismatch");
    }

    // ---- 2. Execute with read_file (reuse session) ----
    let read_request = PtcExecutionRequest::new(
        session_id,
        "base64 /workspace/input.txt",
        "bash",
    )
    .with_cwd("/workspace");

    let read_response = match runtime.execute(read_request).await {
        Ok(r) => r,
        Err(e) => {
            result = Err(e);
            cleanup_sessions(&runtime, &created_sessions).await;
            panic!("execute (read_file) failed: {result:?}");
        }
    };

    if !read_response.is_success() {
        result = Err(Error::Process(format!(
            "read_file returned non-zero exit: {}",
            read_response.exit_code
        )));
        cleanup_sessions(&runtime, &created_sessions).await;
        panic!("read_file failed");
    }

    // ---- 3. Snapshot session ----
    let snapshot = match runtime.snapshot_session(session_id).await {
        Ok(s) => s,
        Err(e) => {
            result = Err(e);
            cleanup_sessions(&runtime, &created_sessions).await;
            panic!("snapshot_session failed: {result:?}");
        }
    };

    if snapshot.checkpoint_id.is_empty() {
        result = Err(Error::Decode {
            operation: "snapshot_session",
            message: "checkpoint_id is empty".to_string(),
        });
        cleanup_sessions(&runtime, &created_sessions).await;
        panic!("snapshot_session returned empty checkpoint_id");
    }

    // ---- 4. Fork session ----
    let fork_session_id = "e2e-forked-session";
    let fork_result = match runtime
        .fork_session(&snapshot, fork_session_id)
        .await
    {
        Ok(id) => {
            created_sessions.push(id.clone());
            id
        }
        Err(e) => {
            result = Err(e);
            cleanup_sessions(&runtime, &created_sessions).await;
            panic!("fork_session failed: {result:?}");
        }
    };

    if fork_result != fork_session_id {
        result = Err(Error::Invalid(
            "fork_session returned wrong session id".to_string(),
        ));
        cleanup_sessions(&runtime, &created_sessions).await;
        panic!("fork_session returned wrong session id");
    }

    // ---- 5. Verify fork inherits state ----
    let verify_request = PtcExecutionRequest::new(
        fork_session_id,
        "cat /workspace/input.txt",
        "bash",
    )
    .with_cwd("/workspace");

    let verify_response = match runtime.execute(verify_request).await {
        Ok(r) => r,
        Err(e) => {
            result = Err(e);
            cleanup_sessions(&runtime, &created_sessions).await;
            panic!("execute (fork verification) failed: {result:?}");
        }
    };

    if !verify_response.is_success() || !verify_response.stdout.contains("Hello from E2E test!") {
        result = Err(Error::Invalid(
            "fork did not inherit state correctly".to_string(),
        ));
        cleanup_sessions(&runtime, &created_sessions).await;
        panic!("fork did not inherit state correctly");
    }

    // ---- 6. Sleep / wake ----
    if let Err(e) = runtime.sleep_session(session_id).await {
        result = Err(e);
        cleanup_sessions(&runtime, &created_sessions).await;
        panic!("sleep_session failed: {result:?}");
    }

    if let Err(e) = runtime.wake_session(session_id).await {
        result = Err(e);
        cleanup_sessions(&runtime, &created_sessions).await;
        panic!("wake_session failed: {result:?}");
    }

    // ---- Final cleanup ----
    cleanup_sessions(&runtime, &created_sessions).await;

    // If we made it here, the test passed.
    if let Err(e) = result {
        panic!("unexpected error: {e:?}");
    }
}

#[tokio::test]
#[ignore]
async fn test_validation_without_http() {
    let cfg = test_config();
    let runtime = ChronoVmPtcRuntime::new(cfg).expect("runtime construction");

    // Test that validation happens BEFORE any HTTP request.
    let request = PtcExecutionRequest::new("", "code", "bash");
    let result = runtime.execute(request).await;
    assert!(result.is_err());
    if let Err(e) = result {
        assert_eq!(e.kind(), openbitfun_chronovm_runtime::ErrorKind::Invalid);
    }
}

#[tokio::test]
#[ignore]
async fn test_destroy_idempotent() {
    let cfg = test_config();
    let runtime = ChronoVmPtcRuntime::new(cfg).expect("runtime construction");

    // Destroy a session that was never created — should succeed (404 is OK).
    let result = runtime.destroy_session("nonexistent-session").await;
    assert!(
        result.is_ok(),
        "destroy of nonexistent session should be idempotent"
    );
}