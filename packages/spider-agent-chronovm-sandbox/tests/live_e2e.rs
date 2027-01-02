//! Live end-to-end tests for the Spider Agent ChronoVM sandbox adapter.
//!
//! These tests require a live ChronoVM API key in `CHRONOVM_API_KEY` and
//! hit the real ChronoVM Edge REST API.

use spider_agent_chronovm_sandbox::client::{decode_base64_lenient, encode_base64};
use spider_agent_chronovm_sandbox::*;
use serde_json::json;
use std::sync::Arc;

#[tokio::test]
#[ignore]
async fn test_full_lifecycle() {
    let engine = ChronoVmEngine::from_env().unwrap();
    let registry = SpiderChronoVmRegistry::new(Arc::new(engine)).await.unwrap();

    // Create sandbox
    let result = registry
        .dispatch(
            "chronovm_create_sandbox",
            json!({
                "name": "lifecycle-test",
                "template": "coding-agent",
                "vcpus": 2,
                "mem_mib": 2048
            }),
        )
        .await
        .unwrap();

    assert!(result.success);
    let sandbox_id = result.body["sandbox_id"].as_str().unwrap();
    assert!(!sandbox_id.is_empty());

    // Write a file
    let content = b"Hello from ChronoVM!\n";
    let content_b64 = encode_base64(content);
    let result = registry
        .dispatch(
            "chronovm_write_file",
            json!({
                "sandbox_id": "lifecycle-test",
                "path": "/workspace/test.txt",
                "content_b64": content_b64
            }),
        )
        .await
        .unwrap();

    assert!(result.success);
    assert_eq!(result.body["bytes_written"], content.len());

    // Read the file
    let result = registry
        .dispatch(
            "chronovm_read_file",
            json!({
                "sandbox_id": "lifecycle-test",
                "path": "/workspace/test.txt"
            }),
        )
        .await
        .unwrap();

    assert!(result.success);
    let read_b64 = result.body["content_b64"].as_str().unwrap();
    let decoded = decode_base64_lenient(read_b64).unwrap();
    assert_eq!(decoded, content);

    // Execute a command with cwd
    let result = registry
        .dispatch(
            "chronovm_exec",
            json!({
                "sandbox_id": "lifecycle-test",
                "command": "cat /workspace/test.txt",
                "cwd": "/workspace",
                "timeout_secs": 10
            }),
        )
        .await
        .unwrap();

    assert!(result.success);
    assert_eq!(result.body["exit_code"], 0);
    let stdout = result.body["stdout"].as_str().unwrap();
    assert!(stdout.contains("Hello from ChronoVM!"));

    // Checkpoint
    let result = registry
        .dispatch(
            "chronovm_checkpoint",
            json!({
                "sandbox_id": "lifecycle-test"
            }),
        )
        .await
        .unwrap();

    assert!(result.success);
    let ckpt_id = result.body["ckpt_id"].as_str().unwrap();
    assert!(!ckpt_id.is_empty());

    // Fork from checkpoint
    let result = registry
        .dispatch(
            "chronovm_fork",
            json!({
                "ckpt_id": ckpt_id,
                "name": "lifecycle-fork",
                "vcpus": 2,
                "mem_mib": 2048
            }),
        )
        .await
        .unwrap();

    assert!(result.success);
    let fork_id = result.body["sandbox_id"].as_str().unwrap();
    assert!(!fork_id.is_empty());
    assert_ne!(fork_id, sandbox_id);

    // Read the file from the fork (should inherit from checkpoint)
    let result = registry
        .dispatch(
            "chronovm_read_file",
            json!({
                "sandbox_id": "lifecycle-fork",
                "path": "/workspace/test.txt"
            }),
        )
        .await
        .unwrap();

    assert!(result.success);
    let fork_b64 = result.body["content_b64"].as_str().unwrap();
    let fork_decoded = decode_base64_lenient(fork_b64).unwrap();
    assert_eq!(fork_decoded, content);

    // Sleep
    let result = registry
        .dispatch(
            "chronovm_sleep",
            json!({
                "sandbox_id": "lifecycle-test"
            }),
        )
        .await
        .unwrap();

    assert!(result.success);
    assert_eq!(result.body["state"], "sleeping");

    // Wake
    let result = registry
        .dispatch(
            "chronovm_wake",
            json!({
                "sandbox_id": "lifecycle-test"
            }),
        )
        .await
        .unwrap();

    assert!(result.success);
    assert_eq!(result.body["state"], "running");

    // Destroy all
    registry.destroy_all_sandboxes().await.unwrap();

    // Verify destroy
    let result = registry
        .dispatch(
            "chronovm_destroy",
            json!({
                "sandbox_id": "lifecycle-test"
            }),
        )
        .await
        .unwrap();

    assert!(result.success); // Idempotent 404
}

#[tokio::test]
#[ignore]
async fn test_parallel_fork_fanout() {
    let engine = ChronoVmEngine::from_env().unwrap();
    let registry = SpiderChronoVmRegistry::new(Arc::new(engine)).await.unwrap();

    // Create base sandbox
    let result = registry
        .dispatch(
            "chronovm_create_sandbox",
            json!({
                "name": "base-vm",
                "template": "coding-agent",
                "vcpus": 2,
                "mem_mib": 2048
            }),
        )
        .await
        .unwrap();

    assert!(result.success);
    let _base_id = result.body["sandbox_id"].as_str().unwrap();

    // Write base state
    let content = b"Base crawl state\n";
    let content_b64 = encode_base64(content);
    registry
        .dispatch(
            "chronovm_write_file",
            json!({
                "sandbox_id": "base-vm",
                "path": "/workspace/state.txt",
                "content_b64": content_b64
            }),
        )
        .await
        .unwrap();

    // Checkpoint base
    let result = registry
        .dispatch(
            "chronovm_checkpoint",
            json!({
                "sandbox_id": "base-vm"
            }),
        )
        .await
        .unwrap();

    assert!(result.success);
    let ckpt_id = result.body["ckpt_id"].as_str().unwrap();

    // Parallel fanout: 3 branches with different commands
    let branch_commands = vec![
        ("branch-1", "echo 'branch-1 output' > /workspace/result.txt && cat /workspace/result.txt"),
        ("branch-2", "echo 'branch-2 output' > /workspace/result.txt && cat /workspace/result.txt"),
        ("branch-3", "echo 'branch-3 output' > /workspace/result.txt && cat /workspace/result.txt"),
    ];

    let results = registry
        .run_parallel_crawl_fanout(ckpt_id, &branch_commands)
        .await
        .unwrap();

    assert_eq!(results.len(), 3);

    // Verify each branch ran and was cleaned up
    for (name, output) in results {
        assert!(output["success"].as_bool().unwrap());
        assert!(output["exit_code"].as_i64().unwrap() == 0);
        let stdout = output["stdout"].as_str().unwrap();
        assert!(stdout.contains(&name), "expected {name} in stdout: {stdout}");
    }

    // All 3 branch sandboxes were cleaned up, leaving only the base sandbox
    assert_eq!(registry.engine().tracked_sandbox_count().await, 1);

    // Clean up base
    registry.destroy_all_sandboxes().await.unwrap();
    assert_eq!(registry.engine().tracked_sandbox_count().await, 0);
}

#[tokio::test]
#[ignore]
async fn test_idempotent_destroy() {
    let engine = ChronoVmEngine::from_api_key(
        ChronoVmConfig::from_env().unwrap().api_key,
    )
    .unwrap();

    // Destroy a non-existent sandbox should succeed (404 treated as success)
    let result = engine.destroy_sandbox("nonexistent-sandbox").await;
    assert!(result.is_ok());

    // Register and destroy
    engine.register_sandbox("test-destroy", "sbx-test".to_string()).await;
    let result = engine.destroy_registered_sandbox("test-destroy").await;
    assert!(result.is_ok());

    // Destroy again should still succeed
    let result = engine.destroy_registered_sandbox("test-destroy").await;
    assert!(result.is_ok());
}