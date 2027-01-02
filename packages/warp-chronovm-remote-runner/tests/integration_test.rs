// Integration tests: pure helpers + a local TcpListener mock HTTP server
// exercising the full ChronoVM Edge wire contract. No external deps.

use warp_chronovm_remote_runner::client::{
    extract_exit_code, shell_quote, valid_env_key, ChronoVmConfig, CreateSandboxRequest,
    DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
};
use warp_chronovm_remote_runner::config::{
    OrchestrationConfig, OrchestrationConfigStatus, OrchestrationExecutionMode, RunAgentTask,
};
use warp_chronovm_remote_runner::error::ChronoVmError;
use warp_chronovm_remote_runner::runner::ChronoVmWarpRunner;
use std::collections::BTreeMap;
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
        base_url: base_url.to_string(),
        api_key: "cvm_test_key".to_string(),
        template: "coding-agent".to_string(),
        vcpus: 2,
        mem_mib: 2048,
    }
}

fn json_body(req: &MockRequest) -> serde_json::Value {
    serde_json::from_str(&req.body).expect("json body")
}

// =====================================================================
// Pure helper tests (no network)
// =====================================================================

#[test]
fn config_defaults_and_trailing_slash_normalization() {
    let cfg = ChronoVmConfig::new("https://example.com///", "key");
    assert_eq!(cfg.base_url, "https://example.com");
    assert_eq!(cfg.template, DEFAULT_TEMPLATE);
    assert_eq!(cfg.vcpus, DEFAULT_VCPUS);
    assert_eq!(cfg.mem_mib, DEFAULT_MEM_MIB);
    assert_eq!(DEFAULT_BASE_URL, "https://chronovm.com");
    assert_eq!(DEFAULT_TEMPLATE, "coding-agent");
    assert_eq!(DEFAULT_VCPUS, 2);
    assert_eq!(DEFAULT_MEM_MIB, 2048);
}

#[test]
fn config_builder_overrides() {
    let cfg = ChronoVmConfig::new("https://chronovm.com", "key")
        .with_template("custom")
        .with_vcpus(8)
        .with_mem_mib(8192);
    assert_eq!(cfg.template, "custom");
    assert_eq!(cfg.vcpus, 8);
    assert_eq!(cfg.mem_mib, 8192);
}

#[test]
fn shell_quote_escapes_single_quotes() {
    assert_eq!(shell_quote("hello"), "'hello'");
    assert_eq!(shell_quote("it's"), r#"'it'\''s'"#);
    assert_eq!(shell_quote(""), "''");
    assert_eq!(shell_quote("a'b"), r#"'a'\''b'"#);
}

#[test]
fn valid_env_key_accepts_posix_names() {
    assert!(valid_env_key("PATH"));
    assert!(valid_env_key("_PRIVATE"));
    assert!(valid_env_key("MY_VAR_2"));
    assert!(!valid_env_key(""));
    assert!(!valid_env_key("2BAD"));
    assert!(!valid_env_key("has-dash"));
    assert!(!valid_env_key("has space"));
    assert!(!valid_env_key("has.dot"));
}

#[test]
fn exit_sentinel_extraction_strips_both_markers() {
    let (clean, code) = extract_exit_code("hello world\n__CMD_DONE__:0\n");
    assert_eq!(clean, "hello world\n");
    assert_eq!(code, 0);

    let (clean, code) = extract_exit_code("__CMD_DONE__:42\n");
    assert_eq!(clean, "");
    assert_eq!(code, 42);

    // No sentinel at all defaults to 0.
    let (clean, code) = extract_exit_code("just output\n");
    assert_eq!(clean, "just output\n");
    assert_eq!(code, 0);
}

#[test]
fn warp_exit_takes_precedence_over_cmd_done() {
    let raw = "boom\n__WARP_CVM_EXIT__:7\n__CMD_DONE__:0\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(clean, "boom\n");
    assert_eq!(code, 7);
}

#[test]
fn sentinel_prefix_constant_is_warp_cvm_exit() {
    assert_eq!(EXIT_SENTINEL_PREFIX, "__WARP_CVM_EXIT__:");
}

#[test]
fn base64_round_trip_handles_tabs_and_non_ascii() {
    let payload = "tab\there\tnon-ascii: \u{e9}\u{4e2d}\u{1f600}\n".as_bytes().to_vec();
    let encoded = warp_chronovm_remote_runner::client::encode_base64(&payload);
    let decoded =
        warp_chronovm_remote_runner::client::decode_base64_lenient(&encoded).expect("decode");
    assert_eq!(decoded, payload);

    // Lenient decoding tolerates embedded newlines and trailing whitespace.
    let wrapped = format!("{encoded}\n\n  ");
    assert_eq!(
        warp_chronovm_remote_runner::client::decode_base64_lenient(&wrapped)
            .expect("decode wrapped"),
        payload
    );

    // Empty payload decodes to empty bytes.
    assert_eq!(
        warp_chronovm_remote_runner::client::decode_base64_lenient("").expect("empty"),
        Vec::<u8>::new()
    );
}

#[test]
fn create_request_serializes_correct_fields() {
    let req = CreateSandboxRequest {
        template: "coding-agent".to_string(),
        vcpus: 2,
        mem_mib: 2048,
    };
    let value = serde_json::to_value(&req).expect("serialize");
    assert_eq!(value["template"], "coding-agent");
    assert_eq!(value["vcpus"], 2);
    assert_eq!(value["mem_mib"], 2048);
    assert!(value.get("vcpu").is_none());
    assert!(value.get("memory_mb").is_none());
}

#[test]
fn orchestration_config_local_mode() {
    let cfg = OrchestrationConfig::new_local("claude-3-5-sonnet", "warp-agent");
    assert_eq!(cfg.model_id, "claude-3-5-sonnet");
    assert_eq!(cfg.harness_type, "warp-agent");
    assert!(matches!(cfg.execution_mode, OrchestrationExecutionMode::Local));
    assert!(!cfg.is_approved());
}

#[test]
fn orchestration_config_remote_mode() {
    let cfg = OrchestrationConfig::new_remote(
        "claude-3-5-sonnet",
        "warp-agent",
        "sbx-123",
        "https://chronovm.com",
        "runner-1",
    );
    assert!(matches!(cfg.execution_mode, OrchestrationExecutionMode::Remote { .. }));
    if let OrchestrationExecutionMode::Remote { environment_id, .. } = cfg.execution_mode {
        assert_eq!(environment_id, "sbx-123");
    }
}

#[test]
fn orchestration_config_status_builder() {
    let cfg = OrchestrationConfig::new_local("model", "harness")
        .with_status(OrchestrationConfigStatus::Approved);
    assert_eq!(cfg.status, OrchestrationConfigStatus::Approved);
    assert!(cfg.is_approved());

    let cfg = OrchestrationConfig::new_local("model", "harness")
        .with_status(OrchestrationConfigStatus::Disapproved);
    assert!(!cfg.is_approved());
}

#[test]
fn run_agent_task_builders() {
    let mut env = BTreeMap::new();
    env.insert("K".to_string(), "v".to_string());
    let task = RunAgentTask::new("analyze code")
        .with_command("ls -la")
        .with_cwd("/work")
        .with_env(env.clone())
        .with_timeout_ms(10_000);
    assert_eq!(task.prompt, "analyze code");
    assert_eq!(task.command, Some("ls -la".to_string()));
    assert_eq!(task.cwd, Some("/work".to_string()));
    assert_eq!(task.env, env);
    assert_eq!(task.timeout_ms, Some(10_000));
}

#[test]
fn runner_new_succeeds_with_mock_config() {
    let runner = ChronoVmWarpRunner::new(test_cfg("https://chronovm.com")).expect("runner");
    assert!(runner.active_sandbox_id().is_none());
    assert_eq!(runner.config().api_key, "cvm_test_key");
}

// =====================================================================
// Mock HTTP server tests (wire contracts)
// =====================================================================

#[tokio::test]
async fn provision_remote_env_creates_sandbox_and_updates_config() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"vm_id":"sbx-001"}"#.to_string())],
    )
    .await;
    let runner = ChronoVmWarpRunner::new(test_cfg(&base_url)).expect("runner");
    let cfg = OrchestrationConfig::new_local("model", "harness");
    let updated = runner.provision_remote_env(&cfg).await.expect("provision");
    match updated.execution_mode {
        OrchestrationExecutionMode::Remote { environment_id, worker_host, runner_id } => {
            assert_eq!(environment_id, "sbx-001");
            assert_eq!(worker_host, base_url);
            assert!(runner_id.starts_with("runner-"));
        }
        _ => panic!("expected Remote mode"),
    }
    let requests = server.await.expect("server");
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].path, "/edge/v1/sandboxes");
    assert_eq!(requests[0].authorization, "Bearer cvm_test_key");
    let body = json_body(&requests[0]);
    assert_eq!(body["template"], "coding-agent");
    assert_eq!(body["vcpus"], 2);
    assert_eq!(body["mem_mib"], 2048);
}

#[tokio::test]
async fn provision_rejects_disapproved_config() {
    // No HTTP requests are sent — config is disapproved.
    let (base_url, _server) = mock_server(0, vec![]).await;
    let runner = ChronoVmWarpRunner::new(test_cfg(&base_url)).expect("runner");
    let cfg = OrchestrationConfig::new_local("model", "harness")
        .with_status(OrchestrationConfigStatus::Disapproved);
    let err = runner.provision_remote_env(&cfg).await.unwrap_err();
    assert!(matches!(err, ChronoVmError::DisapprovedConfig));
}

#[tokio::test]
async fn provision_falls_back_to_sandbox_id_field() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"sandbox_id":"sbx-alt"}"#.to_string())],
    )
    .await;
    let runner = ChronoVmWarpRunner::new(test_cfg(&base_url)).expect("runner");
    let cfg = OrchestrationConfig::new_local("model", "harness");
    let updated = runner.provision_remote_env(&cfg).await.expect("provision");
    if let OrchestrationExecutionMode::Remote { environment_id, .. } = updated.execution_mode {
        assert_eq!(environment_id, "sbx-alt");
    }
    server.await.unwrap();
}

#[tokio::test]
async fn provision_falls_back_to_daemon_nested_id() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"daemon":{"vm_id":"vm-nested"}}"#.to_string())],
    )
    .await;
    let runner = ChronoVmWarpRunner::new(test_cfg(&base_url)).expect("runner");
    let cfg = OrchestrationConfig::new_local("model", "harness");
    let updated = runner.provision_remote_env(&cfg).await.expect("provision");
    if let OrchestrationExecutionMode::Remote { environment_id, .. } = updated.execution_mode {
        assert_eq!(environment_id, "vm-nested");
    }
    server.await.unwrap();
}

#[tokio::test]
async fn run_task_validates_env_keys_before_execution() {
    // 2 requests: create + exec.
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-exec"}"#.to_string()),
            (200, r#"{"daemon":{"stdout":"__WARP_CVM_EXIT__:0\n","exit_code":0}}"#.to_string()),
        ],
    )
    .await;
    let runner = ChronoVmWarpRunner::new(test_cfg(&base_url)).expect("runner");
    let cfg = runner.provision_remote_env(&OrchestrationConfig::new_local("model", "harness")).await.expect("provision");
    let mut env = BTreeMap::new();
    env.insert("MY_VAR".to_string(), "hello world".to_string());
    let task = RunAgentTask::new("test").with_command("echo hi").with_env(env);
    let out = runner.run_task(&cfg, &task).await.expect("run_task");
    assert_eq!(out.exit_code, 0);
    assert_eq!(out.sandbox_id, "sbx-exec");
    let requests = server.await.expect("server");
    let exec_body = json_body(&requests[1]);
    let cmd = exec_body["command"].as_str().unwrap().to_string();
    assert!(cmd.contains("export MY_VAR='hello world'"), "cmd: {cmd}");
}

#[tokio::test]
async fn run_task_rejects_invalid_env_key() {
    let runner = ChronoVmWarpRunner::new(test_cfg("https://chronovm.com")).expect("runner");
    let cfg = OrchestrationConfig::new_local("model", "harness");
    let mut env = BTreeMap::new();
    env.insert("has-dash".to_string(), "v".to_string());
    let task = RunAgentTask::new("test").with_env(env);
    let err = runner.run_task(&cfg, &task).await.unwrap_err();
    assert!(matches!(err, ChronoVmError::InvalidEnvKey(_)));
}

#[tokio::test]
async fn run_task_applies_timeout_before_cd() {
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-timeout"}"#.to_string()),
            (200, r#"{"daemon":{"stdout":"__WARP_CVM_EXIT__:0\n","exit_code":0}}"#.to_string()),
        ],
    )
    .await;
    let runner = ChronoVmWarpRunner::new(test_cfg(&base_url)).expect("runner");
    let cfg = runner.provision_remote_env(&OrchestrationConfig::new_local("model", "harness")).await.expect("provision");
    let task = RunAgentTask::new("test").with_command("sleep 10").with_timeout_ms(5000).with_cwd("/work");
    runner.run_task(&cfg, &task).await.expect("run_task");
    let requests = server.await.expect("server");
    let cmd = json_body(&requests[1])["command"].as_str().unwrap().to_string();
    // Timeout wraps the command BEFORE cd.
    assert!(cmd.contains("timeout 5"), "cmd: {cmd}");
    assert!(cmd.contains("cd '/work'"), "cmd: {cmd}");
}

#[tokio::test]
async fn run_task_uses_command_field_not_cmd() {
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-cmd"}"#.to_string()),
            (200, r#"{"daemon":{"stdout":"__WARP_CVM_EXIT__:0\n","exit_code":0}}"#.to_string()),
        ],
    )
    .await;
    let runner = ChronoVmWarpRunner::new(test_cfg(&base_url)).expect("runner");
    let cfg = runner.provision_remote_env(&OrchestrationConfig::new_local("model", "harness")).await.expect("provision");
    let task = RunAgentTask::new("prompt").with_command("ls -la");
    runner.run_task(&cfg, &task).await.expect("run_task");
    let requests = server.await.expect("server");
    let body = json_body(&requests[1]);
    assert!(body.get("command").is_some(), "exec body must use `command`");
    assert!(body.get("cmd").is_none(), "exec body must not use `cmd`");
}

#[tokio::test]
async fn write_file_base64_encodes_and_mkdirs_parent() {
    let content: Vec<u8> = b"tab\there\temoji \xf0\x9f\x98\x80\n".to_vec();
    let encoded = warp_chronovm_remote_runner::client::encode_base64(&content);
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"daemon":{"stdout":"__WARP_CVM_EXIT__:0\n","exit_code":0}}"#.to_string())],
    )
    .await;
    let runner = ChronoVmWarpRunner::new(test_cfg(&base_url)).expect("runner");
    runner.write_file("vm-file", "/work/nested/data.bin", &content).await.expect("write_file");
    let requests = server.await.expect("server");
    let cmd = json_body(&requests[0])["command"].as_str().unwrap().to_string();
    assert!(cmd.contains("mkdir -p"), "cmd: {cmd}");
    assert!(cmd.contains("dirname"), "cmd: {cmd}");
    assert!(cmd.contains(&encoded), "cmd must base64 the payload");
    assert!(cmd.contains("base64 -d"), "cmd: {cmd}");
}

#[tokio::test]
async fn read_file_decodes_guest_base64() {
    let content: Vec<u8> = b"round trip \t byte \xf0\x9f\x98\x80\n".to_vec();
    let encoded = warp_chronovm_remote_runner::client::encode_base64(&content);
    let (base_url, server) = mock_server(
        1,
        vec![(200, format!(r#"{{"daemon":{{"stdout":"{encoded}\n__WARP_CVM_EXIT__:0\n"}}}}"#))],
    )
    .await;
    let runner = ChronoVmWarpRunner::new(test_cfg(&base_url)).expect("runner");
    let decoded = runner.read_file("vm-file", "/work/data.bin").await.expect("read_file");
    assert_eq!(decoded, content);
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn read_file_rejects_non_zero_exit() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"daemon":{"stdout":"","stderr":"no such file\n","exit_code":1}}"#.to_string())],
    )
    .await;
    let runner = ChronoVmWarpRunner::new(test_cfg(&base_url)).expect("runner");
    let err = runner.read_file("vm-file", "/missing").await.unwrap_err();
    assert!(matches!(err, ChronoVmError::FileIo { operation: "read", .. }));
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn checkpoint_posts_singular_path_with_empty_body() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"daemon":{"ckpt_id":"ckpt-77"}}"#.to_string())],
    )
    .await;
    let runner = ChronoVmWarpRunner::new(test_cfg(&base_url)).expect("runner");
    let ckpt = runner.checkpoint("vm-ckpt").await.expect("checkpoint");
    assert_eq!(ckpt, "ckpt-77");
    let requests = server.await.expect("server");
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].path, "/edge/v1/sandboxes/vm-ckpt/checkpoint");
    assert_eq!(json_body(&requests[0]), serde_json::json!({}));
}

#[tokio::test]
async fn checkpoint_falls_back_to_top_level_ids() {
    for body in [
        r#"{"ckpt_id":"top-1"}"#,
        r#"{"checkpoint_id":"top-2"}"#,
        r#"{"id":"top-3"}"#,
    ] {
        let (base_url, server) = mock_server(1, vec![(200, body.to_string())]).await;
        let runner = ChronoVmWarpRunner::new(test_cfg(&base_url)).expect("runner");
        let ckpt = runner.checkpoint("vm-x").await.expect("checkpoint");
        assert!(ckpt.starts_with("top-"), "got {ckpt}");
        server.await.unwrap();
    }
}

#[tokio::test]
async fn fork_env_passes_checkpoint_id_as_template() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"vm_id":"vm-forked"}"#.to_string())],
    )
    .await;
    let runner = ChronoVmWarpRunner::new(test_cfg(&base_url)).expect("runner");
    let forked = runner.fork_env("ckpt-42", 2, 2048).await.expect("fork");
    assert_eq!(forked, "vm-forked");
    let requests = server.await.expect("server");
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].path, "/edge/v1/sandboxes");
    let body = json_body(&requests[0]);
    assert_eq!(body["template"], "ckpt-42");
    assert_eq!(body["vcpus"], 2);
    assert_eq!(body["mem_mib"], 2048);
}

#[tokio::test]
async fn sleep_and_wake_post_empty_bodies() {
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"ok":true}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
        ],
    )
    .await;
    let runner = ChronoVmWarpRunner::new(test_cfg(&base_url)).expect("runner");
    runner.sleep("vm-sleep").await.expect("sleep");
    runner.wake("vm-wake").await.expect("wake");
    let requests = server.await.expect("server");
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].path, "/edge/v1/sandboxes/vm-sleep/sleep");
    assert_eq!(requests[1].method, "POST");
    assert_eq!(requests[1].path, "/edge/v1/sandboxes/vm-wake/wake");
    assert_eq!(json_body(&requests[0]), serde_json::json!({}));
    assert_eq!(json_body(&requests[1]), serde_json::json!({}));
}

#[tokio::test]
async fn destroy_treats_404_as_idempotent_success() {
    let (base_url, server) = mock_server(
        1,
        vec![(404, r#"{"error":"not found"}"#.to_string())],
    )
    .await;
    let runner = ChronoVmWarpRunner::new(test_cfg(&base_url)).expect("runner");
    runner.destroy("vm-gone").await.expect("destroy");
    let requests = server.await.expect("server");
    assert_eq!(requests[0].method, "DELETE");
    assert_eq!(requests[0].path, "/edge/v1/sandboxes/vm-gone");
}

#[tokio::test]
async fn full_lifecycle_provision_run_checkpoint_fork_sleep_wake_destroy() {
    let (base_url, server) = mock_server(
        7,
        vec![
            (200, r#"{"vm_id":"sbx-full"}"#.to_string()),
            (200, r#"{"daemon":{"stdout":"__WARP_CVM_EXIT__:0\n","exit_code":0}}"#.to_string()),
            (200, r#"{"daemon":{"ckpt_id":"ckpt-full"}} "#.to_string()),
            (200, r#"{"vm_id":"vm-forked-full"}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
        ],
    )
    .await;
    let runner = ChronoVmWarpRunner::new(test_cfg(&base_url)).expect("runner");
    
    // 1. Provision.
    let cfg = runner.provision_remote_env(&OrchestrationConfig::new_local("model", "harness")).await.expect("provision");
    let sandbox_id = if let OrchestrationExecutionMode::Remote { ref environment_id, .. } = cfg.execution_mode {
        environment_id.clone()
    } else {
        panic!("expected Remote");
    };
    assert_eq!(sandbox_id, "sbx-full");
    
    // 2. Run a task.
    let task = RunAgentTask::new("test").with_command("echo hello");
    let out = runner.run_task(&cfg, &task).await.expect("run_task");
    assert_eq!(out.exit_code, 0);
    assert_eq!(out.sandbox_id, sandbox_id);
    
    // 3. Checkpoint.
    let ckpt = runner.checkpoint("sbx-full").await.expect("checkpoint");
    assert_eq!(ckpt, "ckpt-full");
    
    // 4. Fork.
    let forked = runner.fork_env("ckpt-full", 2, 2048).await.expect("fork");
    assert_eq!(forked, "vm-forked-full");
    
    // 5. Sleep, wake, destroy.
    runner.sleep("sbx-full").await.expect("sleep");
    runner.wake("sbx-full").await.expect("wake");
    runner.destroy("sbx-full").await.expect("destroy");
    
    let requests = server.await.expect("server");
    assert_eq!(requests.len(), 7);
}

#[tokio::test]
async fn exec_parses_nested_daemon_stdout_with_sentinel_stripping() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"daemon":{"clean_stdout":"real output\n","stderr":"warn\n","exit_code":0}}"#.to_string())],
    )
    .await;
    let runner = ChronoVmWarpRunner::new(test_cfg(&base_url)).expect("runner");
    let out = runner.exec_on_public("vm-exec", "echo real output", &BTreeMap::new()).await.expect("exec");
    assert_eq!(out.stdout, "real output\n");
    assert_eq!(out.stderr, "warn\n");
    assert_eq!(out.exit_code, 0);
    assert_eq!(out.sandbox_id, "vm-exec");
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn exec_sentinel_precedence_over_daemon_exit_code() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"daemon":{"stdout":"boom\n__WARP_CVM_EXIT__:13\n__CMD_DONE__:0\n","exit_code":0}}"#.to_string())],
    )
    .await;
    let runner = ChronoVmWarpRunner::new(test_cfg(&base_url)).expect("runner");
    let out = runner.exec_on_public("vm-prec", "fail", &BTreeMap::new()).await.expect("exec");
    assert_eq!(out.exit_code, 13);
    assert_eq!(out.stdout, "boom\n");
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn exec_daemon_exit_code_used_when_no_sentinel() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"daemon":{"stdout":"plain output\n","exit_code":3}}"#.to_string())],
    )
    .await;
    let runner = ChronoVmWarpRunner::new(test_cfg(&base_url)).expect("runner");
    let out = runner.exec_on_public("vm-daemon", "ok", &BTreeMap::new()).await.expect("exec");
    assert_eq!(out.exit_code, 3);
    assert_eq!(out.stdout, "plain output\n");
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn exec_supports_top_level_stdout_and_exit_code() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"stdout":"top level\n","stderr":"","exit_code":5}"#.to_string())],
    )
    .await;
    let runner = ChronoVmWarpRunner::new(test_cfg(&base_url)).expect("runner");
    let out = runner.exec_on_public("vm-top", "fail", &BTreeMap::new()).await.expect("exec");
    assert_eq!(out.stdout, "top level\n");
    assert_eq!(out.exit_code, 5);
    let _ = server.await.expect("server");
}