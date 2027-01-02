// Integration tests: pure helpers + a local TcpListener mock HTTP server
// exercising the full ChronoVM Edge wire contract through the `SandboxOps`
// trait and `SandboxHandle`. No external deps.

use microsandbox_chronovm_backend::backend::{SandboxHandle, SandboxOps, DEFAULT_STOP_TIMEOUT};
use microsandbox_chronovm_backend::client::{
    build_command_with_timeout, build_read_file_script, build_wrapped_command,
    build_write_file_script, decode_base64_lenient, encode_base64, extract_exit_code, shell_quote,
    ChronoVmConfig, CreateSandboxRequest, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE,
    DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
};
use microsandbox_chronovm_backend::error::Error;
use microsandbox_chronovm_backend::types::{
    ExecOutput, SandboxConfig, SandboxIdentity, SandboxRecord, SandboxStatus,
};
use microsandbox_chronovm_backend::ChronoVmSandboxOps;
use std::collections::HashMap;
use std::time::Duration;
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
        template: DEFAULT_TEMPLATE.to_string(),
        vcpus: DEFAULT_VCPUS,
        mem_mib: DEFAULT_MEM_MIB,
    }
}

fn json_body(req: &MockRequest) -> serde_json::Value {
    serde_json::from_str(&req.body).expect("json body")
}

fn ok_exec(stdout: &str) -> (u16, String) {
    (
        200,
        format!(r#"{{"daemon":{{"stdout":"{stdout}\n__MSB_CVM_EXIT__:0\n","exit_code":0}}}}"#),
    )
}

fn base_config(name: &str) -> SandboxConfig {
    SandboxConfig {
        name: name.to_string(),
        ..Default::default()
    }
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
    assert_eq!(DEFAULT_TEMPLATE, "base");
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
fn msb_exit_takes_precedence_over_cmd_done() {
    let raw = "boom\n__MSB_CVM_EXIT__:7\n__CMD_DONE__:0\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(clean, "boom\n");
    assert_eq!(code, 7);
}

#[test]
fn sentinel_prefix_constant_is_msb_cvm_exit() {
    assert_eq!(EXIT_SENTINEL_PREFIX, "__MSB_CVM_EXIT__:");
}

#[test]
fn wrapped_command_uses_percent_s_not_literal_var() {
    let wrapped = build_wrapped_command("echo hi");
    // The printf format MUST use %s (shell interpolates), never the raw
    // variable inside single quotes.
    assert!(wrapped.contains("__MSB_CVM_EXIT__:%s"), "wrapped: {wrapped}");
    assert!(wrapped.contains(r#""$__rc""#), "wrapped: {wrapped}");
    assert!(wrapped.contains("echo hi"), "wrapped: {wrapped}");
}

#[test]
fn base64_round_trip_handles_tabs_and_non_ascii() {
    let payload = "tab\there\tnon-ascii: \u{e9}\u{4e2d}\u{1f600}\n".as_bytes().to_vec();
    let encoded = encode_base64(&payload);
    let decoded = decode_base64_lenient(&encoded).expect("decode");
    assert_eq!(decoded, payload);

    // Lenient decoding tolerates embedded newlines (Linux base64 wraps at 76).
    let wrapped = format!("{encoded}\n\n  \n");
    assert_eq!(decode_base64_lenient(&wrapped).expect("decode wrapped"), payload);

    // Empty payload decodes to empty bytes.
    assert_eq!(decode_base64_lenient("").expect("empty"), Vec::<u8>::new());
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
fn write_file_script_mkdirs_and_decodes() {
    let script = build_write_file_script("/work/a.txt", "aGVsbG8=");
    assert!(script.contains("mkdir -p"), "script: {script}");
    assert!(script.contains("dirname"), "script: {script}");
    assert!(script.contains("base64 -d"), "script: {script}");
    assert!(script.contains("'aGVsbG8='"), "script: {script}");
    assert!(script.contains("'/work/a.txt'"), "script: {script}");
}

#[test]
fn read_file_script_quotes_path() {
    let script = build_read_file_script("/work/a b.txt");
    assert_eq!(script, "base64 '/work/a b.txt'");
}

#[test]
fn command_with_timeout_puts_timeout_before_cd() {
    let cmd = build_command_with_timeout("ls", Some("/work"), Some(30));
    // `timeout` MUST come BEFORE `cd`.
    assert!(cmd.starts_with("timeout 30 "), "cmd: {cmd}");
    assert!(cmd.contains("cd '/work' && ls"), "cmd: {cmd}");

    // No timeout, with cwd.
    let cmd2 = build_command_with_timeout("ls", Some("/work"), None);
    assert!(!cmd2.contains("timeout"), "cmd2: {cmd2}");
    assert!(cmd2.contains("cd '/work' && ls"), "cmd2: {cmd2}");

    // No cwd.
    let cmd3 = build_command_with_timeout("ls", None, Some(5));
    assert!(cmd3.starts_with("timeout 5 "), "cmd3: {cmd3}");
    assert!(!cmd3.contains("cd "), "cmd3: {cmd3}");
}

#[test]
fn sandbox_status_display_round_trip() {
    assert_eq!(SandboxStatus::Created.to_string(), "created");
    assert_eq!(SandboxStatus::Running.to_string(), "running");
    assert_eq!(SandboxStatus::Sleeping.to_string(), "sleeping");
    assert_eq!(SandboxStatus::Stopped.to_string(), "stopped");
}

#[test]
fn sandbox_config_resolved_template_prefers_template() {
    let both = SandboxConfig {
        image: Some("img".to_string()),
        template: Some("tmpl".to_string()),
        ..Default::default()
    };
    assert_eq!(both.resolved_template(), Some("tmpl"));

    let image_only = SandboxConfig {
        image: Some("img".to_string()),
        ..Default::default()
    };
    assert_eq!(image_only.resolved_template(), Some("img"));

    let none = SandboxConfig::default();
    assert_eq!(none.resolved_template(), None);
}

#[test]
fn exec_output_fields() {
    let r = ExecOutput {
        stdout: "out".to_string(),
        stderr: "err".to_string(),
        exit_code: 3,
    };
    assert_eq!(r.stdout, "out");
    assert_eq!(r.stderr, "err");
    assert_eq!(r.exit_code, 3);
}

#[test]
fn default_stop_timeout_is_ten_seconds() {
    assert_eq!(DEFAULT_STOP_TIMEOUT, Duration::from_secs(10));
}

#[test]
fn sandbox_ops_trait_is_object_safe_and_send_sync() {
    fn _assert<T: SandboxOps>() {}
    _assert::<ChronoVmSandboxOps>();
    fn _assert_obj(_: &dyn SandboxOps) {}
}

#[test]
fn sandbox_handle_is_send_sync() {
    fn _assert<T: Send + Sync>() {}
    _assert::<SandboxHandle>();
    _assert::<ChronoVmSandboxOps>();
}

#[test]
fn sandbox_record_fields() {
    let rec = SandboxRecord {
        name: "sbx".to_string(),
        sandbox_id: "vm-1".to_string(),
        status: SandboxStatus::Running,
        template: Some("base".to_string()),
    };
    assert_eq!(rec.name, "sbx");
    assert_eq!(rec.sandbox_id, "vm-1");
    assert_eq!(rec.status, SandboxStatus::Running);
    assert_eq!(rec.template.as_deref(), Some("base"));
}

#[test]
fn sandbox_identity_sandbox_id_variant() {
    let id = SandboxIdentity::SandboxId("vm-42".to_string());
    assert_eq!(id, SandboxIdentity::SandboxId("vm-42".to_string()));
    assert_ne!(id, SandboxIdentity::SandboxId("vm-43".to_string()));
}

// =====================================================================
// Mock HTTP server tests (wire contracts)
// =====================================================================

#[tokio::test]
async fn create_posts_correct_body_and_reads_top_level_vm_id() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"vm_id":"sbx-001"}"#.to_string())],
    )
    .await;
    let ops = ChronoVmSandboxOps::new(test_cfg(&base_url)).expect("ops");
    let handle = ops
        .create(base_config("sbx-001"), true)
        .await
        .expect("create");
    assert_eq!(handle.sandbox_id(), "sbx-001");
    assert_eq!(handle.name(), "sbx-001");
    let requests = server.await.expect("server");
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].path, "/edge/v1/sandboxes");
    assert_eq!(requests[0].authorization, "Bearer cvm_test_key");
    let body = json_body(&requests[0]);
    assert_eq!(body["template"], "base");
    assert_eq!(body["vcpus"], 2);
    assert_eq!(body["mem_mib"], 2048);
}

#[tokio::test]
async fn create_with_start_false_records_created_status() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"vm_id":"sbx-stopped"}"#.to_string())],
    )
    .await;
    let ops = ChronoVmSandboxOps::new(test_cfg(&base_url)).expect("ops");
    let handle = ops
        .create(base_config("sbx-stopped"), false)
        .await
        .expect("create");
    assert_eq!(handle.status(), SandboxStatus::Created);
    let rec = ops.get("sbx-stopped").await.expect("get");
    assert_eq!(rec.status, SandboxStatus::Created);
    server.await.expect("server");
}

#[tokio::test]
async fn create_falls_back_to_sandbox_id_field() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"sandbox_id":"sbx-alt"}"#.to_string())],
    )
    .await;
    let ops = ChronoVmSandboxOps::new(test_cfg(&base_url)).expect("ops");
    let handle = ops.create(base_config("x"), true).await.expect("create");
    assert_eq!(handle.sandbox_id(), "sbx-alt");
    server.await.unwrap();
}

#[tokio::test]
async fn top_level_vm_id_wins_over_daemon_vm_id() {
    // Both present: top-level MUST win (daemon.vm_id is tenant-prefixed).
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            r#"{"vm_id":"sbx-public","daemon":{"vm_id":"vm-tenant-prefixed"}}"#.to_string(),
        )],
    )
    .await;
    let ops = ChronoVmSandboxOps::new(test_cfg(&base_url)).expect("ops");
    let handle = ops.create(base_config("x"), true).await.expect("create");
    assert_eq!(handle.sandbox_id(), "sbx-public");
    server.await.unwrap();
}

#[tokio::test]
async fn create_missing_id_returns_decode_error() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"ok":true}"#.to_string())],
    )
    .await;
    let ops = ChronoVmSandboxOps::new(test_cfg(&base_url)).expect("ops");
    match ops.create(base_config("x"), true).await {
        Err(e) => assert!(e.to_string().contains("response"), "err: {e}"),
        Ok(_) => panic!("expected decode error"),
    }
    server.await.unwrap();
}

#[tokio::test]
async fn create_detached_boots_sandbox() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"vm_id":"sbx-detached"}"#.to_string())],
    )
    .await;
    let ops = ChronoVmSandboxOps::new(test_cfg(&base_url)).expect("ops");
    let handle = ops
        .create_detached(base_config("sbx-detached"))
        .await
        .expect("create_detached");
    assert_eq!(handle.status(), SandboxStatus::Running);
    server.await.unwrap();
}

#[tokio::test]
async fn start_wakes_stopped_sandbox() {
    // 2 requests: create (stopped) + start (wake).
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-start"}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
        ],
    )
    .await;
    let ops = ChronoVmSandboxOps::new(test_cfg(&base_url)).expect("ops");
    ops.create(base_config("sbx-start"), false)
        .await
        .expect("create");
    let handle = ops.start("sbx-start").await.expect("start");
    assert_eq!(handle.status(), SandboxStatus::Running);
    let requests = server.await.expect("server");
    assert_eq!(requests[1].path, "/edge/v1/sandboxes/sbx-start/wake");
    assert_eq!(json_body(&requests[1]), serde_json::json!({}));
}

#[tokio::test]
async fn start_already_running_is_idempotent_no_http() {
    // Only 1 request: create. start() short-circuits without HTTP.
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"vm_id":"sbx-run"}"#.to_string())],
    )
    .await;
    let ops = ChronoVmSandboxOps::new(test_cfg(&base_url)).expect("ops");
    ops.create(base_config("sbx-run"), true)
        .await
        .expect("create");
    let handle = ops.start("sbx-run").await.expect("start");
    assert_eq!(handle.status(), SandboxStatus::Running);
    let requests = server.await.expect("server");
    assert_eq!(requests.len(), 1, "start must not issue a second request");
}

#[tokio::test]
async fn start_identified_matches_sandbox_id() {
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-id"}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
        ],
    )
    .await;
    let ops = ChronoVmSandboxOps::new(test_cfg(&base_url)).expect("ops");
    ops.create(base_config("sbx-id"), false)
        .await
        .expect("create");
    let identity = SandboxIdentity::SandboxId("sbx-id".to_string());
    let handle = ops
        .start_identified("sbx-id", identity)
        .await
        .expect("start_identified");
    assert_eq!(handle.status(), SandboxStatus::Running);
    server.await.unwrap();
}

#[tokio::test]
async fn get_returns_record() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"vm_id":"sbx-get"}"#.to_string())],
    )
    .await;
    let ops = ChronoVmSandboxOps::new(test_cfg(&base_url)).expect("ops");
    ops.create(base_config("sbx-get"), true)
        .await
        .expect("create");
    let rec = ops.get("sbx-get").await.expect("get");
    assert_eq!(rec.name, "sbx-get");
    assert_eq!(rec.sandbox_id, "sbx-get");
    assert_eq!(rec.status, SandboxStatus::Running);
    server.await.unwrap();
}

#[tokio::test]
async fn get_unknown_name_returns_not_found() {
    let (base_url, _server) = mock_server(0, vec![]).await;
    let ops = ChronoVmSandboxOps::new(test_cfg(&base_url)).expect("ops");
    let err = ops.get("nope").await.unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("nope"), "err: {msg}");
}

#[tokio::test]
async fn list_returns_sorted_records() {
    // 2 requests: create x2.
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-b"}"#.to_string()),
            (200, r#"{"vm_id":"sbx-a"}"#.to_string()),
        ],
    )
    .await;
    let ops = ChronoVmSandboxOps::new(test_cfg(&base_url)).expect("ops");
    ops.create(base_config("bbb"), true).await.expect("create b");
    ops.create(base_config("aaa"), true).await.expect("create a");
    let records = ops.list().await.expect("list");
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].name, "aaa");
    assert_eq!(records[1].name, "bbb");
    server.await.unwrap();
}

#[tokio::test]
async fn stop_sleeps_sandbox() {
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-stop"}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
        ],
    )
    .await;
    let ops = ChronoVmSandboxOps::new(test_cfg(&base_url)).expect("ops");
    ops.create(base_config("sbx-stop"), true)
        .await
        .expect("create");
    ops.stop("sbx-stop").await.expect("stop");
    let rec = ops.get("sbx-stop").await.expect("get");
    assert_eq!(rec.status, SandboxStatus::Sleeping);
    let requests = server.await.expect("server");
    assert_eq!(requests[1].path, "/edge/v1/sandboxes/sbx-stop/sleep");
    assert_eq!(json_body(&requests[1]), serde_json::json!({}));
}

#[tokio::test]
async fn kill_destroys_and_removes_from_registry() {
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-kill"}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
        ],
    )
    .await;
    let ops = ChronoVmSandboxOps::new(test_cfg(&base_url)).expect("ops");
    ops.create(base_config("sbx-kill"), true)
        .await
        .expect("create");
    ops.kill("sbx-kill").await.expect("kill");
    assert!(ops.list().await.expect("list").is_empty());
    let requests = server.await.expect("server");
    assert_eq!(requests[1].method, "DELETE");
    assert_eq!(requests[1].path, "/edge/v1/sandboxes/sbx-kill");
}

#[tokio::test]
async fn remove_destroys_sandbox() {
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-rm"}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
        ],
    )
    .await;
    let ops = ChronoVmSandboxOps::new(test_cfg(&base_url)).expect("ops");
    ops.create(base_config("sbx-rm"), true)
        .await
        .expect("create");
    ops.remove("sbx-rm").await.expect("remove");
    assert!(ops.list().await.expect("list").is_empty());
    let requests = server.await.expect("server");
    assert_eq!(requests[1].method, "DELETE");
    assert_eq!(requests[1].path, "/edge/v1/sandboxes/sbx-rm");
}

#[tokio::test]
async fn remove_treats_404_as_idempotent_success() {
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-gone"}"#.to_string()),
            (404, r#"{"error":"not found"}"#.to_string()),
        ],
    )
    .await;
    let ops = ChronoVmSandboxOps::new(test_cfg(&base_url)).expect("ops");
    ops.create(base_config("sbx-gone"), true)
        .await
        .expect("create");
    ops.remove("sbx-gone").await.expect("remove");
    server.await.unwrap();
}

#[tokio::test]
async fn exec_uses_command_field_not_cmd() {
    // 2 requests: create + exec.
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-cmd"}"#.to_string()),
            ok_exec(""),
        ],
    )
    .await;
    let ops = ChronoVmSandboxOps::new(test_cfg(&base_url)).expect("ops");
    let handle = ops.create(base_config("sbx-cmd"), true).await.expect("create");
    handle.exec("ls -la", None).await.expect("exec");
    let requests = server.await.expect("server");
    let body = json_body(&requests[1]);
    assert!(body.get("command").is_some(), "exec body must use `command`");
    assert!(body.get("cmd").is_none(), "exec body must not use `cmd`");
    assert!(body["command"].as_str().unwrap().contains("ls -la"));
}

#[tokio::test]
async fn exec_applies_timeout_before_cd_with_workdir() {
    let config = SandboxConfig {
        name: "sbx-timeout".to_string(),
        workdir: Some("/work".to_string()),
        ..Default::default()
    };
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-timeout"}"#.to_string()),
            ok_exec(""),
        ],
    )
    .await;
    let ops = ChronoVmSandboxOps::new(test_cfg(&base_url)).expect("ops");
    let handle = ops.create(config, true).await.expect("create");
    handle.exec("echo hi", Some(30)).await.expect("exec");
    let requests = server.await.expect("server");
    let command = json_body(&requests[1])["command"].as_str().unwrap().to_string();
    // The timeout prefix must appear before the cd.
    let timeout_pos = command.find("timeout 30").expect("timeout present");
    let cd_pos = command.find("cd '/work'").expect("cd present");
    assert!(timeout_pos < cd_pos, "timeout must precede cd: {command}");
}

#[tokio::test]
async fn exec_exports_configured_env() {
    let mut env = HashMap::new();
    env.insert("FOO".to_string(), "bar".to_string());
    let config = SandboxConfig {
        name: "sbx-env".to_string(),
        env,
        ..Default::default()
    };
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-env"}"#.to_string()),
            ok_exec(""),
        ],
    )
    .await;
    let ops = ChronoVmSandboxOps::new(test_cfg(&base_url)).expect("ops");
    let handle = ops.create(config, true).await.expect("create");
    handle.exec("echo hi", None).await.expect("exec");
    let requests = server.await.expect("server");
    let command = json_body(&requests[1])["command"].as_str().unwrap().to_string();
    assert!(command.contains("export 'FOO'='bar'"), "cmd: {command}");
}

#[tokio::test]
async fn exec_parses_nested_daemon_stdout_with_sentinel_stripping() {
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-exec"}"#.to_string()),
            (
                200,
                r#"{"daemon":{"clean_stdout":"real output\n","stderr":"warn\n","exit_code":0}}"#
                    .to_string(),
            ),
        ],
    )
    .await;
    let ops = ChronoVmSandboxOps::new(test_cfg(&base_url)).expect("ops");
    let handle = ops.create(base_config("sbx-exec"), true).await.expect("create");
    let out = handle.exec("echo real output", None).await.expect("exec");
    assert_eq!(out.stdout, "real output\n");
    assert_eq!(out.stderr, "warn\n");
    assert_eq!(out.exit_code, 0);
    server.await.unwrap();
}

#[tokio::test]
async fn write_file_base64_encodes_and_mkdirs_parent() {
    let content: Vec<u8> = b"tab\there\temoji \xf0\x9f\x98\x80\n".to_vec();
    let encoded = encode_base64(&content);
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-file"}"#.to_string()),
            ok_exec(""),
        ],
    )
    .await;
    let ops = ChronoVmSandboxOps::new(test_cfg(&base_url)).expect("ops");
    let handle = ops.create(base_config("sbx-file"), true).await.expect("create");
    handle
        .write_file("/work/nested/data.bin", std::str::from_utf8(&content).unwrap())
        .await
        .expect("write_file");
    let requests = server.await.expect("server");
    let cmd = json_body(&requests[1])["command"].as_str().unwrap().to_string();
    assert!(cmd.contains("mkdir -p"), "cmd: {cmd}");
    assert!(cmd.contains("dirname"), "cmd: {cmd}");
    assert!(cmd.contains(&encoded), "cmd must base64 the payload");
    assert!(cmd.contains("base64 -d"), "cmd: {cmd}");
}

#[tokio::test]
async fn read_file_decodes_guest_base64_with_wrapping() {
    let content: Vec<u8> = b"round trip \t byte \xf0\x9f\x98\x80\n".to_vec();
    let encoded = encode_base64(&content);
    // Simulate Linux `base64` wrapping at 76 cols by inserting newlines.
    let wrapped: String = encoded
        .as_bytes()
        .chunks(76)
        .map(|c| String::from_utf8_lossy(c).to_string())
        .collect::<Vec<_>>()
        .join("\n");
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-file"}"#.to_string()),
            (
                200,
                format!(r#"{{"daemon":{{"stdout":"{}\n__MSB_CVM_EXIT__:0\n"}}}}"#, wrapped),
            ),
        ],
    )
    .await;
    let ops = ChronoVmSandboxOps::new(test_cfg(&base_url)).expect("ops");
    let handle = ops.create(base_config("sbx-file"), true).await.expect("create");
    let decoded = handle.read_file("/work/data.bin").await.expect("read_file");
    assert_eq!(decoded.as_bytes(), &content);
    server.await.unwrap();
}

#[tokio::test]
async fn read_file_rejects_non_zero_exit() {
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-file"}"#.to_string()),
            (
                200,
                r#"{"daemon":{"stdout":"","stderr":"no such file\n","exit_code":1}}"#.to_string(),
            ),
        ],
    )
    .await;
    let ops = ChronoVmSandboxOps::new(test_cfg(&base_url)).expect("ops");
    let handle = ops.create(base_config("sbx-file"), true).await.expect("create");
    let err = handle.read_file("/missing").await.unwrap_err();
    assert!(matches!(err, Error::FileIo { operation: "read", .. }), "err: {err}");
    server.await.unwrap();
}

#[tokio::test]
async fn checkpoint_posts_singular_path_with_empty_body() {
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-ckpt"}"#.to_string()),
            (200, r#"{"daemon":{"ckpt_id":"ckpt-77"}}"#.to_string()),
        ],
    )
    .await;
    let ops = ChronoVmSandboxOps::new(test_cfg(&base_url)).expect("ops");
    let handle = ops.create(base_config("sbx-ckpt"), true).await.expect("create");
    let ckpt = handle.checkpoint().await.expect("checkpoint");
    assert_eq!(ckpt, "ckpt-77");
    let requests = server.await.expect("server");
    assert_eq!(requests[1].method, "POST");
    assert_eq!(requests[1].path, "/edge/v1/sandboxes/sbx-ckpt/checkpoint");
    assert_eq!(json_body(&requests[1]), serde_json::json!({}));
}

#[tokio::test]
async fn fork_passes_checkpoint_id_as_template() {
    // 3 requests: create + checkpoint + fork(create).
    let (base_url, server) = mock_server(
        3,
        vec![
            (200, r#"{"vm_id":"sbx-fork"}"#.to_string()),
            (200, r#"{"daemon":{"ckpt_id":"ckpt-42"}}"#.to_string()),
            (200, r#"{"vm_id":"sbx-forked"}"#.to_string()),
        ],
    )
    .await;
    let ops = ChronoVmSandboxOps::new(test_cfg(&base_url)).expect("ops");
    let handle = ops.create(base_config("sbx-fork"), true).await.expect("create");
    let forked = handle.fork().await.expect("fork");
    assert_eq!(forked, "sbx-forked");
    let requests = server.await.expect("server");
    assert_eq!(requests[2].path, "/edge/v1/sandboxes");
    let body = json_body(&requests[2]);
    assert_eq!(body["template"], "ckpt-42");
    assert_eq!(body["vcpus"], 2);
    assert_eq!(body["mem_mib"], 2048);
}

#[tokio::test]
async fn sleep_and_wake_post_empty_bodies() {
    let (base_url, server) = mock_server(
        3,
        vec![
            (200, r#"{"vm_id":"sbx-sw"}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
        ],
    )
    .await;
    let ops = ChronoVmSandboxOps::new(test_cfg(&base_url)).expect("ops");
    let handle = ops.create(base_config("sbx-sw"), true).await.expect("create");
    handle.sleep().await.expect("sleep");
    handle.wake().await.expect("wake");
    let requests = server.await.expect("server");
    assert_eq!(requests[1].path, "/edge/v1/sandboxes/sbx-sw/sleep");
    assert_eq!(requests[2].path, "/edge/v1/sandboxes/sbx-sw/wake");
    assert_eq!(json_body(&requests[1]), serde_json::json!({}));
    assert_eq!(json_body(&requests[2]), serde_json::json!({}));
}

#[tokio::test]
async fn full_lifecycle_create_to_remove() {
    // create, exec, checkpoint, checkpoint(fork), fork-create, sleep, wake,
    // remove = 8 requests. `fork()` internally takes a checkpoint first.
    let (base_url, server) = mock_server(
        8,
        vec![
            (200, r#"{"vm_id":"sbx-life"}"#.to_string()),
            ok_exec(""),
            (200, r#"{"daemon":{"ckpt_id":"ckpt-life"}}"#.to_string()),
            (200, r#"{"daemon":{"ckpt_id":"ckpt-fork"}}"#.to_string()),
            (200, r#"{"vm_id":"sbx-forked"}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
        ],
    )
    .await;
    let ops = ChronoVmSandboxOps::new(test_cfg(&base_url)).expect("ops");
    let handle = ops.create(base_config("sbx-life"), true).await.expect("create");
    handle.exec("echo hi", None).await.expect("exec");
    let ckpt = handle.checkpoint().await.expect("checkpoint");
    assert_eq!(ckpt, "ckpt-life");
    let forked = handle.fork().await.expect("fork");
    assert_eq!(forked, "sbx-forked");
    handle.sleep().await.expect("sleep");
    handle.wake().await.expect("wake");
    ops.remove("sbx-life").await.expect("remove");
    let requests = server.await.expect("server");
    assert_eq!(requests.len(), 8);
    // fork must pass the checkpoint id as the create template.
    assert_eq!(requests[4].path, "/edge/v1/sandboxes");
    assert_eq!(json_body(&requests[4])["template"], "ckpt-fork");
}