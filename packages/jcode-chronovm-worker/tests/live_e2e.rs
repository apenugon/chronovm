// Live end-to-end smoke test against the real ChronoVM Edge API.
// Gated on `CHRONOVM_API_KEY`; run with:
//   CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored
//
// Exercises the full NDJSON worker protocol: ProbeEnv -> write -> read ->
// edit -> agentgrep -> bash -> checkpoint -> fork -> sleep/wake -> ALWAYS
// destroy every VM created.

use jcode_chronovm_worker::{ChronoVmConfig, ChronoVmJcodeWorker};
use serde_json::json;

fn live_worker() -> Option<ChronoVmJcodeWorker> {
    let api_key = std::env::var("CHRONOVM_API_KEY")
        .ok()
        .filter(|s| !s.trim().is_empty())?;
    let cfg = ChronoVmConfig::new(
        std::env::var("CHRONOVM_BASE_URL")
            .unwrap_or_else(|_| "https://chronovm.com".to_string()),
        api_key,
    );
    let worker = ChronoVmJcodeWorker::new(cfg).expect("worker");
    Some(worker)
}

#[tokio::test]
#[ignore]
async fn live_worker_full_protocol_lifecycle() {
    let Some(worker) = live_worker() else {
        eprintln!("CHRONOVM_API_KEY not set; skipping live smoke test");
        return;
    };

    // 1. ProbeEnv — boot the sandbox and gather environment info.
    let resp = worker
        .handle_ndjson_line(r#"{"id":"probe","action":"probeEnv"}"#)
        .await;
    assert!(resp.ok, "probeEnv failed: {resp:?}");
    let env = resp.result.expect("env info");
    assert!(env["os"].as_str().is_some(), "missing os: {env}");
    assert!(env["arch"].as_str().is_some(), "missing arch: {env}");

    // 2. write — write a file into the sandbox.
    let content = "line one\nline two\nemoji \u{1f600}\n";
    let resp = worker
        .handle_ndjson_line(&json!({
            "id": "write",
            "action": "callTool",
            "tool": "write",
            "input": { "path": "/work/jcode-live.txt", "content": content }
        })
        .to_string())
        .await;
    assert!(resp.ok, "write failed: {resp:?}");

    // 3. read — read it back, verifying a lossless round-trip.
    let resp = worker
        .handle_ndjson_line(&json!({
            "id": "read",
            "action": "callTool",
            "tool": "read",
            "input": { "path": "/work/jcode-live.txt" }
        })
        .to_string())
        .await;
    assert!(resp.ok, "read failed: {resp:?}");
    let read_back = resp.result.expect("read result")["content"]
        .as_str()
        .expect("content string")
        .to_string();
    assert_eq!(read_back, content, "lossless round-trip");

    // 4. edit — replace "line two" with "line 2 (edited)".
    let resp = worker
        .handle_ndjson_line(&json!({
            "id": "edit",
            "action": "callTool",
            "tool": "edit",
            "input": {
                "path": "/work/jcode-live.txt",
                "old_text": "line two",
                "new_text": "line 2 (edited)"
            }
        })
        .to_string())
        .await;
    assert!(resp.ok, "edit failed: {resp:?}");

    // Verify the edit took effect.
    let resp = worker
        .handle_ndjson_line(&json!({
            "id": "read2",
            "action": "callTool",
            "tool": "read",
            "input": { "path": "/work/jcode-live.txt" }
        })
        .to_string())
        .await;
    assert!(resp.ok, "read after edit failed: {resp:?}");
    let edited_result = resp.result.expect("edited content");
    let edited = edited_result["content"].as_str().expect("content string");
    assert!(edited.contains("line 2 (edited)"), "edit not applied: {edited}");

    // 5. agentgrep — grep for a pattern.
    let resp = worker
        .handle_ndjson_line(&json!({
            "id": "grep",
            "action": "callTool",
            "tool": "agentgrep",
            "input": { "pattern": "edited", "path": "/work/jcode-live.txt" }
        })
        .to_string())
        .await;
    assert!(resp.ok, "agentgrep failed: {resp:?}");
    let grep_result = resp.result.expect("grep result");
    let grep_out = grep_result["output"].as_str().expect("output string");
    assert!(grep_out.contains("edited"), "grep missed match: {grep_out}");

    // 6. bash — run a shell command.
    let resp = worker
        .handle_ndjson_line(&json!({
            "id": "bash",
            "action": "callTool",
            "tool": "bash",
            "input": { "command": "echo chronovm-jcode-live-ok" }
        })
        .to_string())
        .await;
    assert!(resp.ok, "bash failed: {resp:?}");
    let bash_result = resp.result.expect("bash result");
    assert_eq!(bash_result["exit_code"], 0, "bash stderr: {}", bash_result["stderr"]);
    assert!(
        bash_result["stdout"].as_str().unwrap().contains("chronovm-jcode-live-ok"),
        "bash stdout: {}",
        bash_result["stdout"]
    );

    // 7. checkpoint — Merkle CoW checkpoint.
    let resp = worker
        .handle_ndjson_line(r#"{"id":"ckpt","action":"checkpoint"}"#)
        .await;
    assert!(resp.ok, "checkpoint failed: {resp:?}");
    let ckpt = resp.result.expect("ckpt result")["ckpt_id"]
        .as_str()
        .expect("ckpt_id string")
        .to_string();
    assert!(!ckpt.is_empty(), "empty checkpoint id");

    // 8. fork — fork a new VM from the checkpoint.
    let resp = worker
        .handle_ndjson_line(r#"{"id":"fork","action":"fork"}"#)
        .await;
    assert!(resp.ok, "fork failed: {resp:?}");
    let forked_id = resp.result.expect("fork result")["sandbox_id"]
        .as_str()
        .expect("sandbox_id string")
        .to_string();
    assert!(!forked_id.is_empty(), "empty forked sandbox id");

    // 9. sleep + wake — hibernate and resume.
    let resp = worker
        .handle_ndjson_line(r#"{"id":"sleep","action":"sleep"}"#)
        .await;
    assert!(resp.ok, "sleep failed: {resp:?}");
    let resp = worker
        .handle_ndjson_line(r#"{"id":"wake","action":"wake"}"#)
        .await;
    assert!(resp.ok, "wake failed: {resp:?}");

    // 10. ALWAYS destroy every VM created (original + forked).
    worker.destroy().await.expect("destroy original");
    worker.destroy_sandbox_by_id(&forked_id).await.expect("destroy forked");
}