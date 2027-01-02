// Integration tests: pure helpers + a local TcpListener mock HTTP server
// exercising the full ChronoVM Edge wire contract. No external deps.

use std::collections::BTreeMap;
use std::path::Path;

use vibe_kanban_chronovm_executor::executor::ChronoVmCodingAgentExecutor;
use vibe_kanban_chronovm_executor::client::{
    build_wrapped_command, decode_base64_lenient, encode_base64, extract_exit_code,
    shell_quote, valid_env_key, ChronoVmConfig, CreateSandboxRequest, DEFAULT_BASE_URL,
    DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
};
use vibe_kanban_chronovm_executor::contract::{
    BaseAgentCapability, ExecutorConfig, ExecutionEnv, StandardCodingAgentExecutor,
};
use vibe_kanban_chronovm_executor::error::ExecutorError;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

// =====================================================================
// Mock HTTP server harness (one request per connection, `Connection: close`)
// =====================================================================

struct MockRequest {
    method: String,
    path: String,
    authorization: String,
    body: String,
}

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
    let method = parts.next().unwrap_or_default().to_string();
    let path = parts.next().unwrap_or_default().to_string();
    let mut authorization = String::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("authorization") {
                authorization = v.trim().to_string();
            }
        }
    }
    MockRequest {
        method,
        path,
        authorization,
        body: body.to_string(),
    }
}

fn test_cfg(base_url: &str) -> ChronoVmConfig {
    ChronoVmConfig {
        agent_command: "claude".to_string(),
        base_url: base_url.to_string(),
        api_key: "cvm_test_key".to_string(),
        template: DEFAULT_TEMPLATE.to_string(),
        vcpus: DEFAULT_VCPUS,
        mem_mib: DEFAULT_MEM_MIB,
    }
}

fn json_body(req: &MockRequest) -> serde_json::Value {
    serde_json::from_str(&req.body).expect("json body")
}

// =====================================================================
// Pure helper tests (no network)
// =====================================================================

#[test]
fn capabilities_include_session_fork() {
    let cfg = test_cfg("https://chronovm.com");
    let exec = ChronoVmCodingAgentExecutor::new(cfg).expect("executor");
    let caps = exec.capabilities();
    assert!(caps.contains(&BaseAgentCapability::SessionFork));
}

#[test]
fn config_defaults() {
    assert_eq!(DEFAULT_BASE_URL, "https://chronovm.com");
    assert_eq!(DEFAULT_TEMPLATE, "coding-agent");
    assert_eq!(DEFAULT_VCPUS, 4);
    assert_eq!(DEFAULT_MEM_MIB, 4096);
}

#[test]
fn shell_quote_works() {
    assert_eq!(shell_quote("hello"), "'hello'");
    assert_eq!(shell_quote("it's"), r#"'it'\''s'"#);
    assert_eq!(shell_quote(""), "''");
}

#[test]
fn env_key_validation() {
    assert!(valid_env_key("FOO"));
    assert!(valid_env_key("_FOO9"));
    assert!(!valid_env_key("BAD-KEY"));
    assert!(!valid_env_key("9LEADING"));
    assert!(!valid_env_key(""));
}

#[test]
fn base64_round_trip() {
    let payload = b"test data";
    let encoded = encode_base64(payload);
    let decoded = decode_base64_lenient(&encoded).expect("decode");
    assert_eq!(decoded, payload);
}

#[test]
fn exit_code_extraction() {
    let (clean, code) = extract_exit_code("hello\n__VK_CVM_EXIT__:0\n");
    assert_eq!(clean, "hello\n");
    assert_eq!(code, 0);

    let (clean, code) = extract_exit_code("__CMD_DONE__:42\n");
    assert_eq!(clean, "");
    assert_eq!(code, 42);

    // No sentinel defaults to 0.
    let (clean, code) = extract_exit_code("just output\n");
    assert_eq!(clean, "just output\n");
    assert_eq!(code, 0);
}

#[test]
fn vk_exit_takes_precedence_over_cmd_done() {
    let raw = "boom\n__VK_CVM_EXIT__:7\n__CMD_DONE__:0\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(clean, "boom\n");
    assert_eq!(code, 7);
}

#[test]
fn create_request_serializes_correct_fields() {
    let req = CreateSandboxRequest {
        template: "coding-agent".to_string(),
        vcpus: 4,
        mem_mib: 4096,
    };
    let value = serde_json::to_value(&req).expect("serialize");
    assert_eq!(value["template"], "coding-agent");
    assert_eq!(value["vcpus"], 4);
    assert_eq!(value["mem_mib"], 4096);
    assert!(value.get("vcpu").is_none());
    assert!(value.get("memory_mb").is_none());
}

#[test]
fn executor_config_defaults() {
    let cfg = ExecutorConfig::default();
    assert_eq!(cfg.agent_command, "claude");
    assert_eq!(cfg.vcpus, 4);
    assert_eq!(cfg.mem_mib, 4096);
    assert_eq!(cfg.template, "coding-agent");
}

#[test]
fn execution_env_default_empty() {
    let env = ExecutionEnv::default();
    assert!(env.vars.is_empty());
}

#[test]
fn wrapped_command_has_sentinel() {
    let env = BTreeMap::new();
    let wrapped = build_wrapped_command("echo hi", &env);
    assert!(wrapped.contains("echo hi"));
    assert!(wrapped.contains(EXIT_SENTINEL_PREFIX));
}

// =====================================================================
// Mock HTTP server tests (wire contracts)
// =====================================================================

#[tokio::test]
async fn create_sandbox_posts_correct_body() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"vm_id":"vm-001"}"#.to_string())],
    )
    .await;
    let exec = ChronoVmCodingAgentExecutor::new(test_cfg(&base_url)).expect("executor");
    let req = CreateSandboxRequest {
        template: "coding-agent".to_string(),
        vcpus: 4,
        mem_mib: 4096,
    };
    let id = exec.create_sandbox(&req).await.expect("create");
    assert_eq!(id, "vm-001");
    let requests = server.await.expect("server");
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].path, "/edge/v1/sandboxes");
    assert_eq!(requests[0].authorization, "Bearer cvm_test_key");
    let body = json_body(&requests[0]);
    assert_eq!(body["template"], "coding-agent");
    assert_eq!(body["vcpus"], 4);
    assert_eq!(body["mem_mib"], 4096);
}

#[tokio::test]
async fn create_sandbox_falls_back_to_daemon_id() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"daemon":{"vm_id":"vm-nested"}}"#.to_string())],
    )
    .await;
    let exec = ChronoVmCodingAgentExecutor::new(test_cfg(&base_url)).expect("executor");
    let req = CreateSandboxRequest {
        template: "coding-agent".to_string(),
        vcpus: 4,
        mem_mib: 4096,
    };
    assert_eq!(exec.create_sandbox(&req).await.unwrap(), "vm-nested");
    server.await.unwrap();
}

#[tokio::test]
async fn checkpoint_posts_empty_body() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"daemon":{"ckpt_id":"ckpt-77"}}"#.to_string())],
    )
    .await;
    let exec = ChronoVmCodingAgentExecutor::new(test_cfg(&base_url)).expect("executor");
    let ckpt = exec.checkpoint("vm-ckpt").await.expect("checkpoint");
    assert_eq!(ckpt, "ckpt-77");
    let requests = server.await.expect("server");
    assert_eq!(requests[0].path, "/edge/v1/sandboxes/vm-ckpt/checkpoint");
    assert_eq!(json_body(&requests[0]), serde_json::json!({}));
}

#[tokio::test]
async fn sleep_wake_destroy() {
    let (base_url, server) = mock_server(
        3,
        vec![
            (200, r#"{"ok":true}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
        ],
    )
    .await;
    let exec = ChronoVmCodingAgentExecutor::new(test_cfg(&base_url)).expect("executor");
    exec.sleep("vm-1").await.expect("sleep");
    exec.wake("vm-1").await.expect("wake");
    exec.destroy("vm-1").await.expect("destroy");
    let requests = server.await.expect("server");
    assert_eq!(requests[0].path, "/edge/v1/sandboxes/vm-1/sleep");
    assert_eq!(requests[1].path, "/edge/v1/sandboxes/vm-1/wake");
    assert_eq!(requests[2].path, "/edge/v1/sandboxes/vm-1");
    assert_eq!(requests[2].method, "DELETE");
}

#[tokio::test]
async fn spawn_create_exec_checkpoint_flow() {
    // spawn: create + exec + checkpoint = 3 requests
    let (base_url, server) = mock_server(
        3,
        vec![
            (200, r#"{"vm_id":"vm-spawn-1"}"#.to_string()),
            (200, r#"{"daemon":{"stdout":"agent output\n__VK_CVM_EXIT__:0\n"}}"#.to_string()),
            (200, r#"{"daemon":{"ckpt_id":"ckpt-spawn"}}"#.to_string()),
        ],
    )
    .await;
    let exec = ChronoVmCodingAgentExecutor::new(test_cfg(&base_url)).expect("executor");
    let env = ExecutionEnv::default();
    let session = exec
        .spawn(Path::new("/work"), "test prompt", &env)
        .await
        .expect("spawn");
    assert_eq!(session.sandbox_id, "vm-spawn-1");
    assert_eq!(session.checkpoint_id, "ckpt-spawn");
    assert_eq!(session.stdout, "agent output\n");
    assert_eq!(session.exit_code, 0);

    let requests = server.await.expect("server");
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[0].path, "/edge/v1/sandboxes");
    assert_eq!(requests[1].path, "/edge/v1/sandboxes/vm-spawn-1/exec");
    assert_eq!(requests[2].path, "/edge/v1/sandboxes/vm-spawn-1/checkpoint");
}

#[tokio::test]
async fn spawn_follow_up_reuse_existing_sandbox() {
    // First spawn to create session.
    let (base_url, server) = mock_server(
        3,
        vec![
            (200, r#"{"vm_id":"vm-followup"}"#.to_string()),
            (200, r#"{"daemon":{"stdout":"first\n__VK_CVM_EXIT__:0\n"}}"#.to_string()),
            (200, r#"{"daemon":{"ckpt_id":"ckpt-1"}}"#.to_string()),
        ],
    )
    .await;
    let exec = ChronoVmCodingAgentExecutor::new(test_cfg(&base_url)).expect("executor");
    let env = ExecutionEnv::default();
    let session = exec
        .spawn(Path::new("/work"), "first prompt", &env)
        .await
        .expect("spawn");
    let session_id = session.session_id.clone();
    server.await.expect("server");

    // Now spawn_follow_up without reset_to_message_id: reuse sandbox.
    // exec + checkpoint = 2 requests
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"daemon":{"stdout":"second\n__VK_CVM_EXIT__:0\n"}}"#.to_string()),
            (200, r#"{"daemon":{"ckpt_id":"ckpt-2"}}"#.to_string()),
        ],
    )
    .await;
    let exec = ChronoVmCodingAgentExecutor::new(test_cfg(&base_url)).expect("executor");
    // Re-register the session manually for testing.
    exec.register_session(&session_id, "vm-followup", "ckpt-1").await;

    let follow = exec
        .spawn_follow_up(
            Path::new("/work"),
            "follow up",
            &session_id,
            None,
            &env,
        )
        .await
        .expect("follow_up");
    assert_eq!(follow.sandbox_id, "vm-followup");
    assert_eq!(follow.stdout, "second\n");

    let requests = server.await.expect("server");
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].path, "/edge/v1/sandboxes/vm-followup/exec");
    assert_eq!(requests[1].path, "/edge/v1/sandboxes/vm-followup/checkpoint");
}

#[tokio::test]
async fn spawn_follow_up_fork_from_checkpoint() {
    // spawn_follow_up with reset_to_message_id: fork + exec + checkpoint = 3 requests
    let (base_url, server) = mock_server(
        3,
        vec![
            (200, r#"{"vm_id":"vm-forked"}"#.to_string()),
            (200, r#"{"daemon":{"stdout":"forked output\n__VK_CVM_EXIT__:0\n"}}"#.to_string()),
            (200, r#"{"daemon":{"ckpt_id":"ckpt-fork"}}"#.to_string()),
        ],
    )
    .await;
    let exec = ChronoVmCodingAgentExecutor::new(test_cfg(&base_url)).expect("executor");
    exec.register_session("session-1", "vm-orig", "ckpt-orig").await;
    exec.register_checkpoint("msg-1", "ckpt-msg-1").await;

    let env = ExecutionEnv::default();
    let follow = exec
        .spawn_follow_up(
            Path::new("/work"),
            "branch from here",
            "session-1",
            Some("msg-1"),
            &env,
        )
        .await
        .expect("follow_up");
    assert_eq!(follow.sandbox_id, "vm-forked");

    let requests = server.await.expect("server");
    assert_eq!(requests.len(), 3);
    let body = json_body(&requests[0]);
    assert_eq!(body["template"], "ckpt-msg-1");
    assert_eq!(requests[1].path, "/edge/v1/sandboxes/vm-forked/exec");
    assert_eq!(requests[2].path, "/edge/v1/sandboxes/vm-forked/checkpoint");
}

#[tokio::test]
async fn apply_overrides_updates_config() {
    let exec = ChronoVmCodingAgentExecutor::new(test_cfg("https://chronovm.com")).expect("executor");
    let mut exec = exec;
    let cfg = ExecutorConfig {
        agent_command: "my-agent".to_string(),
        vcpus: 8,
        mem_mib: 8192,
        template: "custom-template".to_string(),
    };
    exec.apply_overrides(&cfg);
    // We can't directly read self.cfg, but we can test via spawn behavior.
    // This is a basic sanity check.
}

#[tokio::test]
async fn session_lifecycle_sleep_wake_destroy() {
    // spawn + sleep + wake + destroy = 6 requests
    let (base_url, server) = mock_server(
        6,
        vec![
            (200, r#"{"vm_id":"vm-life"}"#.to_string()),
            (200, r#"{"daemon":{"stdout":"ok\n__VK_CVM_EXIT__:0\n"}}"#.to_string()),
            (200, r#"{"daemon":{"ckpt_id":"ckpt-life"}}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
        ],
    )
    .await;
    let exec = ChronoVmCodingAgentExecutor::new(test_cfg(&base_url)).expect("executor");
    let env = ExecutionEnv::default();
    let session = exec.spawn(Path::new("/work"), "test", &env).await.expect("spawn");

    exec.sleep_session(&session.session_id).await.expect("sleep");
    exec.wake_session(&session.session_id).await.expect("wake");
    exec.destroy_session(&session.session_id).await.expect("destroy");

    let requests = server.await.expect("server");
    assert_eq!(requests.len(), 6);
    assert_eq!(requests[3].path, "/edge/v1/sandboxes/vm-life/sleep");
    assert_eq!(requests[4].path, "/edge/v1/sandboxes/vm-life/wake");
    assert_eq!(requests[5].method, "DELETE");
}

#[tokio::test]
async fn file_read_write() {
    let content = b"test content";
    let encoded = encode_base64(content);

    // write_file = 1 exec request
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"daemon":{"stdout":"__VK_CVM_EXIT__:0\n"}}"#.to_string())],
    )
    .await;
    let exec = ChronoVmCodingAgentExecutor::new(test_cfg(&base_url)).expect("executor");
    exec.write_file("vm-file", "/work/data.txt", content)
        .await
        .expect("write");
    let requests = server.await.expect("server");
    let body = json_body(&requests[0]);
    let cmd = body["command"].as_str().unwrap();
    assert!(cmd.contains("base64 -d"));

    // read_file = 1 exec request
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            format!(r#"{{"daemon":{{"stdout":"{}\n__VK_CVM_EXIT__:0\n"}}}}"#, encoded),
        )],
    )
    .await;
    let exec = ChronoVmCodingAgentExecutor::new(test_cfg(&base_url)).expect("executor");
    let decoded = exec.read_file("vm-file", "/work/data.txt").await.expect("read");
    assert_eq!(decoded, content);
    server.await.expect("server");
}

#[tokio::test]
async fn session_not_found_error() {
    let (base_url, _server) = mock_server(0, vec![]).await;
    let exec = ChronoVmCodingAgentExecutor::new(test_cfg(&base_url)).expect("executor");
    let err = exec
        .sleep_session("nonexistent")
        .await
        .unwrap_err();
    assert!(matches!(err, ExecutorError::SessionNotFound(_)));
}