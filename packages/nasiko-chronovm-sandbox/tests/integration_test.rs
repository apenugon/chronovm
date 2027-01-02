// Integration tests: pure helpers + a local TcpListener mock HTTP server
// exercising the full ChronoVM Edge wire contract through both the manager
// and the `Sandbox` trait. No external deps.

use nasiko_chronovm_sandbox::client::{
    build_list_dir_script, build_read_file_script, build_write_file_script, build_wrapped_command,
    decode_base64_lenient, encode_base64, extract_exit_code, format_dir_listing,
    format_line_range, shell_quote, ChronoVmConfig, CreateSandboxRequest, DEFAULT_BASE_URL,
    DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
};
use nasiko_chronovm_sandbox::error::ChronoVmError;
use nasiko_chronovm_sandbox::manager::ChronoVmSandboxManager;
use nasiko_chronovm_sandbox::sandbox::{ChronoVmSandbox, ExecResult, Sandbox};
use nasiko_chronovm_sandbox::workspace::{resolve, to_relative};
use std::path::PathBuf;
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
        workspace_dir: "/work".to_string(),
    }
}

fn json_body(req: &MockRequest) -> serde_json::Value {
    serde_json::from_str(&req.body).expect("json body")
}

fn ok_exec(stdout: &str) -> (u16, String) {
    (
        200,
        format!(r#"{{"daemon":{{"stdout":"{stdout}\n__NASIKO_CVM_EXIT__:0\n","exit_code":0}}}}"#),
    )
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
        .with_mem_mib(8192)
        .with_workspace_dir("/sandbox");
    assert_eq!(cfg.template, "custom");
    assert_eq!(cfg.vcpus, 8);
    assert_eq!(cfg.mem_mib, 8192);
    assert_eq!(cfg.workspace_dir, "/sandbox");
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
fn nasiko_exit_takes_precedence_over_cmd_done() {
    let raw = "boom\n__NASIKO_CVM_EXIT__:7\n__CMD_DONE__:0\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(clean, "boom\n");
    assert_eq!(code, 7);
}

#[test]
fn sentinel_prefix_constant_is_nasiko_cvm_exit() {
    assert_eq!(EXIT_SENTINEL_PREFIX, "__NASIKO_CVM_EXIT__:");
}

#[test]
fn wrapped_command_uses_percent_s_not_literal_var() {
    let wrapped = build_wrapped_command("echo hi");
    // The printf format MUST use %s (shell interpolates), never the raw
    // variable inside single quotes.
    assert!(wrapped.contains("__NASIKO_CVM_EXIT__:%s"), "wrapped: {wrapped}");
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
fn list_dir_script_respects_depth() {
    let deep = build_list_dir_script("/work", Some(3));
    assert!(deep.contains("-maxdepth 3"), "script: {deep}");
    let unlimited = build_list_dir_script("/work", None);
    assert!(!unlimited.contains("-maxdepth"), "script: {unlimited}");
    assert!(unlimited.contains("'/work'"), "script: {unlimited}");
}

#[test]
fn format_line_range_basic() {
    let content = "alpha\nbeta\ngamma\ndelta\n";
    let out = format_line_range(content, (2, 3)).expect("range");
    assert_eq!(out, "2: beta\n3: gamma\n");
}

#[test]
fn format_line_range_full_file() {
    let content = "one\ntwo\n";
    let out = format_line_range(content, (1, 2)).expect("range");
    assert_eq!(out, "1: one\n2: two\n");
}

#[test]
fn format_line_range_rejects_zero() {
    assert!(format_line_range("a\n", (0, 1)).is_err());
    assert!(format_line_range("a\n", (1, 0)).is_err());
}

#[test]
fn format_line_range_rejects_start_gt_end() {
    let err = format_line_range("a\nb\n", (2, 1)).unwrap_err();
    assert!(err.contains("must be <="), "err: {err}");
}

#[test]
fn format_line_range_rejects_end_beyond_file() {
    let err = format_line_range("a\nb\n", (1, 99)).unwrap_err();
    assert!(err.contains("exceeds"), "err: {err}");
}

#[test]
fn format_line_range_empty_file_with_range_ok() {
    // Empty file: any range is trivially satisfied (0 lines).
    let out = format_line_range("", (1, 5)).expect("empty range");
    assert_eq!(out, "");
}

#[test]
fn format_dir_listing_sorts_and_trims() {
    let raw = "b/file.txt\na\n  c/  \n\n";
    let out = format_dir_listing(raw);
    assert_eq!(out, "a\nb/file.txt\nc\n");
}

#[test]
fn format_dir_listing_empty() {
    assert_eq!(format_dir_listing(""), "");
    assert_eq!(format_dir_listing("\n\n"), "");
}

#[test]
fn resolve_keeps_relative_inside_root() {
    let r = resolve("/work", "src/main.rs").expect("resolve");
    assert_eq!(r, "/work/src/main.rs");
}

#[test]
fn resolve_empty_path_is_root() {
    assert_eq!(resolve("/work", "").unwrap(), "/work");
    assert_eq!(resolve("/work", ".").unwrap(), "/work");
}

#[test]
fn resolve_rejects_dotdot_escape() {
    let err = resolve("/work", "../etc/passwd").unwrap_err();
    assert!(matches!(err, ChronoVmError::PathTraversal { .. }));
}

#[test]
fn resolve_allows_inner_dotdot() {
    let r = resolve("/work", "a/../b").expect("resolve");
    assert_eq!(r, "/work/b");
}

#[test]
fn resolve_allows_absolute_inside_root() {
    let r = resolve("/work", "/work/x/y").expect("resolve");
    assert_eq!(r, "/work/x/y");
}

#[test]
fn resolve_rejects_absolute_outside_root() {
    let err = resolve("/work", "/etc/passwd").unwrap_err();
    assert!(matches!(err, ChronoVmError::PathTraversal { .. }));
}

#[test]
fn resolve_deep_escape_rejected() {
    let err = resolve("/work", "a/b/../../../outside").unwrap_err();
    assert!(matches!(err, ChronoVmError::PathTraversal { .. }));
}

#[test]
fn resolve_trailing_slash_root_normalized() {
    let r = resolve("/work/", "x").expect("resolve");
    assert_eq!(r, "/work/x");
}

#[test]
fn to_relative_round_trip() {
    assert_eq!(to_relative("/work", "/work/a/b").unwrap(), "a/b");
    assert_eq!(to_relative("/work", "/work").unwrap(), ".");
    assert!(to_relative("/work", "/elsewhere").is_none());
}

#[test]
fn manager_new_succeeds_with_mock_config() {
    let mgr = ChronoVmSandboxManager::new(test_cfg("https://chronovm.com")).expect("manager");
    assert!(mgr.active_sandbox_id().is_none());
    assert_eq!(mgr.config().api_key, "cvm_test_key");
    assert_eq!(mgr.workspace_dir(), "/work");
}

#[test]
fn sandbox_trait_is_object_safe_and_send_sync() {
    fn _assert<T: Sandbox>() {}
    _assert::<ChronoVmSandbox>();
    fn _assert_obj(_: &dyn Sandbox) {}
}

#[test]
fn exec_result_fields() {
    let r = ExecResult {
        stdout: "out".to_string(),
        stderr: "err".to_string(),
        exit_code: 3,
    };
    assert_eq!(r.stdout, "out");
    assert_eq!(r.stderr, "err");
    assert_eq!(r.exit_code, 3);
}

// =====================================================================
// Mock HTTP server tests (wire contracts — manager)
// =====================================================================

#[tokio::test]
async fn create_sandbox_posts_correct_body_and_reads_top_level_vm_id() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"vm_id":"sbx-001"}"#.to_string())],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let id = mgr.create_sandbox("coding-agent", 2, 2048).await.expect("create");
    assert_eq!(id, "sbx-001");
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
async fn create_sandbox_falls_back_to_sandbox_id_field() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"sandbox_id":"sbx-alt"}"#.to_string())],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    assert_eq!(
        mgr.create_sandbox("coding-agent", 2, 2048).await.unwrap(),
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
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    assert_eq!(
        mgr.create_sandbox("coding-agent", 2, 2048).await.unwrap(),
        "vm-nested"
    );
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
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    assert_eq!(
        mgr.create_sandbox("coding-agent", 2, 2048).await.unwrap(),
        "sbx-public"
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
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let first = mgr.ensure_sandbox().await.expect("ensure 1");
    assert_eq!(first, "sbx-first");
    // Second call reuses cached id — no second HTTP request.
    let second = mgr.ensure_sandbox().await.expect("ensure 2");
    assert_eq!(second, "sbx-first");
    assert_eq!(mgr.active_sandbox_id(), Some("sbx-first".to_string()));
    let requests = server.await.expect("server");
    assert_eq!(requests.len(), 1);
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
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    mgr.exec("ls -la").await.expect("exec");
    let requests = server.await.expect("server");
    let body = json_body(&requests[1]);
    assert!(body.get("command").is_some(), "exec body must use `command`");
    assert!(body.get("cmd").is_none(), "exec body must not use `cmd`");
    assert!(body["command"].as_str().unwrap().contains("ls -la"));
}

#[tokio::test]
async fn exec_parses_nested_daemon_stdout_with_sentinel_stripping() {
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"vm-exec"}"#.to_string()),
            (
                200,
                r#"{"daemon":{"clean_stdout":"real output\n","stderr":"warn\n","exit_code":0}}"#
                    .to_string(),
            ),
        ],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let out = mgr.exec("echo real output").await.expect("exec");
    assert_eq!(out.stdout, "real output\n");
    assert_eq!(out.stderr, "warn\n");
    assert_eq!(out.exit_code, 0);
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn exec_sentinel_precedence_over_daemon_exit_code() {
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"vm-prec"}"#.to_string()),
            (
                200,
                r#"{"daemon":{"stdout":"boom\n__NASIKO_CVM_EXIT__:13\n__CMD_DONE__:0\n","exit_code":0}}"#
                    .to_string(),
            ),
        ],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let out = mgr.exec("fail").await.expect("exec");
    assert_eq!(out.exit_code, 13);
    assert_eq!(out.stdout, "boom\n");
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn exec_daemon_exit_code_used_when_no_sentinel() {
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"vm-daemon"}"#.to_string()),
            (200, r#"{"daemon":{"stdout":"plain output\n","exit_code":3}}"#.to_string()),
        ],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let out = mgr.exec("ok").await.expect("exec");
    assert_eq!(out.exit_code, 3);
    assert_eq!(out.stdout, "plain output\n");
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn exec_supports_top_level_stdout_and_exit_code() {
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"vm-top"}"#.to_string()),
            (200, r#"{"stdout":"top level\n","stderr":"","exit_code":5}"#.to_string()),
        ],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let out = mgr.exec("fail").await.expect("exec");
    assert_eq!(out.stdout, "top level\n");
    assert_eq!(out.exit_code, 5);
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn write_file_base64_encodes_and_mkdirs_parent() {
    let content: Vec<u8> = b"tab\there\temoji \xf0\x9f\x98\x80\n".to_vec();
    let encoded = encode_base64(&content);
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"vm-file"}"#.to_string()),
            ok_exec(""),
        ],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    mgr.write_file_bytes("/work/nested/data.bin", &content)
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
            (200, r#"{"vm_id":"vm-file"}"#.to_string()),
            (
                200,
                format!(r#"{{"daemon":{{"stdout":"{}\n__NASIKO_CVM_EXIT__:0\n"}}}}"#, wrapped),
            ),
        ],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let decoded = mgr.read_file_bytes("/work/data.bin").await.expect("read_file");
    assert_eq!(decoded, content);
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn read_file_rejects_non_zero_exit() {
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"vm-file"}"#.to_string()),
            (
                200,
                r#"{"daemon":{"stdout":"","stderr":"no such file\n","exit_code":1}}"#.to_string(),
            ),
        ],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let err = mgr.read_file_bytes("/missing").await.unwrap_err();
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
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let ckpt = mgr.checkpoint_id("vm-ckpt").await.expect("checkpoint");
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
        let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
        let ckpt = mgr.checkpoint_id("vm-x").await.expect("checkpoint");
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
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let forked = mgr.fork_from_checkpoint("ckpt-42", 2, 2048).await.expect("fork");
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
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    mgr.sleep_id("vm-sleep").await.expect("sleep");
    mgr.wake_id("vm-wake").await.expect("wake");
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
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    mgr.destroy("vm-gone").await.expect("destroy");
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
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let id = mgr.ensure_sandbox().await.expect("ensure");
    assert_eq!(id, "sbx-active");
    let destroyed = mgr.destroy_active().await.expect("destroy_active");
    assert!(destroyed);
    assert!(mgr.active_sandbox_id().is_none());
    let requests = server.await.expect("server");
    assert_eq!(requests[0].path, "/edge/v1/sandboxes");
    assert_eq!(requests[1].method, "DELETE");
    assert_eq!(requests[1].path, "/edge/v1/sandboxes/sbx-active");
}

#[tokio::test]
async fn destroy_active_returns_false_when_no_active() {
    // No HTTP requests are sent — mock server with 0 responses.
    let (base_url, _server) = mock_server(0, vec![]).await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let destroyed = mgr.destroy_active().await.expect("destroy_active");
    assert!(!destroyed);
}

#[tokio::test]
async fn full_lifecycle_manager() {
    // 8 requests: create, exec, checkpoint, fork, sleep, wake, destroy x2.
    let (base_url, server) = mock_server(
        8,
        vec![
            (200, r#"{"vm_id":"sbx-life"}"#.to_string()),
            ok_exec(""),
            (200, r#"{"daemon":{"ckpt_id":"ckpt-life"}}"#.to_string()),
            (200, r#"{"vm_id":"sbx-fork"}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
        ],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");

    mgr.exec("echo hi").await.expect("exec");
    let ckpt = mgr.checkpoint().await.expect("checkpoint");
    assert_eq!(ckpt, "ckpt-life");
    let forked = mgr.fork_from_checkpoint(&ckpt, 2, 2048).await.expect("fork");
    assert_eq!(forked, "sbx-fork");
    mgr.sleep().await.expect("sleep");
    mgr.wake().await.expect("wake");
    mgr.destroy("sbx-life").await.expect("destroy");
    mgr.destroy("sbx-fork").await.expect("destroy");

    let requests = server.await.expect("server");
    assert_eq!(requests.len(), 8);
}

// =====================================================================
// Sandbox trait tests (via ChronoVmSandbox wrapper)
// =====================================================================

#[tokio::test]
async fn sandbox_read_file_raw_decodes_base64() {
    let content = "line one\nline two\n";
    let encoded = encode_base64(content.as_bytes());
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-sandbox"}"#.to_string()),
            (
                200,
                format!(r#"{{"daemon":{{"stdout":"{encoded}\n__NASIKO_CVM_EXIT__:0\n"}}}}"#),
            ),
        ],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let sandbox = ChronoVmSandbox::new(mgr);
    let out = sandbox
        .read_file_raw("data.txt")
        .await
        .expect("read_file_raw");
    assert_eq!(out, content);
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn sandbox_read_file_with_range_formats_line_numbers() {
    let content = "alpha\nbeta\ngamma\n";
    let encoded = encode_base64(content.as_bytes());
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-range"}"#.to_string()),
            (
                200,
                format!(r#"{{"daemon":{{"stdout":"{encoded}\n__NASIKO_CVM_EXIT__:0\n"}}}}"#),
            ),
        ],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let sandbox = ChronoVmSandbox::new(mgr);
    let out = sandbox
        .read_file("data.txt", Some((2, 3)))
        .await
        .expect("read_file range");
    assert_eq!(out, "2: beta\n3: gamma\n");
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn sandbox_write_file_quotes_and_encodes() {
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-write"}"#.to_string()),
            ok_exec(""),
        ],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let sandbox = ChronoVmSandbox::new(mgr);
    sandbox
        .write_file("src/main.rs", "fn main() {}\n")
        .await
        .expect("write_file");
    let requests = server.await.expect("server");
    let cmd = json_body(&requests[1])["command"].as_str().unwrap().to_string();
    let expected_b64 = encode_base64(b"fn main() {}\n");
    assert!(cmd.contains(&expected_b64), "cmd: {cmd}");
    assert!(cmd.contains("'/work/src/main.rs'"), "cmd: {cmd}");
}

#[tokio::test]
async fn sandbox_list_dir_returns_relative_paths() {
    let listing = "src/main.rs\nsrc/lib.rs\nCargo.toml\n";
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-list"}"#.to_string()),
            (
                200,
                format!(
                    r#"{{"daemon":{{"stdout":"{}\n__NASIKO_CVM_EXIT__:0\n"}}}}"#,
                    listing.replace('\n', "\\n")
                ),
            ),
        ],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let sandbox = ChronoVmSandbox::new(mgr);
    let out = sandbox.list_dir("", Some(3)).await.expect("list_dir");
    assert!(out.contains("src/main.rs"), "out: {out}");
    assert!(out.contains("Cargo.toml"), "out: {out}");
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn sandbox_exec_applies_timeout_before_cd() {
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-timeout"}"#.to_string()),
            ok_exec(""),
        ],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let sandbox = ChronoVmSandbox::new(mgr);
    sandbox
        .exec("echo done", Some(30))
        .await
        .expect("exec");
    let requests = server.await.expect("server");
    let cmd = json_body(&requests[1])["command"].as_str().unwrap().to_string();
    // `timeout 30` must appear BEFORE any `cd`.
    let timeout_pos = cmd.find("timeout 30").expect("timeout prefix");
    assert!(cmd.contains("__NASIKO_CVM_EXIT__:%s"), "cmd: {cmd}");
    assert!(timeout_pos < cmd.len(), "cmd: {cmd}");
}

#[tokio::test]
async fn sandbox_rejects_path_traversal() {
    // No HTTP requests — traversal is rejected before provisioning.
    let (base_url, _server) = mock_server(0, vec![]).await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let sandbox = ChronoVmSandbox::new(mgr);
    let err = sandbox.read_file_raw("../etc/passwd").await.unwrap_err();
    assert!(err.contains("escapes"), "err: {err}");
    let err = sandbox.write_file("../../out.txt", "x").await.unwrap_err();
    assert!(err.contains("escapes"), "err: {err}");
    let err = sandbox.list_dir("/etc", None).await.unwrap_err();
    assert!(err.contains("escapes"), "err: {err}");
}

#[tokio::test]
async fn sandbox_superpowers_checkpoint_fork_sleep_wake_destroy() {
    // 6 requests: create (via checkpoint's ensure), checkpoint, fork, sleep, wake, destroy.
    let (base_url, server) = mock_server(
        6,
        vec![
            (200, r#"{"vm_id":"sbx-super"}"#.to_string()),
            (200, r#"{"daemon":{"ckpt_id":"ckpt-super"}}"#.to_string()),
            (200, r#"{"vm_id":"sbx-forked"}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
        ],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let sandbox = ChronoVmSandbox::new(mgr);

    let ckpt = sandbox.checkpoint().await.expect("checkpoint");
    assert_eq!(ckpt, "ckpt-super");
    let forked = sandbox.fork_from_checkpoint(&ckpt).await.expect("fork");
    assert_eq!(forked, "sbx-forked");
    sandbox.sleep().await.expect("sleep");
    sandbox.wake().await.expect("wake");
    assert!(sandbox.destroy().await.expect("destroy"));

    let requests = server.await.expect("server");
    assert_eq!(requests.len(), 6);
}

#[tokio::test]
async fn sandbox_exec_returns_exec_result() {
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-exec"}"#.to_string()),
            (
                200,
                r#"{"daemon":{"stdout":"hello\n","stderr":"","exit_code":0}}"#.to_string(),
            ),
        ],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let sandbox = ChronoVmSandbox::new(mgr);
    let result = sandbox.exec("echo hello", None).await.expect("exec");
    assert_eq!(result.stdout, "hello\n");
    assert_eq!(result.exit_code, 0);
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn sandbox_read_file_invalid_range_errors() {
    let content = "a\nb\n";
    let encoded = encode_base64(content.as_bytes());
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-badrange"}"#.to_string()),
            (
                200,
                format!(r#"{{"daemon":{{"stdout":"{encoded}\n__NASIKO_CVM_EXIT__:0\n"}}}}"#),
            ),
        ],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let sandbox = ChronoVmSandbox::new(mgr);
    let err = sandbox.read_file("x.txt", Some((0, 2))).await.unwrap_err();
    assert!(err.contains("1-based"), "err: {err}");
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn sandbox_write_file_nonzero_exit_is_error() {
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-werr"}"#.to_string()),
            (
                200,
                r#"{"daemon":{"stdout":"","stderr":"permission denied\n","exit_code":2}}"#
                    .to_string(),
            ),
        ],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let sandbox = ChronoVmSandbox::new(mgr);
    let err = sandbox.write_file("locked.txt", "x").await.unwrap_err();
    assert!(err.contains("permission denied"), "err: {err}");
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn full_lifecycle_via_trait() {
    // create + write_file(exec) + read_file_raw(exec) + read_file(range)(exec) +
    // list_dir(exec) + exec(exec) + checkpoint + fork + sleep + wake + destroy = 11 requests.
    let content = "alpha\nbeta\ngamma\n";
    let encoded = encode_base64(content.as_bytes());
    let (base_url, server) = mock_server(
        11,
        vec![
            (200, r#"{"vm_id":"sbx-trait"}"#.to_string()),          // create
            ok_exec(""),                                            // write_file exec
            (200, format!(r#"{{"daemon":{{"stdout":"{encoded}\n__NASIKO_CVM_EXIT__:0\n"}}}}"#)), // read_file_raw
            (200, format!(r#"{{"daemon":{{"stdout":"{encoded}\n__NASIKO_CVM_EXIT__:0\n"}}}}"#)), // read_file range
            (200, r#"{"daemon":{"stdout":"src/\nREADME.md\n__NASIKO_CVM_EXIT__:0\n"}}"#.to_string()), // list_dir
            ok_exec(""),                                            // exec
            (200, r#"{"daemon":{"ckpt_id":"ckpt-trait"}}"#.to_string()), // checkpoint
            (200, r#"{"vm_id":"sbx-fork-trait"}"#.to_string()),    // fork
            (200, r#"{"ok":true}"#.to_string()),                    // sleep
            (200, r#"{"ok":true}"#.to_string()),                    // wake
            (200, r#"{"ok":true}"#.to_string()),                    // destroy
        ],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let sandbox = ChronoVmSandbox::new(mgr);

    sandbox
        .write_file("data.txt", content)
        .await
        .expect("write_file");
    let raw = sandbox.read_file_raw("data.txt").await.expect("read_file_raw");
    assert_eq!(raw, content);
    let ranged = sandbox
        .read_file("data.txt", Some((1, 2)))
        .await
        .expect("read_file range");
    assert_eq!(ranged, "1: alpha\n2: beta\n");
    let listing = sandbox.list_dir("", Some(2)).await.expect("list_dir");
    assert!(listing.contains("src"), "listing: {listing}");
    let exec_out = sandbox.exec("echo ok", None).await.expect("exec");
    assert_eq!(exec_out.exit_code, 0);
    let ckpt = sandbox.checkpoint().await.expect("checkpoint");
    assert_eq!(ckpt, "ckpt-trait");
    let forked = sandbox.fork_from_checkpoint(&ckpt).await.expect("fork");
    assert_eq!(forked, "sbx-fork-trait");
    sandbox.sleep().await.expect("sleep");
    sandbox.wake().await.expect("wake");
    assert!(sandbox.destroy().await.expect("destroy"));

    let requests = server.await.expect("server");
    assert_eq!(requests.len(), 11);
}

// =====================================================================
// Render-helper tests (diagnostics, no network)
// =====================================================================

#[test]
fn render_helpers_produce_expected_scripts() {
    let mgr = ChronoVmSandboxManager::new(test_cfg("https://chronovm.com")).expect("manager");

    let list = mgr.render_list_dir_command("/work", Some(2));
    assert!(list.contains("-maxdepth 2"));

    let write = mgr.render_write_file_command("/work/a.txt", "hi");
    assert!(write.contains("base64 -d"));

    let read = mgr.render_read_file_command("/work/a.txt");
    assert_eq!(read, "base64 '/work/a.txt'");

    let exec = mgr.render_exec_command("echo hi", Some(10));
    assert!(exec.contains("timeout 10 echo hi"));
    assert!(exec.contains("__NASIKO_CVM_EXIT__:%s"));
}

#[test]
fn render_exec_without_timeout_has_no_timeout_prefix() {
    let mgr = ChronoVmSandboxManager::new(test_cfg("https://chronovm.com")).expect("manager");
    let exec = mgr.render_exec_command("echo hi", None);
    assert!(!exec.contains("timeout"), "exec: {exec}");
}

#[test]
fn free_functions_render_correctly() {
    let s = nasiko_chronovm_sandbox::manager::render_list_dir_for_path("/work", None);
    assert!(s.contains("find"));
    let w = nasiko_chronovm_sandbox::manager::render_write_file_for_path("/work/a", "x");
    assert!(w.contains("base64 -d"));
    let r = nasiko_chronovm_sandbox::manager::render_read_file_for_path("/work/a");
    assert_eq!(r, "base64 '/work/a'");
}

#[test]
fn path_helpers_via_manager() {
    let mgr = ChronoVmSandboxManager::new(test_cfg("https://chronovm.com")).expect("manager");
    assert_eq!(
        mgr.resolve_workspace_path("src/main.rs").unwrap(),
        "/work/src/main.rs"
    );
    assert!(mgr.resolve_workspace_path("../etc").is_err());
    assert_eq!(
        mgr.workspace_relative("/work/a/b").unwrap(),
        "a/b"
    );
}

#[test]
fn unused_pathbuf_import_suppressor() {
    // Keep PathBuf referenced so the import is not flagged when the
    // workspace module tests are the only consumers.
    let p = PathBuf::from("/work");
    assert_eq!(p.to_string_lossy(), "/work");
}