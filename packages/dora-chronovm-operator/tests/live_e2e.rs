//! Live end-to-end integration tests for the Dora ChronoVM operator.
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
//! The full test sequence exercises the `ChronoVmDoraOperator` ports:
//! 1. `"create_sandbox"` — provision a microVM
//! 2. `"write_file"` / `"read_file"` — file I/O round-trip
//! 3. `"exec"` with cwd+timeout — run a command
//! 4. `"checkpoint"` — take a Merkle CoW snapshot
//! 5. `"fork"` — create a child VM from checkpoint
//! 6. `"sleep"` / `"wake"` — hibernate and resume
//! 7. **`DoraEvent::Stop`** — destroy all sandboxes automatically

use dora_chronovm_operator::{AsyncDoraOperator, ChronoVmDoraOperator, DoraEvent, DoraStatus};
use serde_json::json;

/// Build an operator from environment variables.
///
/// # Panics
///
/// Panics when `CHRONOVM_API_KEY` is unset or empty.
fn test_operator() -> ChronoVmDoraOperator {
    let api_key = std::env::var("CHRONOVM_API_KEY")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .expect("CHRONOVM_API_KEY must be set for live E2E tests");
    ChronoVmDoraOperator::from_api_key(api_key).expect("operator construction")
}

#[tokio::test]
#[ignore]
async fn test_full_operator_lifecycle() {
    let op = test_operator();
    let sandbox_name = "dora-live-e2e";
    let mut created_sandboxes: Vec<String> = vec![sandbox_name.to_string()];

    // ---- 1. create_sandbox ----
    let create_event = DoraEvent::Input {
        id: "create_sandbox".to_string(),
        payload: json!({ "name": sandbox_name }),
    };
    let (status, outputs) = op.on_event(create_event).await.expect("create_sandbox");
    assert_eq!(status, DoraStatus::Continue);
    assert!(!outputs.is_empty());
    let sandbox_id = outputs[0]
        .payload
        .get("sandbox_id")
        .and_then(|v| v.as_str())
        .expect("sandbox_id in output")
        .to_string();
    assert!(!sandbox_id.is_empty(), "sandbox_id should not be empty");

    // ---- 2. write_file / read_file ----
    let test_content = "Hello, ChronoVM from the Dora operator!\n";
    let write_event = DoraEvent::Input {
        id: "write_file".to_string(),
        payload: json!({
            "sandbox": sandbox_name,
            "path": "/workspace/e2e.txt",
            "content": test_content,
        }),
    };
    let (_, outputs) = op.on_event(write_event).await.expect("write_file");
    assert_eq!(outputs[0].id, "file_written");

    let read_event = DoraEvent::Input {
        id: "read_file".to_string(),
        payload: json!({
            "sandbox": sandbox_name,
            "path": "/workspace/e2e.txt",
        }),
    };
    let (_, outputs) = op.on_event(read_event).await.expect("read_file");
    assert_eq!(outputs[0].id, "file_content");
    let read_text = outputs[0].payload.get("text").and_then(|v| v.as_str()).unwrap_or("");
    assert_eq!(
        read_text, test_content,
        "file round-trip mismatch: wrote {test_content:?}, read {read_text:?}"
    );

    // ---- 3. exec with cwd and timeout ----
    let exec_event = DoraEvent::Input {
        id: "exec".to_string(),
        payload: json!({
            "sandbox": sandbox_name,
            "command": "echo hello-from-dora",
            "cwd": "/workspace",
            "timeout_secs": 30,
        }),
    };
    let (_, outputs) = op.on_event(exec_event).await.expect("exec");
    assert_eq!(outputs[0].id, "exec_result");
    assert_eq!(outputs[0].payload.get("exit_code").and_then(|v| v.as_i64()), Some(0));
    assert!(
        outputs[0]
            .payload
            .get("stdout")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .contains("hello-from-dora"),
        "exec stdout should contain the echoed text: {}",
        outputs[0].payload
    );

    // ---- 4. checkpoint ----
    let ckpt_event = DoraEvent::Input {
        id: "checkpoint".to_string(),
        payload: json!({ "sandbox": sandbox_name }),
    };
    let (_, outputs) = op.on_event(ckpt_event).await.expect("checkpoint");
    assert_eq!(outputs[0].id, "checkpoint_created");
    let checkpoint_id = outputs[0]
        .payload
        .get("checkpoint_id")
        .and_then(|v| v.as_str())
        .expect("checkpoint_id in output")
        .to_string();
    assert!(!checkpoint_id.is_empty(), "checkpoint_id should not be empty");

    // ---- 5. fork ----
    let fork_name = "dora-live-e2e-fork";
    created_sandboxes.push(fork_name.to_string());
    let fork_event = DoraEvent::Input {
        id: "fork".to_string(),
        payload: json!({
            "name": fork_name,
            "checkpoint_id": checkpoint_id,
        }),
    };
    let (_, outputs) = op.on_event(fork_event).await.expect("fork");
    assert_eq!(outputs[0].id, "sandbox_forked");
    let fork_id = outputs[0]
        .payload
        .get("sandbox_id")
        .and_then(|v| v.as_str())
        .expect("fork sandbox_id in output")
        .to_string();
    assert!(!fork_id.is_empty(), "fork sandbox_id should not be empty");

    // ---- 6. sleep / wake ----
    let sleep_event = DoraEvent::Input {
        id: "sleep".to_string(),
        payload: json!({ "sandbox": sandbox_name }),
    };
    let (_, outputs) = op.on_event(sleep_event).await.expect("sleep");
    assert_eq!(outputs[0].id, "sandbox_slept");
    assert_eq!(outputs[0].payload.get("state").and_then(|v| v.as_str()), Some("sleeping"));

    let wake_event = DoraEvent::Input {
        id: "wake".to_string(),
        payload: json!({ "sandbox": sandbox_name }),
    };
    let (_, outputs) = op.on_event(wake_event).await.expect("wake");
    assert_eq!(outputs[0].id, "sandbox_woken");
    assert_eq!(outputs[0].payload.get("state").and_then(|v| v.as_str()), Some("ready"));

    // ---- 7. DoraEvent::Stop — auto-cleanup all sandboxes ----
    let stop_event = DoraEvent::Stop;
    let (status, _) = op.on_event(stop_event).await.expect("stop");
    assert_eq!(status, DoraStatus::Stop);
}

#[tokio::test]
#[ignore]
async fn test_destroy_is_idempotent() {
    let op = test_operator();
    let sandbox_name = "dora-idempotent";

    // Create
    let create_event = DoraEvent::Input {
        id: "create_sandbox".to_string(),
        payload: json!({ "name": sandbox_name }),
    };
    op.on_event(create_event).await.expect("create_sandbox");

    // First destroy should succeed.
    let destroy_event = DoraEvent::Input {
        id: "destroy".to_string(),
        payload: json!({ "sandbox": sandbox_name }),
    };
    let (_, outputs) = op.on_event(destroy_event).await.expect("first destroy");
    assert_eq!(outputs[0].id, "sandbox_destroyed");

    // Second destroy should also succeed (idempotent 404 -> Ok).
    let destroy_event2 = DoraEvent::Input {
        id: "destroy".to_string(),
        payload: json!({ "sandbox": sandbox_name }),
    };
    let (_, outputs) = op.on_event(destroy_event2).await.expect("second destroy (idempotent)");
    assert_eq!(outputs[0].id, "sandbox_destroyed");
}

#[tokio::test]
#[ignore]
async fn test_destroy_missing_sandbox_is_ok() {
    let op = test_operator();

    // Destroying a never-created name should still be Ok (404 is idempotent).
    let destroy_event = DoraEvent::Input {
        id: "destroy".to_string(),
        payload: json!({ "sandbox": "dora-never-existed" }),
    };
    let (_, outputs) = op.on_event(destroy_event).await.expect("destroy missing");
    assert_eq!(outputs[0].id, "sandbox_destroyed");
}