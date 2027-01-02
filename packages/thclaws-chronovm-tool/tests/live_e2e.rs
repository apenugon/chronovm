//! Live E2E test for thclaws-chronovm-tool.
//!
//! Runs a full lifecycle: create -> write_file -> read_file -> exec (with cwd) ->
//! checkpoint -> fork -> read on fork -> sleep -> wake -> destroy + idempotent destroy.
//! Marked `#[ignore]` so it can be run with `cargo test --test live_e2e -- --ignored`.
//!
//! Requires `CHRONOVM_API_KEY` to be set.

#![forbid(unsafe_code)]

use serde_json::json;
use std::time::{SystemTime, UNIX_EPOCH};
use thclaws_chronovm_tool::{client, ChronoVmToolset, Error};

/// Generate a simple unique suffix based on timestamp.
fn unique_suffix() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system time")
        .as_millis()
        .to_string()
}

/// Safely destroy a sandbox, ignoring errors.
async fn safe_destroy(toolset: &ChronoVmToolset, name: &str) {
    if let Some(destroy_tool) = toolset.get("chronovm_destroy") {
        let _ = destroy_tool
            .call(json!({"sandbox_id": name}))
            .await;
    }
}

#[tokio::test]
#[ignore]
async fn test_live_e2e_full_lifecycle() {
    // Read API key from environment
    let api_key = std::env::var("CHRONOVM_API_KEY")
        .unwrap_or_else(|_| panic!("CHRONOVM_API_KEY must be set for live E2E test"));

    // Build toolset
    let toolset = ChronoVmToolset::from_api_key(&api_key).expect("failed to build toolset");

    let mut created_sandboxes: Vec<String> = Vec::new();

    // 1. Create sandbox
    let sandbox_name = format!("e2e-test-{}", unique_suffix());
    let create_tool = toolset
        .get("chronovm_create_sandbox")
        .expect("create_sandbox tool not registered");

    let create_result = create_tool
        .call(json!({"name": sandbox_name.clone()}))
        .await
        .unwrap_or_else(|e| panic!("chronovm_create_sandbox failed: {e}"));

    let create_json: serde_json::Value = serde_json::from_str(&create_result)
        .expect("create result not valid JSON");

    assert_eq!(create_json["success"], true);
    assert!(create_json["sandbox_id"].as_str().is_some());
    created_sandboxes.push(sandbox_name.clone());

    // 2. Write a file
    let file_path = "/workspace/test-file.txt";
    let file_content = b"Hello from thClaws E2E test!";
    let content_b64 = client::encode_base64(file_content);

    let write_tool = toolset
        .get("chronovm_write_file")
        .expect("write_file tool not registered");

    let write_result = write_tool
        .call(json!({
            "sandbox_id": sandbox_name,
            "path": file_path,
            "content_b64": content_b64
        }))
        .await
        .unwrap_or_else(|e| panic!("chronovm_write_file failed: {e}"));

    let write_json: serde_json::Value = serde_json::from_str(&write_result)
        .expect("write result not valid JSON");

    assert_eq!(write_json["success"], true);
    assert_eq!(write_json["bytes_written"], file_content.len());

    // 3. Read the file back
    let read_tool = toolset
        .get("chronovm_read_file")
        .expect("read_file tool not registered");

    let read_result = read_tool
        .call(json!({
            "sandbox_id": sandbox_name,
            "path": file_path
        }))
        .await
        .unwrap_or_else(|e| panic!("chronovm_read_file failed: {e}"));

    let read_json: serde_json::Value = serde_json::from_str(&read_result)
        .expect("read result not valid JSON");

    assert_eq!(read_json["success"], true);
    let read_b64 = read_json["content_b64"].as_str().expect("missing content_b64");
    let read_content = client::decode_base64_lenient(read_b64).expect("failed to decode read file");
    assert_eq!(read_content, file_content);

    // 4. Exec a command
    let exec_tool = toolset
        .get("chronovm_exec")
        .expect("exec tool not registered");

    let exec_result = exec_tool
        .call(json!({
            "sandbox_id": sandbox_name,
            "command": "cat /workspace/test-file.txt"
        }))
        .await
        .unwrap_or_else(|e| panic!("chronovm_exec failed: {e}"));

    let exec_json: serde_json::Value = serde_json::from_str(&exec_result)
        .expect("exec result not valid JSON");

    assert_eq!(exec_json["success"], true);
    assert_eq!(exec_json["exit_code"], 0);

    // 5. Exec with cwd and timeout
    let exec_result2 = exec_tool
        .call(json!({
            "sandbox_id": sandbox_name,
            "command": "pwd",
            "cwd": "/workspace",
            "timeout_secs": 10
        }))
        .await
        .unwrap_or_else(|e| panic!("chronovm_exec with cwd/timeout failed: {e}"));

    let exec_json2: serde_json::Value = serde_json::from_str(&exec_result2)
        .expect("exec result2 not valid JSON");

    assert_eq!(exec_json2["success"], true);
    assert!(exec_json2["stdout"].as_str().unwrap().contains("workspace"));

    // 6. Checkpoint the sandbox
    let checkpoint_tool = toolset
        .get("chronovm_checkpoint")
        .expect("checkpoint tool not registered");

    let checkpoint_result = checkpoint_tool
        .call(json!({"sandbox_id": sandbox_name}))
        .await
        .unwrap_or_else(|e| panic!("chronovm_checkpoint failed: {e}"));

    let checkpoint_json: serde_json::Value = serde_json::from_str(&checkpoint_result)
        .expect("checkpoint result not valid JSON");

    assert_eq!(checkpoint_json["success"], true);
    let ckpt_id = checkpoint_json["ckpt_id"]
        .as_str()
        .unwrap_or_else(|| panic!("checkpoint response missing ckpt_id"));

    // 7. Fork from the checkpoint
    let fork_name = format!("e2e-fork-{}", unique_suffix());
    let fork_tool = toolset.get("chronovm_fork").expect("fork tool not registered");

    let fork_result = fork_tool
        .call(json!({
            "ckpt_id": ckpt_id,
            "name": fork_name
        }))
        .await
        .unwrap_or_else(|e| panic!("chronovm_fork failed: {e}"));

    let fork_json: serde_json::Value = serde_json::from_str(&fork_result)
        .expect("fork result not valid JSON");

    assert_eq!(fork_json["success"], true);
    let _fork_sandbox_id = fork_json["sandbox_id"].as_str().expect("missing fork sandbox_id");
    created_sandboxes.push(fork_name.clone());

    // 8. Verify forked sandbox has the same file
    let read_fork_result = read_tool
        .call(json!({
            "sandbox_id": fork_name,
            "path": file_path
        }))
        .await
        .unwrap_or_else(|e| panic!("chronovm_read_file on fork failed: {e}"));

    let read_fork_json: serde_json::Value = serde_json::from_str(&read_fork_result)
        .expect("read fork result not valid JSON");

    assert_eq!(read_fork_json["success"], true);
    let fork_content_b64 = read_fork_json["content_b64"]
        .as_str()
        .expect("missing fork content_b64");
    let fork_content = client::decode_base64_lenient(fork_content_b64)
        .expect("failed to decode forked file");
    assert_eq!(fork_content, file_content);

    // 9. Sleep the original sandbox
    let sleep_tool = toolset.get("chronovm_sleep").expect("sleep tool not registered");

    let sleep_result = sleep_tool
        .call(json!({"sandbox_id": sandbox_name}))
        .await
        .unwrap_or_else(|e| panic!("chronovm_sleep failed: {e}"));

    let sleep_json: serde_json::Value = serde_json::from_str(&sleep_result)
        .expect("sleep result not valid JSON");

    assert_eq!(sleep_json["success"], true);
    assert_eq!(sleep_json["state"], "sleeping");

    // 10. Wake the original sandbox
    let wake_tool = toolset.get("chronovm_wake").expect("wake tool not registered");

    let wake_result = wake_tool
        .call(json!({"sandbox_id": sandbox_name}))
        .await
        .unwrap_or_else(|e| panic!("chronovm_wake failed: {e}"));

    let wake_json: serde_json::Value = serde_json::from_str(&wake_result)
        .expect("wake result not valid JSON");

    assert_eq!(wake_json["success"], true);
    assert_eq!(wake_json["state"], "running");

    // 11. Destroy all created sandboxes (cleanup)
    for sbx in &created_sandboxes {
        safe_destroy(&toolset, sbx).await;
    }

    // Verify all destroyed
    assert_eq!(toolset.engine().tracked_sandbox_count().await, 0);
}

#[tokio::test]
#[ignore]
async fn test_live_destroy_idempotent() {
    let api_key = std::env::var("CHRONOVM_API_KEY")
        .unwrap_or_else(|_| panic!("CHRONOVM_API_KEY must be set for live E2E test"));

    let toolset = ChronoVmToolset::from_api_key(&api_key).expect("failed to build toolset");

    // Destroy a non-existent sandbox (should be idempotent Ok)
    let destroy_tool = toolset
        .get("chronovm_destroy")
        .expect("destroy tool not registered");

    let destroy_result = destroy_tool
        .call(json!({"sandbox_id": "nonexistent-sandbox-xyz-123"}))
        .await;

    // Should either succeed or return a "unavailable" error (404)
    match destroy_result {
        Ok(output) => {
            let result_json: serde_json::Value = serde_json::from_str(&output)
                .expect("destroy result not valid JSON");
            assert_eq!(result_json["success"], true);
        }
        Err(Error::Unavailable(_)) => {} // 404 is fine
        Err(e) => panic!("unexpected error: {e}"),
    }
}