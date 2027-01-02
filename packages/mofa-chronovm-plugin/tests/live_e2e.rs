//! Live E2E tests for `mofa-chronovm-plugin`.
//!
//! Test 1 runs the full plugin lifecycle through the real ChronoVM Edge API:
//! init -> start -> create -> write -> read -> exec (w/ cwd) -> checkpoint ->
//! fork -> read on fork -> hitl_transition(FreezeForApproval) ->
//! hitl_transition(ResumeAfterApproval) -> stop cleanup, plus an idempotent
//! destroy. Every created sandbox (original AND fork) is destroyed on
//! completion, even when an assertion panics mid-way (via a guard drop).
//!
//! Test 2 verifies destroy idempotency for a never-created sandbox.
//!
//! Marked `#[ignore]`; run with:
//!
//! ```bash
//! CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored --nocapture
//! ```

#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use mofa_chronovm_plugin::client::{decode_base64_lenient, encode_base64};
use mofa_chronovm_plugin::{
    AgentPlugin, AgentToolPlugin, HitlAction, MofaChronoVmPlugin, PluginState,
    ToolPluginAdapter,
};
use serde_json::json;

/// Generate a unique suffix based on the current wall-clock time.
fn unique_suffix() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system time after epoch")
        .as_millis()
        .to_string()
}

/// Best-effort cleanup guard: destroys every tracked sandbox when dropped so
/// a mid-test panic never leaks a microVM.
struct CleanupGuard {
    plugin: Arc<MofaChronoVmPlugin>,
}

impl CleanupGuard {
    fn new(plugin: Arc<MofaChronoVmPlugin>) -> Self {
        Self { plugin }
    }
}

impl Drop for CleanupGuard {
    fn drop(&mut self) {
        // Best-effort: never panic inside Drop. Only attempt cleanup when a
        // tokio runtime is live (the test harness always has one).
        if tokio::runtime::Handle::try_current().is_ok() {
            let plugin = Arc::clone(&self.plugin);
            tokio::spawn(async move {
                let _ = plugin.engine().destroy_all_sandboxes().await;
            });
        }
    }
}

#[tokio::test]
#[ignore]
async fn test_live_e2e_full_plugin_lifecycle() {
    let api_key = std::env::var("CHRONOVM_API_KEY")
        .unwrap_or_else(|_| panic!("CHRONOVM_API_KEY must be set for live E2E test"));

    let plugin = Arc::new(
        MofaChronoVmPlugin::from_api_key(&api_key).expect("build plugin"),
    );
    let guard = CleanupGuard::new(Arc::clone(&plugin));

    // 1. Lifecycle: Unloaded -> Initialized -> Running
    assert_eq!(plugin.state(), PluginState::Unloaded);
    plugin.init().await.expect("init");
    assert_eq!(plugin.state(), PluginState::Initialized);
    plugin.start().await.expect("start");
    assert_eq!(plugin.state(), PluginState::Running);

    // Tool schemas are exportable through the MoFA ToolPlugin seam.
    let adapter = ToolPluginAdapter::new(Arc::clone(&plugin) as Arc<dyn AgentToolPlugin>);
    assert_eq!(adapter.schemas().len(), 9);

    // 2. Create sandbox
    let sandbox_name = format!("mofa-e2e-{}", unique_suffix());
    let created = plugin
        .execute(
            "create_sandbox",
            json!({"name": sandbox_name, "template": "coding-agent", "vcpus": 2, "mem_mib": 2048}),
        )
        .await
        .expect("create_sandbox");
    assert_eq!(created["success"], true);
    let sandbox_id = created["sandbox_id"].as_str().expect("sandbox_id").to_string();
    assert!(!sandbox_id.is_empty());

    // 3. Write a file
    let file_path = "/workspace/mofa-e2e.txt";
    let file_content = b"Hello from the MoFA ChronoVM plugin E2E test!";
    let write = plugin
        .execute(
            "write_file",
            json!({
                "sandbox_id": sandbox_name,
                "path": file_path,
                "content_b64": encode_base64(file_content)
            }),
        )
        .await
        .expect("write_file");
    assert_eq!(write["success"], true);
    assert_eq!(write["bytes_written"], json!(file_content.len()));

    // 4. Read the file back
    let read = plugin
        .execute("read_file", json!({"sandbox_id": sandbox_name, "path": file_path}))
        .await
        .expect("read_file");
    assert_eq!(read["success"], true);
    let read_b64 = read["content_b64"].as_str().expect("content_b64");
    let read_content = decode_base64_lenient(read_b64).expect("decode read content");
    assert_eq!(read_content, file_content);

    // 5. Exec with cwd
    let exec = plugin
        .execute(
            "exec",
            json!({"sandbox_id": sandbox_name, "command": "pwd", "cwd": "/workspace"}),
        )
        .await
        .expect("exec");
    assert_eq!(exec["success"], true);
    assert_eq!(exec["exit_code"], json!(0));
    assert!(exec["stdout"].as_str().expect("stdout").contains("workspace"));

    // 6. Checkpoint
    let checkpoint = plugin
        .execute("checkpoint", json!({"sandbox_id": sandbox_name}))
        .await
        .expect("checkpoint");
    assert_eq!(checkpoint["success"], true);
    let ckpt_id = checkpoint["ckpt_id"].as_str().expect("ckpt_id").to_string();

    // 7. Fork from the checkpoint (registered under a NEW logical name)
    let fork_name = format!("mofa-e2e-fork-{}", unique_suffix());
    let fork = plugin
        .execute("fork", json!({"ckpt_id": ckpt_id, "name": fork_name}))
        .await
        .expect("fork");
    assert_eq!(fork["success"], true);
    let fork_sandbox_id = fork["sandbox_id"].as_str().expect("fork sandbox_id").to_string();
    assert_ne!(fork_sandbox_id, sandbox_id, "fork must be a distinct sandbox");

    // Both the original AND the fork are registered.
    let tracked = plugin.engine().tracked_sandbox_count().await;
    assert!(tracked >= 2, "both created and forked sandboxes must be tracked");

    // 8. The fork inherited the file (Merkle CoW checkpoint fidelity)
    let read_fork = plugin
        .execute("read_file", json!({"sandbox_id": fork_name, "path": file_path}))
        .await
        .expect("read_file on fork");
    assert_eq!(read_fork["success"], true);
    let fork_content = decode_base64_lenient(read_fork["content_b64"].as_str().expect("content_b64"))
        .expect("decode fork content");
    assert_eq!(fork_content, file_content);

    // 9. HITL: freeze to $0/hr awaiting approval
    let frozen = plugin
        .hitl_transition(&sandbox_name, HitlAction::FreezeForApproval)
        .await
        .expect("freeze");
    assert_eq!(frozen["success"], true);
    assert_eq!(frozen["state"], json!("sleeping"));
    assert_eq!(frozen["billing"], json!("$0/hr"));

    // 10. HITL: resume after approval
    let resumed = plugin
        .hitl_transition(&sandbox_name, HitlAction::ResumeAfterApproval)
        .await
        .expect("resume");
    assert_eq!(resumed["success"], true);
    assert_eq!(resumed["state"], json!("running"));

    // The VM is alive again after resume.
    let probe = plugin
        .execute("exec", json!({"sandbox_id": sandbox_name, "command": "echo alive"}))
        .await
        .expect("post-resume exec");
    assert_eq!(probe["success"], true);
    assert!(probe["stdout"].as_str().expect("stdout").contains("alive"));

    // 11. stop() cleanly destroys ALL tracked sandboxes (original + fork)
    plugin.stop().await.expect("stop cleanup");
    assert_eq!(plugin.state(), PluginState::Stopped);
    assert_eq!(plugin.engine().tracked_sandbox_count().await, 0);

    // 12. Idempotent destroy of an already-destroyed sandbox (404 -> Ok)
    plugin
        .engine()
        .destroy_sandbox(&sandbox_id)
        .await
        .expect("idempotent destroy of destroyed sandbox");
    plugin
        .engine()
        .destroy_sandbox(&fork_sandbox_id)
        .await
        .expect("idempotent destroy of destroyed fork");

    drop(guard); // no-op: everything already destroyed by stop()
}

#[tokio::test]
#[ignore]
async fn test_live_destroy_idempotent_unknown_sandbox() {
    let api_key = std::env::var("CHRONOVM_API_KEY")
        .unwrap_or_else(|_| panic!("CHRONOVM_API_KEY must be set for live E2E test"));

    let plugin =
        MofaChronoVmPlugin::from_api_key(&api_key).expect("build plugin");

    // Destroying a never-created sandbox must succeed (404 treated as OK).
    plugin
        .engine()
        .destroy_sandbox("nonexistent-sandbox-xyz-123")
        .await
        .expect("destroy of unknown sandbox must be idempotent Ok");

    // Also through the action surface: destroy on an untracked name resolves
    // verbatim and the engine treats 404 as success.
    plugin.init().await.expect("init");
    plugin.start().await.expect("start");
    let result = plugin
        .execute("destroy", json!({"sandbox_id": "nonexistent-sandbox-xyz-124"}))
        .await
        .expect("destroy action on unknown sandbox");
    assert_eq!(result["success"], true);
    plugin.stop().await.expect("stop");
}