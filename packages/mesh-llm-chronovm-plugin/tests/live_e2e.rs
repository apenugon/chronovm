//! Optional live end-to-end smoke test, gated on `CHRONOVM_API_KEY`.
//!
//! Run with:
//! ```bash
//! CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored
//! ```
//!
//! Skipped (no network) when the env var is unset.

use mesh_llm_chronovm_plugin::{MeshLlmChronoVmPlugin, ToolCallRequest};
use serde_json::json;

fn req(name: &str, arguments: serde_json::Value) -> ToolCallRequest {
    ToolCallRequest {
        name: name.to_string(),
        arguments,
    }
}

#[tokio::test]
#[ignore = "requires CHRONOVM_API_KEY and live Edge access"]
async fn live_full_sandbox_lifecycle() {
    let Ok(api_key) = std::env::var("CHRONOVM_API_KEY") else {
        eprintln!("CHRONOVM_API_KEY unset — skipping");
        return;
    };
    let plugin = MeshLlmChronoVmPlugin::new(
        "https://chronovm.com/edge/v1",
        Some(api_key),
    )
    .expect("client");

    // health
    let health = plugin.health().await.expect("health");
    assert!(health.is_object());

    // create
    let created = plugin
        .call_operation(req(
            "chronovm_create_sandbox",
            json!({"template": "coding-agent", "vcpus": 2, "mem_mib": 2048}),
        ))
        .await;
    assert!(!created.is_error, "create failed: {}", created.text());
    let sandbox_id = created
        .structured_content
        .expect("structured")
        .get("sandbox_id")
        .and_then(serde_json::Value::as_str)
        .expect("sandbox_id")
        .to_string();

    // exec
    let exec = plugin
        .call_operation(req(
            "chronovm_exec",
            json!({"sandbox_id": sandbox_id, "command": "echo mesh-live-ok"}),
        ))
        .await;
    assert!(!exec.is_error, "exec failed: {}", exec.text());
    assert!(exec.text().contains("mesh-live-ok"));

    // file round-trip with tab + emoji
    let content = "tab\there 🚀\n";
    let write = plugin
        .call_operation(req(
            "chronovm_write_file",
            json!({"sandbox_id": sandbox_id, "path": "/tmp/mesh.txt", "content": content}),
        ))
        .await;
    assert!(!write.is_error, "write failed: {}", write.text());
    let read = plugin
        .call_operation(req(
            "chronovm_read_file",
            json!({"sandbox_id": sandbox_id, "path": "/tmp/mesh.txt"}),
        ))
        .await;
    assert!(!read.is_error, "read failed: {}", read.text());
    assert_eq!(read.text(), content);

    // checkpoint
    let ckpt = plugin
        .call_operation(req(
            "chronovm_checkpoint",
            json!({"sandbox_id": sandbox_id}),
        ))
        .await;
    assert!(!ckpt.is_error, "checkpoint failed: {}", ckpt.text());
    let ckpt_id = ckpt
        .structured_content
        .expect("structured")
        .get("checkpoint_id")
        .and_then(serde_json::Value::as_str)
        .expect("checkpoint_id")
        .to_string();

    // fork from checkpoint
    let fork = plugin
        .call_operation(req(
            "chronovm_fork",
            json!({"checkpoint_id": ckpt_id, "vcpus": 2, "mem_mib": 2048}),
        ))
        .await;
    assert!(!fork.is_error, "fork failed: {}", fork.text());
    let fork_id = fork
        .structured_content
        .expect("fork structured")
        .get("sandbox_id")
        .and_then(serde_json::Value::as_str)
        .expect("fork sandbox_id")
        .to_string();

    // Verify forked VM inherited the written file!
    let fork_read = plugin
        .call_operation(req(
            "chronovm_read_file",
            json!({"sandbox_id": fork_id, "path": "/tmp/mesh.txt"}),
        ))
        .await;
    assert!(!fork_read.is_error, "fork read failed: {}", fork_read.text());
    assert_eq!(fork_read.text(), content);

    // sleep / wake
    let sleep = plugin
        .call_operation(req("chronovm_sleep", json!({"sandbox_id": sandbox_id})))
        .await;
    assert!(!sleep.is_error, "sleep failed: {}", sleep.text());
    let wake = plugin
        .call_operation(req("chronovm_wake", json!({"sandbox_id": sandbox_id})))
        .await;
    assert!(!wake.is_error, "wake failed: {}", wake.text());

    // destroy both (parent + fork)
    let destroy_fork = plugin
        .call_operation(req("chronovm_destroy", json!({"sandbox_id": fork_id})))
        .await;
    assert!(!destroy_fork.is_error, "destroy fork failed: {}", destroy_fork.text());
    let destroy = plugin
        .call_operation(req("chronovm_destroy", json!({"sandbox_id": sandbox_id})))
        .await;
    assert!(!destroy.is_error, "destroy failed: {}", destroy.text());
}