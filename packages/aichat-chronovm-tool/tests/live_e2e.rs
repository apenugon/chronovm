//! Live E2E test for aichat-chronovm-tool.
//!
//! Runs a full lifecycle: create -> write_file -> read_file -> exec -> checkpoint -> fork -> sleep/wake -> destroy.
//! Marked `#[ignore]` so it can be run with `cargo test --test live_e2e -- --ignored`.
//!
//! Requires `CHRONOVM_API_KEY` to be set.

#![forbid(unsafe_code)]

use aichat_chronovm_tool::{ChronoVmAiChatRunner, Error};
use std::time::{SystemTime, UNIX_EPOCH};

/// Generate a simple unique suffix based on timestamp.
fn unique_suffix() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis()
        .to_string()
}

/// Safely destroy a sandbox, ignoring errors.
async fn safe_destroy(runner: &ChronoVmAiChatRunner, name: &str) {
    let _ = runner
        .execute_tool("chronovm_destroy", &serde_json::json!({"sandbox_id": name}).to_string())
        .await;
}

#[tokio::test]
#[ignore]
async fn test_live_e2e_lifecycle() {
    // Read API key from environment
    let api_key = std::env::var("CHRONOVM_API_KEY")
        .unwrap_or_else(|_| panic!("CHRONOVM_API_KEY must be set for live E2E test"));

    // Build runner
    let runner = ChronoVmAiChatRunner::from_api_key(&api_key)
        .expect("failed to build runner");

    let mut created_sandboxes: Vec<String> = Vec::new();

    // 1. Create sandbox
    let sandbox_name = format!("e2e-test-{}", unique_suffix());
    let create_result = runner
        .execute_tool(
            "chronovm_create_sandbox",
            &serde_json::json!({"name": sandbox_name.clone()}).to_string(),
        )
        .await
        .unwrap_or_else(|e| panic!("chronovm_create_sandbox failed: {e}"));

    assert_eq!(create_result["success"], true);
    assert!(create_result["sandbox_id"].as_str().is_some());
    let _sandbox_id = create_result["sandbox_id"].as_str().unwrap().to_string();
    created_sandboxes.push(sandbox_name.clone());

    // 2. Write a file
    let file_path = "/workspace/test-file.txt";
    let file_content = b"Hello from aichat E2E test!";
    let content_b64 = aichat_chronovm_tool::client::encode_base64(file_content);

    let write_result = runner
        .execute_tool(
            "chronovm_write_file",
            &serde_json::json!({
                "sandbox_id": sandbox_name,
                "path": file_path,
                "content_b64": content_b64
            })
            .to_string(),
        )
        .await
        .unwrap_or_else(|e| panic!("chronovm_write_file failed: {e}"));

    assert_eq!(write_result["success"], true);
    assert_eq!(write_result["bytes_written"], file_content.len());

    // 3. Read the file back
    let read_result = runner
        .execute_tool(
            "chronovm_read_file",
            &serde_json::json!({
                "sandbox_id": sandbox_name,
                "path": file_path
            })
            .to_string(),
        )
        .await
        .unwrap_or_else(|e| panic!("chronovm_read_file failed: {e}"));

    assert_eq!(read_result["success"], true);
    let read_b64 = read_result["content_b64"].as_str().unwrap();
    let read_content = aichat_chronovm_tool::client::decode_base64_lenient(read_b64)
        .expect("failed to decode read file");
    assert_eq!(read_content, file_content);

    // 4. Exec a command
    let exec_result = runner
        .execute_tool(
            "chronovm_exec",
            &serde_json::json!({
                "sandbox_id": sandbox_name,
                "command": "cat /workspace/test-file.txt"
            })
            .to_string(),
        )
        .await
        .unwrap_or_else(|e| panic!("chronovm_exec failed: {e}"));

    assert_eq!(exec_result["success"], true);
    assert_eq!(exec_result["exit_code"], 0);

    // 5. Exec with cwd and timeout
    let exec_result2 = runner
        .execute_tool(
            "chronovm_exec",
            &serde_json::json!({
                "sandbox_id": sandbox_name,
                "command": "pwd",
                "cwd": "/workspace",
                "timeout_secs": 10
            })
            .to_string(),
        )
        .await
        .unwrap_or_else(|e| panic!("chronovm_exec with cwd/timeout failed: {e}"));

    assert_eq!(exec_result2["success"], true);
    assert!(exec_result2["stdout"].as_str().unwrap().contains("workspace"));

    // 6. Checkpoint the sandbox
    let checkpoint_result = runner
        .execute_tool(
            "chronovm_checkpoint",
            &serde_json::json!({"sandbox_id": sandbox_name}).to_string(),
        )
        .await
        .unwrap_or_else(|e| panic!("chronovm_checkpoint failed: {e}"));

    assert_eq!(checkpoint_result["success"], true);
    let ckpt_id = checkpoint_result["ckpt_id"]
        .as_str()
        .unwrap_or_else(|| panic!("checkpoint response missing ckpt_id"));

    // 7. Fork from the checkpoint
    let fork_name = format!("e2e-fork-{}", unique_suffix());
    let fork_result = runner
        .execute_tool(
            "chronovm_fork",
            &serde_json::json!({
                "ckpt_id": ckpt_id,
                "name": fork_name
            })
            .to_string(),
        )
        .await
        .unwrap_or_else(|e| panic!("chronovm_fork failed: {e}"));

    assert_eq!(fork_result["success"], true);
    let _fork_sandbox_id = fork_result["sandbox_id"].as_str().unwrap();
    created_sandboxes.push(fork_name.clone());

    // 8. Verify forked sandbox has the same file
    let read_fork_result = runner
        .execute_tool(
            "chronovm_read_file",
            &serde_json::json!({
                "sandbox_id": fork_name,
                "path": file_path
            })
            .to_string(),
        )
        .await
        .unwrap_or_else(|e| panic!("chronovm_read_file on fork failed: {e}"));

    assert_eq!(read_fork_result["success"], true);
    let fork_content = aichat_chronovm_tool::client::decode_base64_lenient(
        read_fork_result["content_b64"].as_str().unwrap(),
    )
    .expect("failed to decode forked file");
    assert_eq!(fork_content, file_content);

    // 9. Sleep the original sandbox
    let sleep_result = runner
        .execute_tool(
            "chronovm_sleep",
            &serde_json::json!({"sandbox_id": sandbox_name}).to_string(),
        )
        .await
        .unwrap_or_else(|e| panic!("chronovm_sleep failed: {e}"));

    assert_eq!(sleep_result["success"], true);
    assert_eq!(sleep_result["state"], "sleeping");

    // 10. Wake the original sandbox
    let wake_result = runner
        .execute_tool(
            "chronovm_wake",
            &serde_json::json!({"sandbox_id": sandbox_name}).to_string(),
        )
        .await
        .unwrap_or_else(|e| panic!("chronovm_wake failed: {e}"));

    assert_eq!(wake_result["success"], true);
    assert_eq!(wake_result["state"], "running");

    // 11. Destroy all created sandboxes (cleanup)
    for sbx in &created_sandboxes {
        safe_destroy(&runner, sbx).await;
    }
}

#[tokio::test]
#[ignore]
async fn test_live_destroy_idempotent() {
    let api_key = std::env::var("CHRONOVM_API_KEY")
        .unwrap_or_else(|_| panic!("CHRONOVM_API_KEY must be set for live E2E test"));

    let runner = ChronoVmAiChatRunner::from_api_key(&api_key)
        .expect("failed to build runner");

    // Destroy a non-existent sandbox (should be idempotent Ok)
    let destroy_result = runner
        .execute_tool(
            "chronovm_destroy",
            &serde_json::json!({"sandbox_id": "nonexistent-sandbox-xyz-123"}).to_string(),
        )
        .await;

    // Should either succeed or return a "unavailable" error (404)
    match destroy_result {
        Ok(v) => assert_eq!(v["success"], true),
        Err(Error::Unavailable(_)) => {} // 404 is fine
        Err(e) => panic!("unexpected error: {e}"),
    }
}