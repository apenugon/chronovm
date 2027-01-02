// Integration tests: pure helpers + a local TcpListener mock HTTP server
// exercising the full ChronoVM Edge wire contract. No external deps.

use agent_desktop_chronovm_backend::client::{
    extract_exit_code, shell_quote, ChronoVmConfig, CreateSandboxRequest,
    DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
};
use agent_desktop_chronovm_backend::desktop::DesktopAction;
use agent_desktop_chronovm_backend::error::ChronoVmError;
use agent_desktop_chronovm_backend::backend::{session_info_from, ChronoVmDesktopBackend};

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
        template: "desktop-agent".to_string(),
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
    assert_eq!(DEFAULT_TEMPLATE, "desktop-agent");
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
fn ad_exit_takes_precedence_over_cmd_done() {
    let raw = "boom\n__AD_CVM_EXIT__:7\n__CMD_DONE__:0\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(clean, "boom\n");
    assert_eq!(code, 7);
}

#[test]
fn sentinel_prefix_constant_is_ad_cvm_exit() {
    assert_eq!(EXIT_SENTINEL_PREFIX, "__AD_CVM_EXIT__:");
}

#[test]
fn base64_round_trip_handles_tabs_and_non_ascii() {
    let payload = "tab\there\tnon-ascii: \u{e9}\u{4e2d}\u{1f600}\n".as_bytes().to_vec();
    let encoded = agent_desktop_chronovm_backend::client::encode_base64(&payload);
    let decoded =
        agent_desktop_chronovm_backend::client::decode_base64_lenient(&encoded).expect("decode");
    assert_eq!(decoded, payload);

    // Lenient decoding tolerates embedded newlines and trailing whitespace.
    let wrapped = format!("{encoded}\n\n  ");
    assert_eq!(
        agent_desktop_chronovm_backend::client::decode_base64_lenient(&wrapped)
            .expect("decode wrapped"),
        payload
    );

    // Empty payload decodes to empty bytes.
    assert_eq!(
        agent_desktop_chronovm_backend::client::decode_base64_lenient("").expect("empty"),
        Vec::<u8>::new()
    );
}

#[test]
fn create_request_serializes_correct_fields() {
    let req = CreateSandboxRequest {
        template: "desktop-agent".to_string(),
        vcpus: 2,
        mem_mib: 2048,
    };
    let value = serde_json::to_value(&req).expect("serialize");
    assert_eq!(value["template"], "desktop-agent");
    assert_eq!(value["vcpus"], 2);
    assert_eq!(value["mem_mib"], 2048);
    assert!(value.get("vcpu").is_none());
    assert!(value.get("memory_mb").is_none());
}

#[test]
fn backend_new_succeeds_with_mock_config() {
    let backend = ChronoVmDesktopBackend::new(test_cfg("https://chronovm.com")).expect("backend");
    assert!(backend.active_sandbox_id().is_none());
    assert_eq!(backend.config().api_key, "cvm_test_key");
    assert_eq!(backend.config().template, "desktop-agent");
}

#[test]
fn session_info_from_extracts_config() {
    let backend = ChronoVmDesktopBackend::new(test_cfg("https://chronovm.com")).expect("backend");
    let info = session_info_from(&backend, "sbx-123");
    assert_eq!(info.sandbox_id, "sbx-123");
    assert_eq!(info.template, "desktop-agent");
    assert_eq!(info.vcpus, 2);
    assert_eq!(info.mem_mib, 2048);
}

// =====================================================================
// Mock HTTP server tests (wire contracts)
// =====================================================================

#[tokio::test]
async fn create_sandbox_posts_correct_body_and_reads_top_level_vm_id() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"vm_id":"sbx-001"}"#.to_string())],
    )
    .await;
    let backend = ChronoVmDesktopBackend::new(test_cfg(&base_url)).expect("backend");
    let id = backend
        .create_desktop()
        .await
        .expect("create");
    assert_eq!(id, "sbx-001");
    let requests = server.await.expect("server");
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].path, "/edge/v1/sandboxes");
    assert_eq!(requests[0].authorization, "Bearer cvm_test_key");
    let body = json_body(&requests[0]);
    assert_eq!(body["template"], "desktop-agent");
    assert_eq!(body["vcpus"], 2);
    assert_eq!(body["mem_mib"], 2048);
}

#[tokio::test]
async fn create_sandbox_falls_back_to_sandbox_id_field() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"sandbox_id":"sbx-alt"}"#.to_string())],
    )
    .await;
    let backend = ChronoVmDesktopBackend::new(test_cfg(&base_url)).expect("backend");
    assert_eq!(
        backend.create_desktop().await.unwrap(),
        "sbx-alt"
    );
    server.await.unwrap();
}

#[tokio::test]
async fn create_sandbox_falls_back_to_daemon_nested_id() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"daemon":{"vm_id":"vm-nested"}}"#.to_string())],
    )
    .await;
    let backend = ChronoVmDesktopBackend::new(test_cfg(&base_url)).expect("backend");
    assert_eq!(
        backend.create_desktop().await.unwrap(),
        "vm-nested"
    );
    server.await.unwrap();
}

#[tokio::test]
async fn ensure_sandbox_provisions_lazily_and_reuses() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"vm_id":"sbx-first"}"#.to_string())],
    )
    .await;
    let backend = ChronoVmDesktopBackend::new(test_cfg(&base_url)).expect("backend");
    let first = backend.ensure_sandbox().await.expect("ensure 1");
    assert_eq!(first, "sbx-first");
    // Second call reuses cached id — no second HTTP request to create.
    let second = backend.ensure_sandbox().await.expect("ensure 2");
    assert_eq!(second, "sbx-first");
    assert_eq!(backend.active_sandbox_id(), Some("sbx-first".to_string()));
    // Only one request was sent; server task completes after the first response.
    let requests = server.await.expect("server");
    assert_eq!(requests.len(), 1);
}

#[tokio::test]
async fn exec_uses_command_field_not_cmd() {
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            r#"{"daemon":{"stdout":"__AD_CVM_EXIT__:0\n"}}"#.to_string(),
        )],
    )
    .await;
    let backend = ChronoVmDesktopBackend::new(test_cfg(&base_url)).expect("backend");
    backend
        .perform(
            "vm-cmd",
            &DesktopAction::RunCommand {
                command: "ls -la".to_string(),
                cwd: None,
            },
        )
        .await
        .expect("exec");
    let requests = server.await.expect("server");
    let body = json_body(&requests[0]);
    assert!(body.get("command").is_some(), "exec body must use `command`");
    assert!(body.get("cmd").is_none(), "exec body must not use `cmd`");
    assert!(body["command"].as_str().unwrap().contains("ls -la"));
}

#[tokio::test]
async fn perform_open_url_quotes_url() {
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            r#"{"daemon":{"stdout":"__AD_CVM_EXIT__:0\n","exit_code":0}}"#.to_string(),
        )],
    )
    .await;
    let backend = ChronoVmDesktopBackend::new(test_cfg(&base_url)).expect("backend");
    backend
        .perform(
            "vm-url",
            &DesktopAction::OpenUrl("https://example.com".to_string()),
        )
        .await
        .expect("perform");
    let requests = server.await.expect("server");
    let body = json_body(&requests[0]);
    let cmd = body["command"].as_str().unwrap().to_string();
    assert!(cmd.contains("'https://example.com'"), "cmd: {cmd}");
    assert!(cmd.contains("xdg-open"), "cmd: {cmd}");
}

#[tokio::test]
async fn perform_launch_app_quotes_program_and_args() {
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            r#"{"daemon":{"stdout":"__AD_CVM_EXIT__:0\n","exit_code":0}}"#.to_string(),
        )],
    )
    .await;
    let backend = ChronoVmDesktopBackend::new(test_cfg(&base_url)).expect("backend");
    backend
        .perform(
            "vm-app",
            &DesktopAction::LaunchApp {
                program: "firefox".to_string(),
                args: vec!["--new-window".to_string(), "https://test.com".to_string()],
            },
        )
        .await
        .expect("perform");
    let requests = server.await.expect("server");
    let body = json_body(&requests[0]);
    let cmd = body["command"].as_str().unwrap().to_string();
    assert!(cmd.contains("'firefox'"), "cmd: {cmd}");
    assert!(cmd.contains("'--new-window'"), "cmd: {cmd}");
    assert!(cmd.contains("'https://test.com'"), "cmd: {cmd}");
}

#[tokio::test]
async fn perform_run_command_with_cwd_prepends_cd() {
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            r#"{"daemon":{"stdout":"__AD_CVM_EXIT__:0\n","exit_code":0}}"#.to_string(),
        )],
    )
    .await;
    let backend = ChronoVmDesktopBackend::new(test_cfg(&base_url)).expect("backend");
    backend
        .perform(
            "vm-cwd",
            &DesktopAction::RunCommand {
                command: "echo hello".to_string(),
                cwd: Some("/work".to_string()),
            },
        )
        .await
        .expect("perform");
    let requests = server.await.expect("server");
    let body = json_body(&requests[0]);
    let cmd = body["command"].as_str().unwrap().to_string();
    assert!(cmd.contains("cd '/work' &&"), "cmd: {cmd}");
}

#[tokio::test]
async fn perform_capture_screen_mkdirs_parent() {
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            r#"{"daemon":{"stdout":"__AD_CVM_EXIT__:0\n","exit_code":0}}"#.to_string(),
        )],
    )
    .await;
    let backend = ChronoVmDesktopBackend::new(test_cfg(&base_url)).expect("backend");
    backend
        .perform(
            "vm-screen",
            &DesktopAction::CaptureScreen {
                path: "/tmp/screenshot.png".to_string(),
            },
        )
        .await
        .expect("perform");
    let requests = server.await.expect("server");
    let body = json_body(&requests[0]);
    let cmd = body["command"].as_str().unwrap().to_string();
    assert!(cmd.contains("mkdir -p"), "cmd: {cmd}");
    assert!(cmd.contains("scrot"), "cmd: {cmd}");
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
    let backend = ChronoVmDesktopBackend::new(test_cfg(&base_url)).expect("backend");
    let out = backend
        .perform(
            "vm-exec",
            &DesktopAction::RunCommand {
                command: "echo real output".to_string(),
                cwd: None,
            },
        )
        .await
        .expect("perform");
    assert_eq!(out.stdout, "real output\n");
    assert_eq!(out.stderr, "warn\n");
    assert_eq!(out.exit_code, 0);
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn exec_sentinel_precedence_over_daemon_exit_code() {
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            r#"{"daemon":{"stdout":"boom\n__AD_CVM_EXIT__:13\n__CMD_DONE__:0\n","exit_code":0}}"#
                .to_string(),
        )],
    )
    .await;
    let backend = ChronoVmDesktopBackend::new(test_cfg(&base_url)).expect("backend");
    let out = backend
        .perform(
            "vm-prec",
            &DesktopAction::RunCommand {
                command: "fail".to_string(),
                cwd: None,
            },
        )
        .await
        .expect("perform");
    assert_eq!(out.exit_code, 13);
    assert_eq!(out.stdout, "boom\n");
    let _ = server.await.expect("server");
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
    let backend = ChronoVmDesktopBackend::new(test_cfg(&base_url)).expect("backend");
    let out = backend
        .perform(
            "vm-daemon",
            &DesktopAction::RunCommand {
                command: "ok".to_string(),
                cwd: None,
            },
        )
        .await
        .expect("perform");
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
    let backend = ChronoVmDesktopBackend::new(test_cfg(&base_url)).expect("backend");
    let out = backend
        .perform(
            "vm-top",
            &DesktopAction::RunCommand {
                command: "fail".to_string(),
                cwd: None,
            },
        )
        .await
        .expect("perform");
    assert_eq!(out.stdout, "top level\n");
    assert_eq!(out.exit_code, 5);
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn write_file_base64_encodes_and_mkdirs_parent() {
    let content: Vec<u8> = b"tab\there\temoji \xf0\x9f\x98\x80\n".to_vec();
    let encoded = agent_desktop_chronovm_backend::client::encode_base64(&content);
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            r#"{"daemon":{"stdout":"__AD_CVM_EXIT__:0\n","exit_code":0}}"#.to_string(),
        )],
    )
    .await;
    let backend = ChronoVmDesktopBackend::new(test_cfg(&base_url)).expect("backend");
    backend
        .write_file("vm-file", "/work/nested/data.bin", &content)
        .await
        .expect("write_file");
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
    let encoded = agent_desktop_chronovm_backend::client::encode_base64(&content);
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            format!(r#"{{"daemon":{{"stdout":"{encoded}\n__AD_CVM_EXIT__:0\n"}}}}"#),
        )],
    )
    .await;
    let backend = ChronoVmDesktopBackend::new(test_cfg(&base_url)).expect("backend");
    let decoded = backend
        .read_file("vm-file", "/work/data.bin")
        .await
        .expect("read_file");
    assert_eq!(decoded, content);
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn read_file_rejects_non_zero_exit() {
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            r#"{"daemon":{"stdout":"","stderr":"no such file\n","exit_code":1}}"#.to_string(),
        )],
    )
    .await;
    let backend = ChronoVmDesktopBackend::new(test_cfg(&base_url)).expect("backend");
    let err = backend
        .read_file("vm-file", "/missing")
        .await
        .unwrap_err();
    assert!(matches!(err, ChronoVmError::FileIo { operation: "read", .. }));
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn perform_read_file_returns_bytes() {
    let content: Vec<u8> = b"test data\n".to_vec();
    let encoded = agent_desktop_chronovm_backend::client::encode_base64(&content);
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            format!(r#"{{"daemon":{{"stdout":"{encoded}\n__AD_CVM_EXIT__:0\n"}}}}"#),
        )],
    )
    .await;
    let backend = ChronoVmDesktopBackend::new(test_cfg(&base_url)).expect("backend");
    let result = backend
        .perform(
            "vm-read",
            &DesktopAction::ReadFile("/work/data.txt".to_string()),
        )
        .await
        .expect("perform");
    assert_eq!(result.exit_code, 0);
    assert_eq!(result.bytes, Some(content));
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn perform_write_file_encodes_base64() {
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            r#"{"daemon":{"stdout":"__AD_CVM_EXIT__:0\n","exit_code":0}}"#.to_string(),
        )],
    )
    .await;
    let backend = ChronoVmDesktopBackend::new(test_cfg(&base_url)).expect("backend");
    let content = "hello world";
    let encoded = agent_desktop_chronovm_backend::client::encode_base64(content.as_bytes());
    backend
        .perform(
            "vm-write",
            &DesktopAction::WriteFile {
                path: "/work/test.txt".to_string(),
                content: encoded,
            },
        )
        .await
        .expect("perform");
    let requests = server.await.expect("server");
    let body = json_body(&requests[0]);
    let cmd = body["command"].as_str().unwrap().to_string();
    assert!(cmd.contains("base64 -d"), "cmd: {cmd}");
}

#[tokio::test]
async fn checkpoint_posts_singular_path_with_empty_body() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"daemon":{"ckpt_id":"ckpt-77"}}"#.to_string())],
    )
    .await;
    let backend = ChronoVmDesktopBackend::new(test_cfg(&base_url)).expect("backend");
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
        let backend = ChronoVmDesktopBackend::new(test_cfg(&base_url)).expect("backend");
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
    let backend = ChronoVmDesktopBackend::new(test_cfg(&base_url)).expect("backend");
    let forked = backend.fork_desktop("ckpt-42", 2, 2048).await.expect("fork");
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
    let backend = ChronoVmDesktopBackend::new(test_cfg(&base_url)).expect("backend");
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
    let backend = ChronoVmDesktopBackend::new(test_cfg(&base_url)).expect("backend");
    backend.destroy("vm-gone").await.expect("destroy");
    let requests = server.await.expect("server");
    assert_eq!(requests[0].method, "DELETE");
    assert_eq!(requests[0].path, "/edge/v1/sandboxes/vm-gone");
}

#[tokio::test]
async fn destroy_active_clears_cache_and_destroys() {
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-active"}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
        ],
    )
    .await;
    let backend = ChronoVmDesktopBackend::new(test_cfg(&base_url)).expect("backend");
    let id = backend.ensure_sandbox().await.expect("ensure");
    assert_eq!(id, "sbx-active");
    let destroyed = backend.destroy_active().await.expect("destroy_active");
    assert!(destroyed);
    assert!(backend.active_sandbox_id().is_none());
    let requests = server.await.expect("server");
    assert_eq!(requests[0].path, "/edge/v1/sandboxes");
    assert_eq!(requests[1].method, "DELETE");
    assert_eq!(requests[1].path, "/edge/v1/sandboxes/sbx-active");
}

#[tokio::test]
async fn destroy_active_returns_false_when_no_active() {
    // No HTTP requests are sent — mock server with 0 responses.
    let (base_url, _server) = mock_server(0, vec![]).await;
    let backend = ChronoVmDesktopBackend::new(test_cfg(&base_url)).expect("backend");
    let destroyed = backend.destroy_active().await.expect("destroy_active");
    assert!(!destroyed);
}

#[tokio::test]
async fn full_lifecycle_create_exec_checkpoint_fork_sleep_wake_destroy() {
    // 8 requests total:
    // 1. create (create_desktop)
    // 2. exec (perform)
    // 3. checkpoint
    // 4. fork (create with ckpt template)
    // 5. sleep
    // 6. wake
    // 7. destroy (original)
    // 8. destroy (forked)
    let (base_url, server) = mock_server(
        8,
        vec![
            (200, r#"{"vm_id":"sbx-life"}"#.to_string()),
            (
                200,
                r#"{"daemon":{"stdout":"__AD_CVM_EXIT__:0\n","exit_code":0}}"#.to_string(),
            ),
            (200, r#"{"daemon":{"ckpt_id":"ckpt-life"}}"#.to_string()),
            (200, r#"{"vm_id":"sbx-fork"}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
        ],
    )
    .await;
    let backend = ChronoVmDesktopBackend::new(test_cfg(&base_url)).expect("backend");

    // 1. create desktop
    let sandbox_id = backend.create_desktop().await.expect("create");
    assert_eq!(sandbox_id, "sbx-life");

    // 2. perform action
    let out = backend
        .perform(
            &sandbox_id,
            &DesktopAction::RunCommand {
                command: "echo hi".to_string(),
                cwd: None,
            },
        )
        .await
        .expect("perform");
    assert_eq!(out.exit_code, 0);

    // 3. checkpoint
    let ckpt = backend.checkpoint(&sandbox_id).await.expect("checkpoint");
    assert_eq!(ckpt, "ckpt-life");

    // 4. fork
    let forked = backend
        .fork_desktop(&ckpt, 2, 2048)
        .await
        .expect("fork");
    assert_eq!(forked, "sbx-fork");

    // 5-6. sleep + wake
    backend.sleep(&sandbox_id).await.expect("sleep");
    backend.wake(&sandbox_id).await.expect("wake");

    // 7-8. destroy both
    backend.destroy(&sandbox_id).await.expect("destroy");
    backend.destroy(&forked).await.expect("destroy");

    let requests = server.await.expect("server");
    assert_eq!(requests.len(), 8);
}