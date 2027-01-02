// Integration tests: pure helpers + a local TcpListener mock HTTP server
// exercising the full ChronoVM Edge wire contract. No external deps.

use agentos_chronovm_host::client::{
    build_command_with_timeout, build_wrapped_command, extract_checkpoint_id, extract_exit_code,
    render_argv, render_env_prelude, shell_quote, ChronoVmConfig, CreateSandboxRequest,
    CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_EXEC_TIMEOUT_SECS, DEFAULT_MEM_MIB,
    DEFAULT_TEMPLATE, DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
};
use agentos_chronovm_host::error::ChronoVmError;
use agentos_chronovm_host::host::{
    ChronoVmHostExecution, CreateJavascriptContextRequest, CreateWasmContextRequest,
    ExecutionEvent, ExecutionHandleRequest, ExecutionSignal, GuestRuntime, HostExecution,
    KillExecutionRequest, PollExecutionEventRequest, StartExecutionRequest,
    WriteExecutionStdinRequest,
};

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
        template: "base".to_string(),
        vcpus: 2,
        mem_mib: 2048,
    }
}

fn json_body(req: &MockRequest) -> serde_json::Value {
    serde_json::from_str(&req.body).expect("json body")
}

fn host_at(base_url: &str) -> ChronoVmHostExecution {
    ChronoVmHostExecution::new(test_cfg(base_url)).expect("host")
}

fn js_request() -> CreateJavascriptContextRequest {
    CreateJavascriptContextRequest {
        vm_id: "vm-1".to_string(),
        bootstrap_module: Some("agent.js".to_string()),
    }
}

fn start_request(context_id: &str) -> StartExecutionRequest {
    StartExecutionRequest {
        vm_id: "vm-1".to_string(),
        context_id: context_id.to_string(),
        command: vec!["echo".to_string(), "hello".to_string()],
        env: std::collections::HashMap::new(),
        cwd: None,
        timeout_secs: None,
    }
}

const CREATE_OK: &str = r#"{"vm_id":"sbx-abc123"}"#;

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
    assert_eq!(DEFAULT_TEMPLATE, "base");
    assert_eq!(DEFAULT_VCPUS, 2);
    assert_eq!(DEFAULT_MEM_MIB, 2048);
    assert_eq!(DEFAULT_EXEC_TIMEOUT_SECS, 60);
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
fn config_from_lookup_filters_empty() {
    assert_eq!(ChronoVmConfig::from_lookup("DEFINITELY_UNSET_KEY_XYZ"), None);
}

#[test]
fn shell_quote_escapes_single_quotes() {
    assert_eq!(shell_quote("hello"), "'hello'");
    assert_eq!(shell_quote("it's"), r#"'it'\''s'"#);
    assert_eq!(shell_quote(""), "''");
    assert_eq!(shell_quote("a'b"), r#"'a'\''b'"#);
}

#[test]
fn render_env_prelude_quotes_and_sorts() {
    let env = vec![
        ("B".to_string(), "2".to_string()),
        ("A".to_string(), "1".to_string()),
        ("".to_string(), "skip".to_string()),
    ];
    let out = render_env_prelude(&env);
    assert_eq!(out, "export 'A'='1'\nexport 'B'='2'\n");
}

#[test]
fn render_env_prelude_quotes_special_chars() {
    let env = vec![("K".to_string(), "a b'c".to_string())];
    let out = render_env_prelude(&env);
    assert_eq!(out, "export 'K'='a b'\\''c'\n");
}

#[test]
fn render_argv_quotes_every_element() {
    let argv = vec![
        "echo".to_string(),
        "hello world".to_string(),
        "it's".to_string(),
    ];
    assert_eq!(render_argv(&argv), "'echo' 'hello world' 'it'\\''s'");
}

#[test]
fn render_argv_empty_is_noop() {
    assert_eq!(render_argv(&[]), ":");
}

#[test]
fn build_command_with_timeout_orders_timeout_before_cd() {
    let cmd = build_command_with_timeout(Some("/work"), 30);
    assert_eq!(cmd, "timeout 30 cd '/work' && ");

    let cmd = build_command_with_timeout(None, 0);
    assert_eq!(cmd, "");

    let cmd = build_command_with_timeout(Some("/work"), 0);
    assert_eq!(cmd, "cd '/work' && ");

    let cmd = build_command_with_timeout(Some(""), 5);
    assert_eq!(cmd, "timeout 5 ");
}

#[test]
fn build_wrapped_command_includes_sentinel() {
    let wrapped = build_wrapped_command("echo test");
    assert!(wrapped.contains("echo test"));
    assert!(wrapped.contains("__rc=$?;"));
    assert!(wrapped.contains("__AGENTOS_CVM_EXIT__"));
    assert!(wrapped.contains("printf '\\n__AGENTOS_CVM_EXIT__:%s\\n' \"$__rc\""));
    // `%s` must NOT be inside single quotes.
    assert!(wrapped.contains("%s\\n' \"$__rc\""));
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
fn agentos_exit_takes_precedence_over_cmd_done() {
    let raw = "boom\n__AGENTOS_CVM_EXIT__:7\n__CMD_DONE__:0\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(clean, "boom\n");
    assert_eq!(code, 7);
}

#[test]
fn sentinel_prefix_constants_are_correct() {
    assert_eq!(EXIT_SENTINEL_PREFIX, "__AGENTOS_CVM_EXIT__:");
    assert_eq!(CMD_DONE_PREFIX, "__CMD_DONE__:");
}

#[test]
fn create_request_serializes_correct_fields() {
    let req = CreateSandboxRequest {
        template: "base".to_string(),
        vcpus: 2,
        mem_mib: 2048,
    };
    let value = serde_json::to_value(&req).expect("serialize");
    assert_eq!(value["template"], "base");
    assert_eq!(value["vcpus"], 2);
    assert_eq!(value["mem_mib"], 2048);
    assert!(value.get("vcpu").is_none());
    assert!(value.get("memory_mb").is_none());
}

#[test]
fn checkpoint_id_extraction_prefers_daemon() {
    let resp: serde_json::Value =
        serde_json::from_str(r#"{"daemon":{"ckpt_id":"ckpt-1"}}"#).expect("json");
    assert_eq!(extract_checkpoint_id(&resp).as_deref(), Some("ckpt-1"));

    let resp: serde_json::Value =
        serde_json::from_str(r#"{"ckpt_id":"ckpt-top"}"#).expect("json");
    assert_eq!(extract_checkpoint_id(&resp).as_deref(), Some("ckpt-top"));

    let resp: serde_json::Value =
        serde_json::from_str(r#"{"daemon":{"other":"x"},"id":"ckpt-fallback"}"#).expect("json");
    assert_eq!(extract_checkpoint_id(&resp).as_deref(), Some("ckpt-fallback"));

    let resp: serde_json::Value = serde_json::from_str(r#"{"nope":true}"#).expect("json");
    assert_eq!(extract_checkpoint_id(&resp), None);
}

#[test]
fn signal_signums_match_posix() {
    assert_eq!(ExecutionSignal::Terminate.signum(), 15);
    assert_eq!(ExecutionSignal::Interrupt.signum(), 2);
    assert_eq!(ExecutionSignal::Kill.signum(), 9);
}

#[test]
fn base64_roundtrip_lenient() {
    let bytes = b"hello chronovm\n\x00\xff";
    let enc = agentos_chronovm_host::client::encode_base64(bytes);
    let dec = agentos_chronovm_host::client::decode_base64_lenient(&enc).expect("decode");
    assert_eq!(dec, bytes);

    // Wrapped base64 (Linux wraps at 76 cols) decodes identically.
    let wrapped = format!("{}\n{}", &enc[..8], &enc[8..]);
    let dec = agentos_chronovm_host::client::decode_base64_lenient(&wrapped).expect("decode");
    assert_eq!(dec, bytes);

    assert_eq!(
        agentos_chronovm_host::client::decode_base64_lenient(""),
        Some(Vec::new())
    );
    assert_eq!(agentos_chronovm_host::client::decode_base64_lenient("!!!"), None);
}

#[test]
fn error_display_messages() {
    let e = ChronoVmError::MissingApiKey;
    assert!(e.to_string().contains("CHRONOVM_API_KEY"));
    let e = ChronoVmError::Remote {
        operation: "exec",
        message: "HTTP 500".to_string(),
    };
    assert_eq!(e.to_string(), "ChronoVM exec failed: HTTP 500");
    let e = ChronoVmError::UnknownId {
        operation: "poll",
        kind: "execution",
        id: "exec-9".to_string(),
    };
    assert!(e.to_string().contains("exec-9"));
    let e = ChronoVmError::StdinClosed {
        execution_id: "exec-1".to_string(),
    };
    assert!(e.to_string().contains("exec-1"));
}

// =====================================================================
// Sandbox ID resolution (wire rule #1)
// =====================================================================

#[test]
fn sandbox_id_resolution_top_level_wins() {
    let resp: agentos_chronovm_host::client::CreateSandboxResponse = serde_json::from_str(
        r#"{"vm_id":"sbx-top","sandbox_id":"sbx-second","id":"sbx-third","daemon":{"vm_id":"sbx-daemon"}}"#,
    )
    .expect("deserialize");
    assert_eq!(resp.resolved_sandbox_id().as_deref(), Some("sbx-top"));

    let resp: agentos_chronovm_host::client::CreateSandboxResponse =
        serde_json::from_str(r#"{"sandbox_id":"sbx-second"}"#).expect("deserialize");
    assert_eq!(resp.resolved_sandbox_id().as_deref(), Some("sbx-second"));

    let resp: agentos_chronovm_host::client::CreateSandboxResponse =
        serde_json::from_str(r#"{"id":"sbx-third"}"#).expect("deserialize");
    assert_eq!(resp.resolved_sandbox_id().as_deref(), Some("sbx-third"));

    let resp: agentos_chronovm_host::client::CreateSandboxResponse =
        serde_json::from_str(r#"{"daemon":{"vm_id":"sbx-daemon"}}"#).expect("deserialize");
    assert_eq!(resp.resolved_sandbox_id().as_deref(), Some("sbx-daemon"));

    let resp: agentos_chronovm_host::client::CreateSandboxResponse =
        serde_json::from_str(r#"{"daemon":{"sandbox_id":"sbx-dsb"}}"#).expect("deserialize");
    assert_eq!(resp.resolved_sandbox_id().as_deref(), Some("sbx-dsb"));

    let resp: agentos_chronovm_host::client::CreateSandboxResponse =
        serde_json::from_str(r#"{"vm_id":""}"#).expect("deserialize");
    assert_eq!(resp.resolved_sandbox_id(), None);
}

// =====================================================================
// Mock-server lifecycle tests (each asserts exact request counts)
// =====================================================================

#[tokio::test]
async fn create_javascript_context_posts_create_request() {
    let (base_url, server) = mock_server(1, vec![(200, CREATE_OK.to_string())]).await;
    let host = host_at(&base_url);

    let handle = host
        .create_javascript_context(js_request())
        .await
        .expect("create context");
    assert_eq!(handle.context_id, "sbx-abc123");
    assert_eq!(handle.runtime, GuestRuntime::JavaScript);
    assert_eq!(host.context_count().await, 1);

    let reqs = server.await.expect("join");
    assert_eq!(reqs.len(), 1, "exactly one HTTP request");
    assert_eq!(reqs[0].method, "POST");
    assert_eq!(reqs[0].path, "/edge/v1/sandboxes");
    assert_eq!(reqs[0].authorization, "Bearer cvm_test_key");
    let body = json_body(&reqs[0]);
    assert_eq!(body["template"], "base");
    assert_eq!(body["vcpus"], 2);
    assert_eq!(body["mem_mib"], 2048);
}

#[tokio::test]
async fn create_wasm_context_registers_webassembly_runtime() {
    let (base_url, server) = mock_server(1, vec![(200, CREATE_OK.to_string())]).await;
    let host = host_at(&base_url);

    let handle = host
        .create_wasm_context(CreateWasmContextRequest {
            vm_id: "vm-1".to_string(),
            module_path: None,
        })
        .await
        .expect("create wasm context");
    assert_eq!(handle.runtime, GuestRuntime::WebAssembly);

    let reqs = server.await.expect("join");
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].path, "/edge/v1/sandboxes");
}

#[tokio::test]
async fn create_context_missing_id_is_decode_error() {
    let (base_url, server) = mock_server(1, vec![(200, r#"{"nope":1}"#.to_string())]).await;
    let host = host_at(&base_url);

    let err = host
        .create_javascript_context(js_request())
        .await
        .expect_err("missing id");
    assert!(matches!(err, ChronoVmError::Decode { .. }));

    server.await.expect("join");
}

#[tokio::test]
async fn start_execution_wraps_command_and_emits_events() {
    let exec_body = r#"{"stdout":"hello\n__AGENTOS_CVM_EXIT__:0\n","stderr":"","exit_code":0}"#;
    let (base_url, server) = mock_server(2, vec![
        (200, CREATE_OK.to_string()),
        (200, exec_body.to_string()),
    ])
    .await;
    let host = host_at(&base_url);

    let handle = host
        .create_javascript_context(js_request())
        .await
        .expect("create");
    let started = host
        .start_execution(start_request(&handle.context_id))
        .await
        .expect("start");
    assert!(started.execution_id.starts_with("exec-"));

    // Drain events: stdout chunk then terminal Exited(0).
    let poll = PollExecutionEventRequest {
        vm_id: "vm-1".to_string(),
        execution_id: started.execution_id.clone(),
    };
    let mut stdout_seen = false;
    let mut exit_seen = false;
    for _ in 0..4 {
        match host.poll_execution_event(poll.clone()).await.expect("poll") {
            Some(ExecutionEvent::Stdout(s)) => {
                assert!(s.contains("hello"));
                assert!(!s.contains("__AGENTOS_CVM_EXIT__"), "sentinel stripped");
                stdout_seen = true;
            }
            Some(ExecutionEvent::Exited { exit_code }) => {
                assert_eq!(exit_code, 0);
                exit_seen = true;
            }
            _ => {}
        }
        if stdout_seen && exit_seen {
            break;
        }
    }
    assert!(stdout_seen, "stdout event observed");
    assert!(exit_seen, "terminal exit event observed");

    // After the terminal event, poll returns None forever.
    assert!(host
        .poll_execution_event(poll.clone())
        .await
        .expect("poll after")
        .is_none());

    let reqs = server.await.expect("join");
    assert_eq!(reqs.len(), 2, "create + exec, nothing more");
    assert_eq!(reqs[0].path, "/edge/v1/sandboxes");
    assert_eq!(reqs[1].method, "POST");
    assert_eq!(reqs[1].path, "/edge/v1/sandboxes/sbx-abc123/exec");
    let body = json_body(&reqs[1]);
    let command = body["command"].as_str().expect("command field");
    // Wire rule #3: field is `command`, sentinel uses %s with "$__rc"
    // outside single quotes.
    assert!(command.contains("__AGENTOS_CVM_EXIT__:%s\\n' \"$__rc\""));
    assert!(command.contains("'echo' 'hello'"));
}

#[tokio::test]
async fn start_execution_renders_env_cwd_timeout() {
    let exec_body = r#"{"stdout":"","stderr":"","exit_code":0}"#;
    let (base_url, server) = mock_server(2, vec![
        (200, CREATE_OK.to_string()),
        (200, exec_body.to_string()),
    ])
    .await;
    let host = host_at(&base_url);

    let handle = host
        .create_javascript_context(js_request())
        .await
        .expect("create");
    let mut req = start_request(&handle.context_id);
    req.env = [("FOO".to_string(), "bar".to_string())].into_iter().collect();
    req.cwd = Some("/work dir".to_string());
    req.timeout_secs = Some(30);
    req.command = vec!["run".to_string()];
    host.start_execution(req).await.expect("start");

    let reqs = server.await.expect("join");
    let body = json_body(&reqs[1]);
    let command = body["command"].as_str().expect("command");
    // env prelude
    assert!(command.contains("export 'FOO'='bar'"));
    // timeout BEFORE cd (wire rule #3)
    let timeout_pos = command.find("timeout 30").expect("timeout");
    let cd_pos = command.find("cd '/work dir'").expect("cd");
    assert!(timeout_pos < cd_pos, "timeout before cd");
    assert!(command.contains("timeout 30 cd '/work dir' && 'run'"));
}

#[tokio::test]
async fn start_execution_unknown_context_errors() {
    let (base_url, _server) = mock_server(0, vec![]).await;
    let host = host_at(&base_url);

    let err = host
        .start_execution(start_request("sbx-nope"))
        .await
        .expect_err("unknown context");
    assert!(matches!(err, ChronoVmError::UnknownId { kind: "context", .. }));
}

#[tokio::test]
async fn write_stdin_unknown_execution_errors() {
    let (base_url, _server) = mock_server(0, vec![]).await;
    let host = host_at(&base_url);

    let err = host
        .write_stdin(WriteExecutionStdinRequest {
            vm_id: "vm-1".to_string(),
            execution_id: "exec-nope".to_string(),
            chunk: b"data".to_vec(),
        })
        .await
        .expect_err("unknown execution");
    assert!(matches!(err, ChronoVmError::UnknownId { kind: "execution", .. }));
}

#[tokio::test]
async fn close_stdin_unknown_execution_errors() {
    let (base_url, _server) = mock_server(0, vec![]).await;
    let host = host_at(&base_url);

    let err = host
        .close_stdin(ExecutionHandleRequest {
            vm_id: "vm-1".to_string(),
            execution_id: "exec-nope".to_string(),
        })
        .await
        .expect_err("unknown execution");
    assert!(matches!(err, ChronoVmError::UnknownId { .. }));
}

#[tokio::test]
async fn kill_execution_unknown_errors() {
    let (base_url, _server) = mock_server(0, vec![]).await;
    let host = host_at(&base_url);

    let err = host
        .kill_execution(KillExecutionRequest {
            vm_id: "vm-1".to_string(),
            execution_id: "exec-nope".to_string(),
            signal: ExecutionSignal::Kill,
        })
        .await
        .expect_err("unknown execution");
    assert!(matches!(err, ChronoVmError::UnknownId { .. }));
}

#[tokio::test]
async fn poll_execution_unknown_errors() {
    let (base_url, _server) = mock_server(0, vec![]).await;
    let host = host_at(&base_url);

    let err = host
        .poll_execution_event(PollExecutionEventRequest {
            vm_id: "vm-1".to_string(),
            execution_id: "exec-nope".to_string(),
        })
        .await
        .expect_err("unknown execution");
    assert!(matches!(err, ChronoVmError::UnknownId { .. }));
}

#[tokio::test]
async fn kill_turns_terminal_event_into_killed() {
    let exec_body = r#"{"stdout":"","stderr":"","exit_code":137}"#;
    let (base_url, server) = mock_server(2, vec![
        (200, CREATE_OK.to_string()),
        (200, exec_body.to_string()),
    ])
    .await;
    let host = host_at(&base_url);

    let handle = host
        .create_javascript_context(js_request())
        .await
        .expect("create");
    let started = host
        .start_execution(start_request(&handle.context_id))
        .await
        .expect("start");

    host.kill_execution(KillExecutionRequest {
        vm_id: "vm-1".to_string(),
        execution_id: started.execution_id.clone(),
        signal: ExecutionSignal::Kill,
    })
    .await
    .expect("kill");

    let poll = PollExecutionEventRequest {
        vm_id: "vm-1".to_string(),
        execution_id: started.execution_id.clone(),
    };
    let mut saw_killed = false;
    for _ in 0..4 {
        if let Some(ExecutionEvent::Killed { signal }) =
            host.poll_execution_event(poll.clone()).await.expect("poll")
        {
            assert_eq!(signal, 9);
            saw_killed = true;
            break;
        }
    }
    assert!(saw_killed, "kill translated the terminal event");

    server.await.expect("join");
}

#[tokio::test]
async fn write_stdin_after_close_is_error() {
    let exec_body = r#"{"stdout":"","stderr":"","exit_code":0}"#;
    let (base_url, server) = mock_server(2, vec![
        (200, CREATE_OK.to_string()),
        (200, exec_body.to_string()),
    ])
    .await;
    let host = host_at(&base_url);

    let handle = host
        .create_javascript_context(js_request())
        .await
        .expect("create");
    let started = host
        .start_execution(start_request(&handle.context_id))
        .await
        .expect("start");

    host.write_stdin(WriteExecutionStdinRequest {
        vm_id: "vm-1".to_string(),
        execution_id: started.execution_id.clone(),
        chunk: b"hi".to_vec(),
    })
    .await
    .expect("write");

    host.close_stdin(ExecutionHandleRequest {
        vm_id: "vm-1".to_string(),
        execution_id: started.execution_id.clone(),
    })
    .await
    .expect("close");

    let err = host
        .write_stdin(WriteExecutionStdinRequest {
            vm_id: "vm-1".to_string(),
            execution_id: started.execution_id.clone(),
            chunk: b"hi".to_vec(),
        })
        .await
        .expect_err("closed stdin");
    assert!(matches!(err, ChronoVmError::StdinClosed { .. }));

    server.await.expect("join");
}

#[tokio::test]
async fn checkpoint_context_posts_singular_path() {
    let ckpt_body = r#"{"daemon":{"ckpt_id":"ckpt-77"}}"#;
    let (base_url, server) = mock_server(2, vec![
        (200, CREATE_OK.to_string()),
        (200, ckpt_body.to_string()),
    ])
    .await;
    let host = host_at(&base_url);

    let handle = host
        .create_javascript_context(js_request())
        .await
        .expect("create");
    let ckpt = host.checkpoint_context(&handle.context_id).await.expect("checkpoint");
    assert_eq!(ckpt, "ckpt-77");

    let reqs = server.await.expect("join");
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[1].method, "POST");
    assert_eq!(reqs[1].path, "/edge/v1/sandboxes/sbx-abc123/checkpoint");
    // Wire rule #5: SINGULAR path, body `{}`.
    assert_eq!(json_body(&reqs[1]), serde_json::json!({}));
}

#[tokio::test]
async fn checkpoint_missing_id_is_decode_error() {
    let (base_url, server) = mock_server(2, vec![
        (200, CREATE_OK.to_string()),
        (200, r#"{"nope":true}"#.to_string()),
    ])
    .await;
    let host = host_at(&base_url);

    let handle = host
        .create_javascript_context(js_request())
        .await
        .expect("create");
    let err = host
        .checkpoint_context(&handle.context_id)
        .await
        .expect_err("missing ckpt id");
    assert!(matches!(err, ChronoVmError::Decode { .. }));

    server.await.expect("join");
}

#[tokio::test]
async fn fork_context_passes_ckpt_as_template() {
    let (base_url, server) = mock_server(3, vec![
        (200, CREATE_OK.to_string()),
        (200, r#"{"daemon":{"ckpt_id":"ckpt-77"}}"#.to_string()),
        (200, r#"{"vm_id":"sbx-forked"}"#.to_string()),
    ])
    .await;
    let host = host_at(&base_url);

    let handle = host
        .create_javascript_context(js_request())
        .await
        .expect("create");
    let ckpt = host
        .checkpoint_context(&handle.context_id)
        .await
        .expect("checkpoint");
    assert_eq!(ckpt, "ckpt-77");

    let forked = host
        .fork_context(&ckpt, GuestRuntime::JavaScript)
        .await
        .expect("fork");
    assert_eq!(forked.context_id, "sbx-forked");

    let reqs = server.await.expect("join");
    assert_eq!(reqs.len(), 3, "create + checkpoint + fork");
    assert_eq!(reqs[2].path, "/edge/v1/sandboxes");
    let body = json_body(&reqs[2]);
    assert_eq!(body["template"], "ckpt-77");
    assert_eq!(body["vcpus"], 2);
    assert_eq!(body["mem_mib"], 2048);
}

#[tokio::test]
async fn sleep_and_wake_post_empty_bodies() {
    let (base_url, server) = mock_server(3, vec![
        (200, CREATE_OK.to_string()),
        (200, r#"{"ok":true}"#.to_string()),
        (200, r#"{"ok":true}"#.to_string()),
    ])
    .await;
    let host = host_at(&base_url);

    let handle = host
        .create_javascript_context(js_request())
        .await
        .expect("create");
    host.sleep_context(&handle.context_id).await.expect("sleep");
    host.wake_context(&handle.context_id).await.expect("wake");

    let reqs = server.await.expect("join");
    assert_eq!(reqs.len(), 3);
    assert_eq!(reqs[1].path, "/edge/v1/sandboxes/sbx-abc123/sleep");
    assert_eq!(reqs[2].path, "/edge/v1/sandboxes/sbx-abc123/wake");
    assert_eq!(json_body(&reqs[1]), serde_json::json!({}));
    assert_eq!(json_body(&reqs[2]), serde_json::json!({}));
}

#[tokio::test]
async fn destroy_context_deletes_and_forgets() {
    let (base_url, server) = mock_server(2, vec![
        (200, CREATE_OK.to_string()),
        (200, r#"{"ok":true}"#.to_string()),
    ])
    .await;
    let host = host_at(&base_url);

    let handle = host
        .create_javascript_context(js_request())
        .await
        .expect("create");
    host.destroy_context(&handle.context_id).await.expect("destroy");
    assert_eq!(host.context_count().await, 0);

    // Destroying again errors as unknown (already forgotten).
    let err = host
        .destroy_context(&handle.context_id)
        .await
        .expect_err("double destroy");
    assert!(matches!(err, ChronoVmError::UnknownId { .. }));

    let reqs = server.await.expect("join");
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[1].method, "DELETE");
    assert_eq!(reqs[1].path, "/edge/v1/sandboxes/sbx-abc123");
}

#[tokio::test]
async fn destroy_treats_404_as_idempotent_ok() {
    let (base_url, server) = mock_server(2, vec![
        (200, CREATE_OK.to_string()),
        (404, r#"{"error":"not found"}"#.to_string()),
    ])
    .await;
    let host = host_at(&base_url);

    let handle = host
        .create_javascript_context(js_request())
        .await
        .expect("create");
    host.destroy_context(&handle.context_id).await.expect("destroy 404");
    assert_eq!(host.context_count().await, 0);

    server.await.expect("join");
}

#[tokio::test]
async fn remote_error_propagates_status_and_text() {
    let (base_url, server) = mock_server(1, vec![(500, r#"{"error":"boom"}"#.to_string())]).await;
    let host = host_at(&base_url);

    let err = host
        .create_javascript_context(js_request())
        .await
        .expect_err("500");
    match err {
        ChronoVmError::Remote { operation, message } => {
            assert_eq!(operation, "create sandbox");
            assert!(message.contains("HTTP 500"), "{message}");
        }
        other => panic!("wrong error: {other:?}"),
    }

    server.await.expect("join");
}

#[tokio::test]
async fn checkpoint_unknown_context_errors_without_http() {
    let (base_url, _server) = mock_server(0, vec![]).await;
    let host = host_at(&base_url);

    let err = host
        .checkpoint_context("sbx-nope")
        .await
        .expect_err("unknown context");
    assert!(matches!(err, ChronoVmError::UnknownId { kind: "context", .. }));
}

#[tokio::test]
async fn sleep_unknown_context_errors_without_http() {
    let (base_url, _server) = mock_server(0, vec![]).await;
    let host = host_at(&base_url);

    let err = host.sleep_context("sbx-nope").await.expect_err("unknown");
    assert!(matches!(err, ChronoVmError::UnknownId { .. }));
}

#[tokio::test]
async fn wake_unknown_context_errors_without_http() {
    let (base_url, _server) = mock_server(0, vec![]).await;
    let host = host_at(&base_url);

    let err = host.wake_context("sbx-nope").await.expect_err("unknown");
    assert!(matches!(err, ChronoVmError::UnknownId { .. }));
}

#[tokio::test]
async fn exec_prefers_daemon_clean_stdout() {
    let exec_body = r#"{"stdout":"raw\n__AGENTOS_CVM_EXIT__:3\n","daemon":{"clean_stdout":"clean\n__AGENTOS_CVM_EXIT__:3\n","exit_code":0}}"#;
    let (base_url, server) = mock_server(2, vec![
        (200, CREATE_OK.to_string()),
        (200, exec_body.to_string()),
    ])
    .await;
    let host = host_at(&base_url);

    let handle = host
        .create_javascript_context(js_request())
        .await
        .expect("create");
    let started = host
        .start_execution(start_request(&handle.context_id))
        .await
        .expect("start");

    let poll = PollExecutionEventRequest {
        vm_id: "vm-1".to_string(),
        execution_id: started.execution_id.clone(),
    };
    let mut code = None;
    for _ in 0..4 {
        if let Some(ExecutionEvent::Exited { exit_code }) =
            host.poll_execution_event(poll.clone()).await.expect("poll")
        {
            code = Some(exit_code);
            break;
        }
    }
    assert_eq!(code, Some(3), "sentinel exit code wins over daemon field");

    server.await.expect("join");
}

#[tokio::test]
async fn exit_code_falls_back_to_daemon_field() {
    let exec_body = r#"{"stdout":"no sentinel here","daemon":{"exit_code":42}}"#;
    let (base_url, server) = mock_server(2, vec![
        (200, CREATE_OK.to_string()),
        (200, exec_body.to_string()),
    ])
    .await;
    let host = host_at(&base_url);

    let handle = host
        .create_javascript_context(js_request())
        .await
        .expect("create");
    let started = host
        .start_execution(start_request(&handle.context_id))
        .await
        .expect("start");

    let poll = PollExecutionEventRequest {
        vm_id: "vm-1".to_string(),
        execution_id: started.execution_id.clone(),
    };
    let mut code = None;
    for _ in 0..4 {
        if let Some(ExecutionEvent::Exited { exit_code }) =
            host.poll_execution_event(poll.clone()).await.expect("poll")
        {
            code = Some(exit_code);
            break;
        }
    }
    assert_eq!(code, Some(42));

    server.await.expect("join");
}

#[tokio::test]
async fn stderr_chunk_is_delivered() {
    let exec_body = r#"{"stdout":"","stderr":"oops\n","exit_code":1}"#;
    let (base_url, server) = mock_server(2, vec![
        (200, CREATE_OK.to_string()),
        (200, exec_body.to_string()),
    ])
    .await;
    let host = host_at(&base_url);

    let handle = host
        .create_javascript_context(js_request())
        .await
        .expect("create");
    let started = host
        .start_execution(start_request(&handle.context_id))
        .await
        .expect("start");

    let poll = PollExecutionEventRequest {
        vm_id: "vm-1".to_string(),
        execution_id: started.execution_id.clone(),
    };
    let mut saw_stderr = false;
    for _ in 0..4 {
        match host.poll_execution_event(poll.clone()).await.expect("poll") {
            Some(ExecutionEvent::Stderr(s)) => {
                assert_eq!(s, "oops\n");
                saw_stderr = true;
            }
            Some(ExecutionEvent::Exited { .. }) => break,
            _ => {}
        }
    }
    assert!(saw_stderr, "stderr event observed");

    server.await.expect("join");
}

#[tokio::test]
async fn host_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<ChronoVmHostExecution>();
    assert_send_sync::<agentos_chronovm_host::host::GuestContextHandle>();
}

#[tokio::test]
async fn exec_failure_surfaces_as_exit_127() {
    let (base_url, server) = mock_server(2, vec![
        (200, CREATE_OK.to_string()),
        (500, r#"{"error":"guest down"}"#.to_string()),
    ])
    .await;
    let host = host_at(&base_url);

    let handle = host
        .create_javascript_context(js_request())
        .await
        .expect("create");
    let started = host
        .start_execution(start_request(&handle.context_id))
        .await
        .expect("start");

    let poll = PollExecutionEventRequest {
        vm_id: "vm-1".to_string(),
        execution_id: started.execution_id.clone(),
    };
    let mut code = None;
    for _ in 0..4 {
        if let Some(ExecutionEvent::Exited { exit_code }) =
            host.poll_execution_event(poll.clone()).await.expect("poll")
        {
            code = Some(exit_code);
            break;
        }
    }
    assert_eq!(code, Some(127), "failed exec maps to 127");

    server.await.expect("join");
}