//! Live end-to-end tests against the real ChronoVM Edge API (`https://chronovm.com`).
//!
//! Ignored by default; run with:
//! `CHRONOVM_API_KEY="cvm_..." cargo test --test live_e2e -- --ignored --nocapture`

use mistralrs_chronovm_tool::{
    client::encode_base64, AgentToolkit, CalledFunction, ChronoVmAgentToolkit, ChronoVmConfig,
    Error,
};
use std::sync::Arc;

fn test_toolkit() -> ChronoVmAgentToolkit {
    let api_key = std::env::var("CHRONOVM_API_KEY")
        .expect("CHRONOVM_API_KEY must be set to run live_e2e tests");
    let base_url =
        std::env::var("CHRONOVM_BASE_URL").unwrap_or_else(|_| "https://chronovm.com".to_string());
    let cfg = ChronoVmConfig::new(base_url, api_key);
    ChronoVmAgentToolkit::new(cfg).expect("create toolkit")
}

async fn invoke_registered(
    toolkit: &ChronoVmAgentToolkit,
    tool_name: &str,
    args: serde_json::Value,
) -> Result<serde_json::Value, Error> {
    let registrations = toolkit.register_all();
    let reg = registrations
        .iter()
        .find(|r| r.spec.name == tool_name)
        .unwrap_or_else(|| panic!("missing tool registration {tool_name}"));
    let cb = Arc::clone(&reg.callback);
    let call = CalledFunction::new(tool_name, args.to_string());
    let raw: String = cb(call).await?;
    serde_json::from_str(&raw).map_err(|e| Error::Decode {
        operation: tool_name.to_string(),
        message: format!("invalid json response: {e}"),
    })
}

async fn cleanup_sandboxes(toolkit: &ChronoVmAgentToolkit, ids: &[String]) {
    for id in ids {
        let _ = invoke_registered(
            toolkit,
            "chronovm_destroy",
            serde_json::json!({ "sandbox_id": id }),
        )
        .await;
    }
}

#[tokio::test]
#[ignore = "requires live CHRONOVM_API_KEY"]
async fn test_full_agent_toolkit_lifecycle() {
    let toolkit = test_toolkit();
    let mut created: Vec<String> = Vec::new();

    let run = async {
        // 1. Create via registered async callback
        let c = invoke_registered(
            &toolkit,
            "chronovm_create_sandbox",
            serde_json::json!({ "template": "coding-agent", "vcpus": 2, "mem_mib": 1024 }),
        )
        .await?;
        let sbx_id = c["sandbox_id"]
            .as_str()
            .ok_or_else(|| Error::Decode {
                operation: "create".to_string(),
                message: "missing sandbox_id".to_string(),
            })?
            .to_string();
        created.push(sbx_id.clone());

        // 2. Write + read file round-trip
        let content = "hello mistral.rs microvm!\nline 2\n";
        let expected_b64 = encode_base64(content.as_bytes());
        let _ = invoke_registered(
            &toolkit,
            "chronovm_write_file",
            serde_json::json!({
                "sandbox_id": sbx_id,
                "path": "/workspace/mrs_test.txt",
                "content_base64": expected_b64
            }),
        )
        .await?;
        let r = invoke_registered(
            &toolkit,
            "chronovm_read_file",
            serde_json::json!({
                "sandbox_id": sbx_id,
                "path": "/workspace/mrs_test.txt"
            }),
        )
        .await?;
        assert_eq!(r["content_base64"].as_str(), Some(expected_b64.as_str()));

        // 3. Exec with cwd + timeout_secs
        let ex = invoke_registered(
            &toolkit,
            "chronovm_exec",
            serde_json::json!({
                "sandbox_id": sbx_id,
                "command": "cat mrs_test.txt && echo EXEC_OK",
                "cwd": "/workspace",
                "timeout_secs": 30
            }),
        )
        .await?;
        assert_eq!(ex["exit_code"].as_i64(), Some(0));
        assert!(ex["stdout"].as_str().unwrap_or("").contains("EXEC_OK"));

        // 4. Checkpoint + Fork
        let ck = invoke_registered(
            &toolkit,
            "chronovm_checkpoint",
            serde_json::json!({ "sandbox_id": sbx_id }),
        )
        .await?;
        let ckpt_id = ck["checkpoint_id"]
            .as_str()
            .ok_or_else(|| Error::Decode {
                operation: "checkpoint".to_string(),
                message: "missing checkpoint_id".to_string(),
            })?
            .to_string();

        let fk = invoke_registered(
            &toolkit,
            "chronovm_fork",
            serde_json::json!({ "checkpoint_id": ckpt_id }),
        )
        .await?;
        let fork_id = fk["sandbox_id"]
            .as_str()
            .ok_or_else(|| Error::Decode {
                operation: "fork".to_string(),
                message: "missing fork sandbox_id".to_string(),
            })?
            .to_string();
        created.push(fork_id.clone());

        let fk_read = invoke_registered(
            &toolkit,
            "chronovm_read_file",
            serde_json::json!({
                "sandbox_id": fork_id,
                "path": "/workspace/mrs_test.txt"
            }),
        )
        .await?;
        assert_eq!(fk_read["content_base64"].as_str(), Some(expected_b64.as_str()));

        // 5. Sleep + Wake
        let _ = invoke_registered(
            &toolkit,
            "chronovm_sleep",
            serde_json::json!({ "sandbox_id": sbx_id }),
        )
        .await?;
        let _ = invoke_registered(
            &toolkit,
            "chronovm_wake",
            serde_json::json!({ "sandbox_id": sbx_id }),
        )
        .await?;

        Ok::<(), Error>(())
    }
    .await;

    cleanup_sandboxes(&toolkit, &created).await;
    run.expect("full mistral.rs agent toolkit lifecycle must pass");
}

#[tokio::test]
#[ignore = "requires live CHRONOVM_API_KEY"]
async fn test_destroy_is_idempotent() {
    let toolkit = test_toolkit();
    let res = invoke_registered(
        &toolkit,
        "chronovm_destroy",
        serde_json::json!({ "sandbox_id": "sbx-nonexistent-mrs-idempotent" }),
    )
    .await;
    assert!(res.is_ok(), "destroy on missing sandbox must be idempotent: {res:?}");
}
