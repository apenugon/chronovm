//! Integration tests: 25+ unit + local mock HTTP server tests covering all 9
//! operations, schema validation, error handling, nested-`daemon` parsing,
//! sentinel stripping, and lossless UTF-8/tab/emoji file round-trips.

use mesh_llm_chronovm_plugin::{
    ChronoVmClient, ChronoVmClientConfig, MeshLlmChronoVmPlugin, PluginMetadata,
    ToolCallRequest, ToolCallResult, ToolContent,
};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

// =====================================================================
// Mock HTTP server infrastructure (proven pattern from sibling crates)
// =====================================================================

#[derive(Debug, Clone)]
struct MockRequest {
    method: String,
    path: String,
    body: String,
}

/// Spin up a mock HTTP server answering `n` sequential requests. Each
/// response is `(status, body)`. Returns the base URL and a join handle
/// collecting every parsed request in arrival order.
async fn mock_server(
    n: usize,
    responses: Vec<(u16, String)>,
) -> (String, tokio::task::JoinHandle<Vec<MockRequest>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let handle = tokio::spawn(async move {
        let mut all = Vec::with_capacity(n);
        for i in 0..n {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let raw = read_request(&mut sock).await.expect("full request");
            all.push(parse_request(&raw));
            let (status, body) = responses
                .get(i)
                .cloned()
                .unwrap_or((200, r#"{"ok":true}"#.to_string()));
            let resp = format!(
                "HTTP/1.1 {status} STATUS\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            sock.write_all(resp.as_bytes()).await.expect("write");
            sock.flush().await.ok();
            sock.shutdown().await.ok();
        }
        all
    });
    (format!("http://{addr}"), handle)
}

async fn read_request(sock: &mut tokio::net::TcpStream) -> Result<String, ()> {
    let mut buf: Vec<u8> = Vec::with_capacity(8192);
    loop {
        if let Some(header_end) = find_header_end(&buf) {
            let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
            let content_length = head
                .lines()
                .skip(1)
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    if k.eq_ignore_ascii_case("content-length") {
                        v.trim().parse::<usize>().ok()
                    } else {
                        None
                    }
                })
                .unwrap_or(0);
            if buf.len() >= header_end + content_length {
                return Ok(String::from_utf8_lossy(&buf).to_string());
            }
        }
        let mut chunk = [0u8; 8192];
        let n = tokio::time::timeout(std::time::Duration::from_secs(5), sock.read(&mut chunk))
            .await
            .map_err(|_| ())?;
        match n {
            Ok(0) | Err(_) => return Err(()),
            Ok(k) => buf.extend_from_slice(&chunk[..k]),
        }
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4)
}

fn parse_request(raw: &str) -> MockRequest {
    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((raw, ""));
    let mut lines = head.lines();
    let request_line = lines.next().unwrap_or_default().to_string();
    let mut parts = request_line.split_whitespace();
    MockRequest {
        method: parts.next().unwrap_or_default().to_string(),
        path: parts.next().unwrap_or_default().to_string(),
        body: body.to_string(),
    }
}

/// Build a plugin pointed at a mock server base URL.
fn plugin_at(base_url: &str) -> MeshLlmChronoVmPlugin {
    MeshLlmChronoVmPlugin::with_client(
        ChronoVmClient::new(ChronoVmClientConfig::new(base_url)).expect("client"),
    )
}

fn req(name: &str, arguments: Value) -> ToolCallRequest {
    ToolCallRequest {
        name: name.to_string(),
        arguments,
    }
}

// =====================================================================
// 1. metadata
// =====================================================================

#[test]
fn metadata_name_and_capabilities() {
    let m = PluginMetadata::chronovm_sandbox();
    assert_eq!(m.name, "chronovm-sandbox");
    assert!(!m.version.is_empty());
    assert!(!m.description.is_empty());
    assert!(m.capabilities.contains(&"sandbox.create".to_string()));
    assert_eq!(m.capabilities.len(), 9);
}

#[test]
fn metadata_serializes_for_host_projection() {
    let m = PluginMetadata::chronovm_sandbox();
    let v = serde_json::to_value(&m).expect("serialize");
    assert_eq!(v["name"], json!("chronovm-sandbox"));
    assert!(v["capabilities"].is_array());
}

// =====================================================================
// 2. list_operations / schema validation
// =====================================================================

#[test]
fn list_operations_exposes_all_nine_typed_operations() {
    let p = plugin_at("http://127.0.0.1:1");
    let ops = p.list_operations();
    assert_eq!(ops.len(), 9);
    let names: Vec<&str> = ops.iter().map(|o| o.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "chronovm_create_sandbox",
            "chronovm_exec",
            "chronovm_write_file",
            "chronovm_read_file",
            "chronovm_checkpoint",
            "chronovm_fork",
            "chronovm_sleep",
            "chronovm_wake",
            "chronovm_destroy",
        ]
    );
}

#[test]
fn operation_schemas_are_draft07_objects() {
    let p = plugin_at("http://127.0.0.1:1");
    for op in p.list_operations() {
        assert_eq!(
            op.input_schema["$schema"],
            json!("http://json-schema.org/draft-07/schema#"),
            "{} schema",
            op.name
        );
        assert_eq!(op.input_schema["type"], json!("object"));
        assert!(op.input_schema["properties"].is_object());
        assert!(op.input_schema["required"].is_array());
        assert!(!op.description.is_empty());
    }
}

#[test]
fn create_sandbox_schema_requires_template_with_vcpus_mem() {
    let p = plugin_at("http://127.0.0.1:1");
    let op = p
        .list_operations()
        .into_iter()
        .find(|o| o.name == "chronovm_create_sandbox")
        .expect("op");
    assert_eq!(op.input_schema["required"], json!(["template"]));
    let props = &op.input_schema["properties"];
    assert_eq!(props["template"]["type"], json!("string"));
    assert_eq!(props["vcpus"]["type"], json!("integer"));
    assert_eq!(props["mem_mib"]["type"], json!("integer"));
}

#[test]
fn exec_schema_has_optional_cwd_env() {
    let p = plugin_at("http://127.0.0.1:1");
    let op = p
        .list_operations()
        .into_iter()
        .find(|o| o.name == "chronovm_exec")
        .expect("op");
    assert_eq!(op.input_schema["required"], json!(["sandbox_id", "command"]));
    assert!(op.input_schema["properties"]["cwd"].is_object());
    assert!(op.input_schema["properties"]["env"].is_object());
}

#[test]
fn operations_serialize_for_mcp_list_tools() {
    let p = plugin_at("http://127.0.0.1:1");
    let ops = p.list_operations();
    let v = serde_json::to_value(&ops).expect("serialize");
    let arr = v.as_array().expect("array");
    assert_eq!(arr.len(), 9);
    assert!(arr[0]["name"].is_string());
    assert!(arr[0]["input_schema"]["properties"].is_object());
}

// =====================================================================
// 3. ToolCallResult serde (isError alias)
// =====================================================================

#[test]
fn tool_call_result_serializes_as_iserror() {
    let r = ToolCallResult {
        content: vec![ToolContent::Text {
            text: "boom".to_string(),
        }],
        structured_content: Some(json!({"error": "boom"})),
        is_error: true,
    };
    let v = serde_json::to_value(&r).expect("serialize");
    assert_eq!(v["isError"], json!(true));
    assert_eq!(v["content"][0]["type"], json!("text"));
    assert_eq!(v["content"][0]["text"], json!("boom"));
}

#[test]
fn tool_call_result_deserializes_is_error_alias() {
    let raw = json!({
        "content": [{"type": "text", "text": "x"}],
        "structured_content": null,
        "is_error": true
    });
    let r: ToolCallResult = serde_json::from_value(raw).expect("deserialize");
    assert!(r.is_error);
    assert_eq!(r.text(), "x");
}

#[test]
fn tool_call_result_deserializes_iserror_canonical() {
    let raw = json!({
        "content": [],
        "structured_content": null,
        "isError": false
    });
    let r: ToolCallResult = serde_json::from_value(raw).expect("deserialize");
    assert!(!r.is_error);
}

// =====================================================================
// 4. create_sandbox via mock (wire field names)
// =====================================================================

#[tokio::test]
async fn create_sandbox_posts_template_vcpus_mem_mib() {
    let (base, handle) = mock_server(
        1,
        vec![(200, r#"{"sandbox_id":"sb-1"}"#.to_string())],
    )
    .await;
    let p = plugin_at(&base);
    let res = p
        .call_operation(req(
            "chronovm_create_sandbox",
            json!({"template": "coding-agent", "vcpus": 4, "mem_mib": 4096}),
        ))
        .await;
    assert!(!res.is_error);
    assert_eq!(res.structured_content.unwrap()["sandbox_id"], json!("sb-1"));

    let reqs = handle.await.expect("join");
    assert_eq!(reqs[0].method, "POST");
    assert_eq!(reqs[0].path, "/sandboxes");
    let body: Value = serde_json::from_str(&reqs[0].body).expect("json");
    assert_eq!(body["template"], json!("coding-agent"));
    assert_eq!(body["vcpus"], json!(4));
    assert_eq!(body["mem_mib"], json!(4096));
    // Wire uses vcpus/mem_mib, NOT vcpu/memory_mb:
    assert!(body.get("vcpu").is_none());
    assert!(body.get("memory_mb").is_none());
}

#[tokio::test]
async fn create_sandbox_applies_defaults() {
    let (base, handle) =
        mock_server(1, vec![(200, r#"{"sandbox_id":"sb-d"}"#.to_string())]).await;
    let p = plugin_at(&base);
    let res = p
        .call_operation(req("chronovm_create_sandbox", json!({"template": "t"})))
        .await;
    assert!(!res.is_error);
    let reqs = handle.await.expect("join");
    let body: Value = serde_json::from_str(&reqs[0].body).expect("json");
    assert_eq!(body["vcpus"], json!(4));
    assert_eq!(body["mem_mib"], json!(4096));
}

// =====================================================================
// 5. exec: nested daemon, sentinel precedence, command field
// =====================================================================

#[tokio::test]
async fn exec_uses_command_field_and_strips_nested_daemon_sentinels() {
    let body = json!({
        "daemon": {
            "clean_stdout": "hi there\n__MESH_CVM_EXIT__:0\n",
            "stderr": "",
            "exit_code": 0
        }
    });
    let (base, handle) = mock_server(1, vec![(200, body.to_string())]).await;
    let p = plugin_at(&base);
    let res = p
        .call_operation(req(
            "chronovm_exec",
            json!({"sandbox_id": "sb-1", "command": "echo hi"}),
        ))
        .await;
    assert!(!res.is_error);
    let sc = res.structured_content.unwrap();
    assert_eq!(sc["stdout"], json!("hi there"));
    assert_eq!(sc["exit_code"], json!(0));

    let reqs = handle.await.expect("join");
    assert_eq!(reqs[0].path, "/sandboxes/sb-1/exec");
    let b: Value = serde_json::from_str(&reqs[0].body).expect("json");
    // Wire field is `command`, NOT `cmd`:
    assert!(b["command"].is_string());
    assert!(b.get("cmd").is_none());
    // Command is wrapped with the exit sentinel:
    let cmd = b["command"].as_str().unwrap();
    assert!(cmd.contains("echo hi"));
    assert!(cmd.contains("__MESH_CVM_EXIT__"));
}

#[tokio::test]
async fn exec_prefers_clean_stdout_over_stdout() {
    let body = json!({
        "daemon": {
            "stdout": "dirty __CMD_DONE__:1",
            "clean_stdout": "clean __MESH_CVM_EXIT__:7",
            "exit_code": 1
        }
    });
    let (base, _h) = mock_server(1, vec![(200, body.to_string())]).await;
    let p = plugin_at(&base);
    let res = p
        .call_operation(req(
            "chronovm_exec",
            json!({"sandbox_id": "sb", "command": "x"}),
        ))
        .await;
    let sc = res.structured_content.unwrap();
    assert_eq!(sc["stdout"], json!("clean"));
    // __MESH_CVM_EXIT__ (7) takes precedence over daemon exit_code (1):
    assert_eq!(sc["exit_code"], json!(7));
}

#[tokio::test]
async fn exec_strips_cmd_done_when_no_mesh_sentinel() {
    let body = json!({"stdout": "out\n__CMD_DONE__:3\n", "exit_code": 3});
    let (base, _h) = mock_server(1, vec![(200, body.to_string())]).await;
    let p = plugin_at(&base);
    let res = p
        .call_operation(req(
            "chronovm_exec",
            json!({"sandbox_id": "sb", "command": "x"}),
        ))
        .await;
    let sc = res.structured_content.unwrap();
    assert_eq!(sc["stdout"], json!("out"));
    assert_eq!(sc["exit_code"], json!(3));
}

#[tokio::test]
async fn exec_passes_cwd_and_env() {
    let body = json!({"stdout": "ok\n__MESH_CVM_EXIT__:0\n", "exit_code": 0});
    let (base, handle) = mock_server(1, vec![(200, body.to_string())]).await;
    let p = plugin_at(&base);
    let res = p
        .call_operation(req(
            "chronovm_exec",
            json!({
                "sandbox_id": "sb",
                "command": "printenv FOO",
                "cwd": "/tmp",
                "env": {"FOO": "bar"}
            }),
        ))
        .await;
    assert!(!res.is_error);
    let reqs = handle.await.expect("join");
    let b: Value = serde_json::from_str(&reqs[0].body).expect("json");
    let cmd = b["command"].as_str().unwrap();
    assert!(cmd.contains("cd '/tmp'"));
    assert!(cmd.contains("export FOO='bar'"));
}

// =====================================================================
// 6. file I/O: lossless UTF-8 + tab + emoji, base64 on the wire
// =====================================================================

#[tokio::test]
async fn write_file_base64_round_trips_on_the_wire() {
    // Write path: exec's base64-decode command must contain the b64 payload.
    let body = json!({"stdout": "wrote\n__MESH_CVM_EXIT__:0\n", "exit_code": 0});
    let (base, handle) = mock_server(1, vec![(200, body.to_string())]).await;
    let p = plugin_at(&base);
    let content = "line1\n\tline2 with tab 🚀 ünïcode\n";
    let res = p
        .call_operation(req(
            "chronovm_write_file",
            json!({"sandbox_id": "sb", "path": "/tmp/f.txt", "content": content}),
        ))
        .await;
    assert!(!res.is_error);

    let reqs = handle.await.expect("join");
    let b: Value = serde_json::from_str(&reqs[0].body).expect("json");
    let cmd = b["command"].as_str().unwrap();
    // The plain content (with raw tab + emoji) must NOT appear raw on the
    // wire — only its base64 form:
    assert!(!cmd.contains('\t'));
    assert!(!cmd.contains('🚀'));
    use base64::Engine;
    let expected_b64 =
        base64::engine::general_purpose::STANDARD.encode(content.as_bytes());
    assert!(cmd.contains(&expected_b64), "wire cmd lacks b64 payload: {cmd}");
}

#[tokio::test]
async fn read_file_decodes_base64_to_lossless_utf8() {
    // Guest returns base64 of the file content (tabs/emoji safe).
    let content = "a\tb\nemoji 🚀🌟 ünïcode\n";
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD.encode(content.as_bytes());
    let body = json!({"stdout": format!("{b64}\n__MESH_CVM_EXIT__:0\n"), "exit_code": 0});
    let (base, handle) = mock_server(1, vec![(200, body.to_string())]).await;
    let p = plugin_at(&base);
    let res = p
        .call_operation(req(
            "chronovm_read_file",
            json!({"sandbox_id": "sb", "path": "/tmp/f.txt"}),
        ))
        .await;
    assert!(!res.is_error);
    assert_eq!(res.text(), content);
    assert_eq!(res.structured_content.unwrap()["content"], json!(content));

    let reqs = handle.await.expect("join");
    let b: Value = serde_json::from_str(&reqs[0].body).expect("json");
    assert!(b["command"].as_str().unwrap().contains("base64"));
}

// =====================================================================
// 7. checkpoint (singular) / fork (via template) / sleep / wake / destroy
// =====================================================================

#[tokio::test]
async fn checkpoint_uses_singular_path_and_parses_daemon_ckpt_id() {
    let body = json!({"daemon": {"ckpt_id": "ckpt-42"}});
    let (base, handle) = mock_server(1, vec![(200, body.to_string())]).await;
    let p = plugin_at(&base);
    let res = p
        .call_operation(req("chronovm_checkpoint", json!({"sandbox_id": "sb"})))
        .await;
    assert!(!res.is_error);
    assert_eq!(
        res.structured_content.unwrap()["checkpoint_id"],
        json!("ckpt-42")
    );
    let reqs = handle.await.expect("join");
    assert_eq!(reqs[0].method, "POST");
    // SINGULAR "/checkpoint" (not "/checkpoints"):
    assert_eq!(reqs[0].path, "/sandboxes/sb/checkpoint");
    let b: Value = serde_json::from_str(&reqs[0].body).expect("json");
    assert_eq!(b, json!({}));
}

#[tokio::test]
async fn checkpoint_accepts_top_level_ckpt_id() {
    let body = json!({"ckpt_id": "ckpt-top"});
    let (base, _h) = mock_server(1, vec![(200, body.to_string())]).await;
    let p = plugin_at(&base);
    let res = p
        .call_operation(req("chronovm_checkpoint", json!({"sandbox_id": "sb"})))
        .await;
    assert!(!res.is_error);
    assert_eq!(
        res.structured_content.unwrap()["checkpoint_id"],
        json!("ckpt-top")
    );
}

#[tokio::test]
async fn fork_passes_checkpoint_id_as_template() {
    let (base, handle) =
        mock_server(1, vec![(200, r#"{"sandbox_id":"sb-fork"}"#.to_string())]).await;
    let p = plugin_at(&base);
    let res = p
        .call_operation(req(
            "chronovm_fork",
            json!({"checkpoint_id": "ckpt-42", "vcpus": 2, "mem_mib": 2048}),
        ))
        .await;
    assert!(!res.is_error);
    assert_eq!(res.structured_content.unwrap()["sandbox_id"], json!("sb-fork"));

    let reqs = handle.await.expect("join");
    assert_eq!(reqs[0].method, "POST");
    assert_eq!(reqs[0].path, "/sandboxes");
    let b: Value = serde_json::from_str(&reqs[0].body).expect("json");
    assert_eq!(b["template"], json!("ckpt-42"));
    assert_eq!(b["vcpus"], json!(2));
    assert_eq!(b["mem_mib"], json!(2048));
}

#[tokio::test]
async fn sleep_posts_empty_body() {
    let (base, handle) = mock_server(1, vec![(200, r#"{"state":"sleeping"}"#.to_string())]).await;
    let p = plugin_at(&base);
    let res = p
        .call_operation(req("chronovm_sleep", json!({"sandbox_id": "sb"})))
        .await;
    assert!(!res.is_error);
    let reqs = handle.await.expect("join");
    assert_eq!(reqs[0].method, "POST");
    assert_eq!(reqs[0].path, "/sandboxes/sb/sleep");
    assert_eq!(serde_json::from_str::<Value>(&reqs[0].body).unwrap(), json!({}));
}

#[tokio::test]
async fn wake_posts_empty_body() {
    let (base, handle) = mock_server(1, vec![(200, r#"{"state":"running"}"#.to_string())]).await;
    let p = plugin_at(&base);
    let res = p
        .call_operation(req("chronovm_wake", json!({"sandbox_id": "sb"})))
        .await;
    assert!(!res.is_error);
    let reqs = handle.await.expect("join");
    assert_eq!(reqs[0].path, "/sandboxes/sb/wake");
    assert_eq!(serde_json::from_str::<Value>(&reqs[0].body).unwrap(), json!({}));
}

#[tokio::test]
async fn destroy_uses_delete_method() {
    let (base, handle) = mock_server(1, vec![(200, r#"{"ok":true}"#.to_string())]).await;
    let p = plugin_at(&base);
    let res = p
        .call_operation(req("chronovm_destroy", json!({"sandbox_id": "sb"})))
        .await;
    assert!(!res.is_error);
    assert_eq!(res.structured_content.unwrap()["destroyed"], json!(true));
    let reqs = handle.await.expect("join");
    assert_eq!(reqs[0].method, "DELETE");
    assert_eq!(reqs[0].path, "/sandboxes/sb");
}

#[tokio::test]
async fn destroy_404_is_idempotent_ok() {
    let (base, _h) = mock_server(1, vec![(404, "{}".to_string())]).await;
    let p = plugin_at(&base);
    let res = p
        .call_operation(req("chronovm_destroy", json!({"sandbox_id": "sb"})))
        .await;
    assert!(!res.is_error);
    assert_eq!(res.structured_content.unwrap()["destroyed"], json!(false));
}

// =====================================================================
// 8. health
// =====================================================================

#[tokio::test]
async fn health_hits_edge_health_endpoint() {
    let (base, handle) =
        mock_server(1, vec![(200, r#"{"status":"ok"}"#.to_string())]).await;
    let p = plugin_at(&base);
    let h = p.health().await.expect("health");
    assert_eq!(h["status"], json!("ok"));
    let reqs = handle.await.expect("join");
    assert_eq!(reqs[0].method, "GET");
    assert_eq!(reqs[0].path, "/health");
}

// =====================================================================
// 9. error handling: is_error == true, no panics
// =====================================================================

#[tokio::test]
async fn unknown_operation_sets_is_error() {
    let p = plugin_at("http://127.0.0.1:1");
    let res = p.call_operation(req("chronovm_nope", json!({}))).await;
    assert!(res.is_error);
    assert!(res.text().contains("unknown operation"));
}

#[tokio::test]
async fn missing_required_argument_sets_is_error() {
    let p = plugin_at("http://127.0.0.1:1");
    let res = p
        .call_operation(req("chronovm_create_sandbox", json!({"vcpus": 4})))
        .await;
    assert!(res.is_error);
    assert!(res.text().contains("template"));
}

#[tokio::test]
async fn wrong_typed_argument_sets_is_error() {
    let p = plugin_at("http://127.0.0.1:1");
    let res = p
        .call_operation(req(
            "chronovm_create_sandbox",
            json!({"template": 42}),
        ))
        .await;
    assert!(res.is_error);
    assert!(res.text().contains("expected string"));
}

#[tokio::test]
async fn api_error_status_sets_is_error_without_panic() {
    let (base, _h) =
        mock_server(1, vec![(500, r#"{"detail":"boom"}"#.to_string())]).await;
    let p = plugin_at(&base);
    let res = p
        .call_operation(req(
            "chronovm_create_sandbox",
            json!({"template": "t"}),
        ))
        .await;
    assert!(res.is_error);
    assert!(res.text().contains("500"));
}

#[tokio::test]
async fn malformed_checkpoint_response_sets_is_error() {
    let (base, _h) = mock_server(1, vec![(200, r#"{"nope":1}"#.to_string())]).await;
    let p = plugin_at(&base);
    let res = p
        .call_operation(req("chronovm_checkpoint", json!({"sandbox_id": "sb"})))
        .await;
    assert!(res.is_error);
    assert!(res.text().contains("ckpt_id"));
}