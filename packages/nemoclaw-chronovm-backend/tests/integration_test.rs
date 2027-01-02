// Integration tests: pure helpers + a local TcpListener mock HTTP server
// exercising the full ChronoVM Edge wire contract. No external deps.

use nemoclaw_chronovm_backend::backend::ChronoVmNemoClawBackend;
use nemoclaw_chronovm_backend::client::{
    extract_exit_code, shell_quote, ChronoVmConfig, CreateSandboxRequest,
    DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
};
use nemoclaw_chronovm_backend::contract::{Backend, Mutation, ObservationError, Row};
use nemoclaw_chronovm_backend::error::ChronoVmError;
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
    }
}

fn json_body(req: &MockRequest) -> serde_json::Value {
    serde_json::from_str(&req.body).expect("json body")
}

// =====================================================================
// Pure helper tests (no network)
// =====================================================================

#[test]
fn backend_name_and_contract() {
    let backend = ChronoVmNemoClawBackend::new(test_cfg("https://chronovm.com")).expect("backend");
    fn assert_backend<T: Backend + ?Sized>() {}
    assert_backend::<ChronoVmNemoClawBackend>();
    let _ = backend;
}

#[test]
fn config_defaults_and_trailing_slash_normalization() {
    let cfg = ChronoVmConfig::new("https://example.com///", "key");
    assert_eq!(cfg.base_url, "https://example.com");
    assert_eq!(DEFAULT_BASE_URL, "https://chronovm.com");
    assert_eq!(DEFAULT_TEMPLATE, "coding-agent");
    assert_eq!(DEFAULT_VCPUS, 4);
    assert_eq!(DEFAULT_MEM_MIB, 4096);
}

#[test]
fn shell_quote_escapes_single_quotes() {
    assert_eq!(shell_quote("hello"), "'hello'");
    assert_eq!(shell_quote("it's"), r#"'it'\''s'"#);
    assert_eq!(shell_quote(""), "''");
    assert_eq!(shell_quote("a'b"), r#"'a'\''b'"#);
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
fn nemoclaw_exit_takes_precedence_over_cmd_done() {
    let raw = "boom\n__NEMO_CVM_EXIT__:7\n__CMD_DONE__:0\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(clean, "boom\n");
    assert_eq!(code, 7);
}

#[test]
fn base64_round_trip_handles_tabs_and_non_ascii() {
    let payload = "tab\there\tnon-ascii: \u{e9}\u{4e2d}\u{1f600}\n".as_bytes().to_vec();
    let encoded = nemoclaw_chronovm_backend::client::encode_base64(&payload);
    let decoded = nemoclaw_chronovm_backend::client::decode_base64_lenient(&encoded).expect("decode");
    assert_eq!(decoded, payload);

    // Lenient decoding tolerates embedded newlines and trailing whitespace.
    let wrapped = format!("{encoded}\n\n  ");
    assert_eq!(nemoclaw_chronovm_backend::client::decode_base64_lenient(&wrapped).expect("decode wrapped"), payload);

    // Empty payload decodes to empty bytes.
    assert_eq!(nemoclaw_chronovm_backend::client::decode_base64_lenient("").expect("empty"), Vec::<u8>::new());
}

#[test]
fn mutation_complete_has_state_no_error() {
    let mut row = Row::new();
    row.insert("vm_id".to_string(), "vm-123".to_string());
    let result = Mutation::complete(row);
    assert!(result.state().is_some());
    assert!(result.error().is_none());
}

#[test]
fn mutation_failed_has_no_state_with_error() {
    let err = ObservationError::new("test error");
    let result = Mutation::failed(err);
    assert!(result.state().is_none());
    assert!(result.error().is_some());
    assert_eq!(result.error().unwrap().message(), "test error");
}

#[test]
fn mutation_partial_has_both_state_and_error() {
    let mut row = Row::new();
    row.insert("vm_id".to_string(), "vm-456".to_string());
    let err = ObservationError::new("post-op failed");
    let result = Mutation::partial(row, err);
    assert!(result.state().is_some());
    assert!(result.error().is_some());
    assert_eq!(result.state().unwrap().get("vm_id").unwrap(), "vm-456");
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

// =====================================================================
// Mock HTTP server tests (wire contracts)
// =====================================================================

#[tokio::test]
async fn create_sandbox_posts_correct_body_and_reads_id() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"vm_id":"vm-001"}"#.to_string())],
    )
    .await;
    let backend = ChronoVmNemoClawBackend::new(test_cfg(&base_url)).expect("backend");
    let id = backend.create_sandbox("coding-agent", 4, 4096).await.expect("create");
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
async fn create_sandbox_reads_daemon_nested_id() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"daemon":{"vm_id":"vm-nested"}}"#.to_string())],
    )
    .await;
    let backend = ChronoVmNemoClawBackend::new(test_cfg(&base_url)).expect("backend");
    assert_eq!(backend.create_sandbox("coding-agent", 4, 4096).await.unwrap(), "vm-nested");
    server.await.unwrap();
}

#[tokio::test]
async fn exec_uses_command_field_not_cmd() {
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            r#"{"daemon":{"stdout":"__NEMO_CVM_EXIT__:0\n"}}"#.to_string(),
        )],
    )
    .await;
    let backend = ChronoVmNemoClawBackend::new(test_cfg(&base_url)).expect("backend");
    backend
        .exec("vm-cmd", "ls -la")
        .await
        .expect("exec");
    let requests = server.await.expect("server");
    let body = json_body(&requests[0]);
    assert!(body.get("command").is_some(), "exec body must use `command`");
    assert!(body.get("cmd").is_none(), "exec body must not use `cmd`");
    assert!(body["command"].as_str().unwrap().contains("ls -la"));
}

#[tokio::test]
async fn exec_parses_nested_daemon_stdout_with_sentinel_stripping() {
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            r#"{"daemon":{"clean_stdout":"real output\n","stderr":"warn\n","exit_code":0}}"#
                .to_string(),
        )],
    )
    .await;
    let backend = ChronoVmNemoClawBackend::new(test_cfg(&base_url)).expect("backend");
    let out = backend
        .exec("vm-exec", "echo real output")
        .await
        .expect("exec");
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
        vec![(
            200,
            r#"{"daemon":{"stdout":"boom\n__NEMO_CVM_EXIT__:13\n__CMD_DONE__:0\n","exit_code":0}}"#
                .to_string(),
        )],
    )
    .await;
    let backend = ChronoVmNemoClawBackend::new(test_cfg(&base_url)).expect("backend");
    let out = backend
        .exec("vm-prec", "fail")
        .await
        .expect("exec");
    assert_eq!(out.exit_code, 13);
    assert_eq!(out.stdout, "boom\n");
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn file_round_trip_is_lossless_for_tabs_and_emoji() {
    let content: Vec<u8> = b"tab\there\temoji \xf0\x9f\x98\x80 \xe4\xb8\xad\n".to_vec();
    let encoded = nemoclaw_chronovm_backend::client::encode_base64(&content);

    // write_file: write -> read-back verify (2 requests).
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"daemon":{"stdout":"__NEMO_CVM_EXIT__:0\n"}}"#.to_string()),
            (
                200,
                format!(r#"{{"daemon":{{"stdout":"{encoded}\n__NEMO_CVM_EXIT__:0\n"}}}}"#),
            ),
        ],
    )
    .await;
    let backend = ChronoVmNemoClawBackend::new(test_cfg(&base_url)).expect("backend");
    backend
        .write_file("vm-file", "/work/data.bin", &content)
        .await
        .expect("write_file");
    let requests = server.await.expect("server");
    // write script base64-encodes the payload.
    let write_cmd = json_body(&requests[0])["command"].as_str().unwrap().to_string();
    assert!(write_cmd.contains(&encoded), "write must base64 the payload");
    assert!(write_cmd.contains("base64 -d"));

    // read_file decodes the guest base64 back to bytes.
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            format!(r#"{{"daemon":{{"stdout":"{encoded}\n__NEMO_CVM_EXIT__:0\n"}}}}"#),
        )],
    )
    .await;
    let backend = ChronoVmNemoClawBackend::new(test_cfg(&base_url)).expect("backend");
    let decoded = backend.read_file("vm-file", "/work/data.bin").await.expect("read_file");
    assert_eq!(decoded, content);
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn checkpoint_posts_singular_path_with_empty_body() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"daemon":{"ckpt_id":"ckpt-77"}}"#.to_string())],
    )
    .await;
    let backend = ChronoVmNemoClawBackend::new(test_cfg(&base_url)).expect("backend");
    let ckpt = backend.checkpoint("vm-ckpt").await.expect("checkpoint");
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
        let backend = ChronoVmNemoClawBackend::new(test_cfg(&base_url)).expect("backend");
        let ckpt = backend.checkpoint("vm-x").await.expect("checkpoint");
        assert!(ckpt.starts_with("top-"), "got {ckpt}");
        server.await.unwrap();
    }
}

#[tokio::test]
async fn fork_passes_checkpoint_id_as_template() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"vm_id":"vm-forked"}"#.to_string())],
    )
    .await;
    let backend = ChronoVmNemoClawBackend::new(test_cfg(&base_url)).expect("backend");
    let forked = backend.fork("ckpt-42", Some(2), Some(2048)).await.expect("fork");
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
    let backend = ChronoVmNemoClawBackend::new(test_cfg(&base_url)).expect("backend");
    backend.sleep("vm-sleep").await.expect("sleep");
    backend.wake("vm-wake").await.expect("wake");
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
    let backend = ChronoVmNemoClawBackend::new(test_cfg(&base_url)).expect("backend");
    backend.destroy("vm-gone").await.expect("destroy");
    let requests = server.await.expect("server");
    assert_eq!(requests[0].method, "DELETE");
    assert_eq!(requests[0].path, "/edge/v1/sandboxes/vm-gone");
}

// =====================================================================
// Backend trait tests
// =====================================================================

#[tokio::test]
async fn backend_plan_sandbox_validates_defaults() {
    let backend = ChronoVmNemoClawBackend::new(test_cfg("https://chronovm.com")).expect("backend");
    let desired = Row::new();
    let plan = backend.plan("sandbox", &desired).await.expect("plan");
    assert_eq!(plan.get("template").unwrap(), DEFAULT_TEMPLATE);
    assert_eq!(plan.get("vcpus").unwrap(), "4");
    assert_eq!(plan.get("mem_mib").unwrap(), "4096");
}

#[tokio::test]
async fn backend_plan_sandbox_custom_sizing() {
    let backend = ChronoVmNemoClawBackend::new(test_cfg("https://chronovm.com")).expect("backend");
    let mut desired = Row::new();
    desired.insert("template".to_string(), "custom".to_string());
    desired.insert("vcpus".to_string(), "8".to_string());
    desired.insert("mem_mib".to_string(), "8192".to_string());
    desired.insert("state".to_string(), "running".to_string());
    let plan = backend.plan("sandbox", &desired).await.expect("plan");
    assert_eq!(plan.get("template").unwrap(), "custom");
    assert_eq!(plan.get("vcpus").unwrap(), "8");
    assert_eq!(plan.get("mem_mib").unwrap(), "8192");
    assert_eq!(plan.get("state").unwrap(), "running");
}

#[tokio::test]
async fn backend_plan_sandbox_rejects_invalid_vcpus() {
    let backend = ChronoVmNemoClawBackend::new(test_cfg("https://chronovm.com")).expect("backend");
    let mut desired = Row::new();
    desired.insert("vcpus".to_string(), "0".to_string());
    let err = backend.plan("sandbox", &desired).await.unwrap_err();
    assert!(matches!(err, ChronoVmError::InvalidDesired(_)));
}

#[tokio::test]
async fn backend_plan_sandbox_rejects_invalid_state() {
    let backend = ChronoVmNemoClawBackend::new(test_cfg("https://chronovm.com")).expect("backend");
    let mut desired = Row::new();
    desired.insert("state".to_string(), "unknown".to_string());
    let err = backend.plan("sandbox", &desired).await.unwrap_err();
    assert!(matches!(err, ChronoVmError::InvalidDesired(_)));
    assert!(err.to_string().contains("unknown"));
}

#[tokio::test]
async fn backend_plan_checkpoint_requires_sandbox_id() {
    let backend = ChronoVmNemoClawBackend::new(test_cfg("https://chronovm.com")).expect("backend");
    let desired = Row::new();
    let err = backend.plan("checkpoint", &desired).await.unwrap_err();
    assert!(matches!(err, ChronoVmError::InvalidDesired(_)));
    assert!(err.to_string().contains("sandbox_id"));
}

#[tokio::test]
async fn backend_plan_unknown_kind_errors() {
    let backend = ChronoVmNemoClawBackend::new(test_cfg("https://chronovm.com")).expect("backend");
    let desired = Row::new();
    let err = backend.plan("unknown", &desired).await.unwrap_err();
    assert!(matches!(err, ChronoVmError::InvalidKind(_)));
}

#[tokio::test]
async fn backend_ensure_sandbox_creates_and_returns_mutation() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"vm_id":"vm-ensure-1"}"#.to_string())],
    )
    .await;
    let backend = ChronoVmNemoClawBackend::new(test_cfg(&base_url)).expect("backend");
    let mut desired = Row::new();
    desired.insert("template".to_string(), "coding-agent".to_string());
    desired.insert("vcpus".to_string(), "4".to_string());
    desired.insert("mem_mib".to_string(), "4096".to_string());
    let result = backend.ensure("sandbox", &desired, None).await.expect("ensure");
    assert!(result.state().is_some());
    assert!(result.error().is_none());
    let state = result.state().unwrap();
    assert_eq!(state.get("vm_id").unwrap(), "vm-ensure-1");
    server.await.unwrap();
}

#[tokio::test]
async fn backend_ensure_sandbox_with_sleeping_state() {
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"vm-sleep-1"}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
        ],
    )
    .await;
    let backend = ChronoVmNemoClawBackend::new(test_cfg(&base_url)).expect("backend");
    let mut desired = Row::new();
    desired.insert("template".to_string(), "coding-agent".to_string());
    desired.insert("vcpus".to_string(), "4".to_string());
    desired.insert("mem_mib".to_string(), "4096".to_string());
    desired.insert("state".to_string(), "sleeping".to_string());
    let result = backend.ensure("sandbox", &desired, None).await.expect("ensure");
    assert!(result.state().is_some());
    assert!(result.error().is_none());
    assert_eq!(result.state().unwrap().get("state").unwrap(), "sleeping");
    let requests = server.await.expect("server");
    assert_eq!(requests[0].path, "/edge/v1/sandboxes");
    assert_eq!(requests[1].path, "/edge/v1/sandboxes/vm-sleep-1/sleep");
}

#[tokio::test]
async fn backend_ensure_checkpoint_calls_singular_path() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"daemon":{"ckpt_id":"ckpt-ensure-1"}}"#.to_string())],
    )
    .await;
    let backend = ChronoVmNemoClawBackend::new(test_cfg(&base_url)).expect("backend");
    let mut desired = Row::new();
    desired.insert("sandbox_id".to_string(), "vm-ckpt".to_string());
    let result = backend.ensure("checkpoint", &desired, None).await.expect("ensure");
    assert!(result.state().is_some());
    assert_eq!(result.state().unwrap().get("ckpt_id").unwrap(), "ckpt-ensure-1");
    let requests = server.await.expect("server");
    assert_eq!(requests[0].path, "/edge/v1/sandboxes/vm-ckpt/checkpoint");
}

#[tokio::test]
async fn backend_update_sandbox_state_transition() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"ok":true}"#.to_string())],
    )
    .await;
    let backend = ChronoVmNemoClawBackend::new(test_cfg(&base_url)).expect("backend");
    let mut prior = Row::new();
    prior.insert("vm_id".to_string(), "vm-update".to_string());
    prior.insert("state".to_string(), "running".to_string());
    let mut desired = Row::new();
    desired.insert("state".to_string(), "sleeping".to_string());
    let result = backend.update("sandbox", &desired, &prior).await.expect("update");
    assert_eq!(result.state().unwrap().get("state").unwrap(), "sleeping");
    let requests = server.await.expect("server");
    assert_eq!(requests[0].path, "/edge/v1/sandboxes/vm-update/sleep");
}

#[tokio::test]
async fn backend_remove_sandbox_calls_destroy() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"ok":true}"#.to_string())],
    )
    .await;
    let backend = ChronoVmNemoClawBackend::new(test_cfg(&base_url)).expect("backend");
    let mut current = Row::new();
    current.insert("vm_id".to_string(), "vm-remove".to_string());
    let result = backend.remove("sandbox", &current).await.expect("remove");
    assert!(result.state().is_some());
    let requests = server.await.expect("server");
    assert_eq!(requests[0].method, "DELETE");
    assert_eq!(requests[0].path, "/edge/v1/sandboxes/vm-remove");
}

#[tokio::test]
async fn backend_read_sandbox_with_vm_id() {
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            r#"{"state":"running"}"#.to_string(),
        )],
    )
    .await;
    let backend = ChronoVmNemoClawBackend::new(test_cfg(&base_url)).expect("backend");
    let mut prior = Row::new();
    prior.insert("vm_id".to_string(), "vm-read".to_string());
    let result = backend.read("sandbox", &prior).await.expect("read");
    assert!(result.is_some());
    let row = result.unwrap();
    assert_eq!(row.get("vm_id").unwrap(), "vm-read");
    assert_eq!(row.get("state").unwrap(), "running");
    server.await.unwrap();
}

#[tokio::test]
async fn backend_read_sandbox_404_returns_none() {
    let (base_url, server) = mock_server(
        1,
        vec![(404, r#"{"error":"not found"}"#.to_string())],
    )
    .await;
    let backend = ChronoVmNemoClawBackend::new(test_cfg(&base_url)).expect("backend");
    let mut prior = Row::new();
    prior.insert("vm_id".to_string(), "vm-gone".to_string());
    let result = backend.read("sandbox", &prior).await.expect("read");
    assert!(result.is_none());
    server.await.unwrap();
}

#[tokio::test]
async fn exec_daemon_exit_code_used_when_no_sentinel() {
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            r#"{"daemon":{"stdout":"plain output\n","exit_code":3}}"#.to_string(),
        )],
    )
    .await;
    let backend = ChronoVmNemoClawBackend::new(test_cfg(&base_url)).expect("backend");
    let out = backend
        .exec("vm-daemon", "ok")
        .await
        .expect("exec");
    assert_eq!(out.exit_code, 3);
    assert_eq!(out.stdout, "plain output\n");
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn exec_supports_top_level_stdout_and_exit_code() {
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            r#"{"stdout":"top level\n","stderr":"","exit_code":5}"#.to_string(),
        )],
    )
    .await;
    let backend = ChronoVmNemoClawBackend::new(test_cfg(&base_url)).expect("backend");
    let out = backend
        .exec("vm-top", "fail")
        .await
        .expect("exec");
    assert_eq!(out.stdout, "top level\n");
    assert_eq!(out.exit_code, 5);
    let _ = server.await.expect("server");
}