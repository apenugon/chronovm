// Integration tests: pure helpers + a local TcpListener mock HTTP server
// exercising the full ChronoVM Edge wire contract. No external deps.

use openinterpreter_chronovm_sandbox::client::{
    extract_exit_code, shell_quote, valid_env_key, ChronoVmConfig, CreateSandboxRequest,
    DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
};
use openinterpreter_chronovm_sandbox::error::ChronoVmError;
use openinterpreter_chronovm_sandbox::manager::{
    policy_allows_network, select_backend, template_for_selection, ChronoVmSandboxManager,
};
use openinterpreter_chronovm_sandbox::policy::{
    CommandSpec, NetworkAccess, SandboxPolicy, SandboxSelection,
};
use std::collections::BTreeMap;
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
fn oi_exit_takes_precedence_over_cmd_done() {
    let raw = "boom\n__OI_CVM_EXIT__:7\n__CMD_DONE__:0\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(clean, "boom\n");
    assert_eq!(code, 7);
}

#[test]
fn sentinel_prefix_constant_is_oi_cvm_exit() {
    assert_eq!(EXIT_SENTINEL_PREFIX, "__OI_CVM_EXIT__:");
}

#[test]
fn base64_round_trip_handles_tabs_and_non_ascii() {
    let payload = "tab\there\tnon-ascii: \u{e9}\u{4e2d}\u{1f600}\n".as_bytes().to_vec();
    let encoded = openinterpreter_chronovm_sandbox::client::encode_base64(&payload);
    let decoded =
        openinterpreter_chronovm_sandbox::client::decode_base64_lenient(&encoded).expect("decode");
    assert_eq!(decoded, payload);

    // Lenient decoding tolerates embedded newlines and trailing whitespace.
    let wrapped = format!("{encoded}\n\n  ");
    assert_eq!(
        openinterpreter_chronovm_sandbox::client::decode_base64_lenient(&wrapped)
            .expect("decode wrapped"),
        payload
    );

    // Empty payload decodes to empty bytes.
    assert_eq!(
        openinterpreter_chronovm_sandbox::client::decode_base64_lenient("").expect("empty"),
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
fn select_backend_returns_policy_selection() {
    let p = SandboxPolicy::full_access();
    assert_eq!(select_backend(&p), SandboxSelection::ChronoVmKvm);
    let p = SandboxPolicy::read_only();
    assert_eq!(select_backend(&p), SandboxSelection::ReadOnly);
    let p = SandboxPolicy::workspace_write(vec![PathBuf::from("/work")]);
    assert_eq!(select_backend(&p), SandboxSelection::WorkspaceWrite);
}

#[test]
fn template_for_selection_maps_to_edge_templates() {
    assert_eq!(
        template_for_selection(SandboxSelection::ChronoVmKvm),
        "coding-agent"
    );
    assert_eq!(
        template_for_selection(SandboxSelection::DangerFullAccess),
        "coding-agent"
    );
    assert_eq!(
        template_for_selection(SandboxSelection::ReadOnly),
        "read-only"
    );
    assert_eq!(
        template_for_selection(SandboxSelection::WorkspaceWrite),
        "read-only"
    );
}

#[test]
fn policy_allows_network_variants() {
    let mut p = SandboxPolicy::full_access();
    p.network_access = NetworkAccess::Full;
    assert!(policy_allows_network(&p));
    p.network_access = NetworkAccess::Localhost;
    assert!(policy_allows_network(&p));
    p.network_access = NetworkAccess::None;
    assert!(!policy_allows_network(&p));
}

#[test]
fn policy_allows_env_empty_allowlist_rejects_all() {
    let p = SandboxPolicy::full_access();
    assert!(p.allows_env(&[]));
    assert!(!p.allows_env(&["FOO".to_string()]));
}

#[test]
fn policy_allows_env_with_allowlist() {
    let mut p = SandboxPolicy::full_access();
    p.env_allowlist = vec!["PATH".to_string(), "HOME".to_string()];
    assert!(p.allows_env(&["PATH".to_string()]));
    assert!(p.allows_env(&["PATH".to_string(), "HOME".to_string()]));
    assert!(!p.allows_env(&["PATH".to_string(), "SECRET".to_string()]));
}

#[test]
fn command_spec_new_has_minimal_defaults() {
    let spec = CommandSpec::new("echo");
    assert_eq!(spec.program, PathBuf::from("echo"));
    assert!(spec.args.is_empty());
    assert!(spec.cwd.is_none());
    assert!(spec.env.is_empty());
    assert!(spec.timeout_ms.is_none());
}

#[test]
fn command_spec_builders() {
    let mut env = BTreeMap::new();
    env.insert("K".to_string(), "v".to_string());
    let spec = CommandSpec::new("echo")
        .with_args(vec!["hello".to_string()])
        .with_cwd("/tmp")
        .with_env(env.clone())
        .with_timeout_ms(5000);
    assert_eq!(spec.args, vec!["hello".to_string()]);
    assert_eq!(spec.cwd, Some(PathBuf::from("/tmp")));
    assert_eq!(spec.env, env);
    assert_eq!(spec.timeout_ms, Some(5000));
}

#[test]
fn manager_new_succeeds_with_mock_config() {
    let mgr = ChronoVmSandboxManager::new(test_cfg("https://chronovm.com")).expect("manager");
    assert!(mgr.active_sandbox_id().is_none());
    assert_eq!(mgr.config().api_key, "cvm_test_key");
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
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let id = mgr
        .create_sandbox("coding-agent", 2, 2048)
        .await
        .expect("create");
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
async fn ensure_sandbox_provisions_lazily_and_reuses() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"vm_id":"sbx-first"}"#.to_string())],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let first = mgr.ensure_sandbox().await.expect("ensure 1");
    assert_eq!(first, "sbx-first");
    // Second call reuses cached id — no second HTTP request to create.
    let second = mgr.ensure_sandbox().await.expect("ensure 2");
    assert_eq!(second, "sbx-first");
    assert_eq!(mgr.active_sandbox_id(), Some("sbx-first".to_string()));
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
            r#"{"daemon":{"stdout":"__OI_CVM_EXIT__:0\n"}}"#.to_string(),
        )],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    mgr.exec("vm-cmd", "ls -la").await.expect("exec");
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
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let out = mgr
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
            r#"{"daemon":{"stdout":"boom\n__OI_CVM_EXIT__:13\n__CMD_DONE__:0\n","exit_code":0}}"#
                .to_string(),
        )],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let out = mgr
        .exec("vm-prec", "fail")
        .await
        .expect("exec");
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
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let out = mgr.exec("vm-daemon", "ok").await.expect("exec");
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
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let out = mgr.exec("vm-top", "fail").await.expect("exec");
    assert_eq!(out.stdout, "top level\n");
    assert_eq!(out.exit_code, 5);
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn execute_rejects_invalid_env_key() {
    let mgr = ChronoVmSandboxManager::new(test_cfg("https://chronovm.com")).expect("manager");
    let mut env = BTreeMap::new();
    env.insert("has-dash".to_string(), "v".to_string());
    let spec = CommandSpec::new("echo").with_env(env);
    let policy = SandboxPolicy::full_access();
    let err = mgr.execute(&spec, &policy).await.unwrap_err();
    assert!(matches!(err, ChronoVmError::InvalidEnvKey(_)));
}

#[tokio::test]
async fn execute_enforces_env_allowlist() {
    // Allowlist validation rejects disallowed env vars BEFORE provisioning a VM (0 requests).
    let mgr = ChronoVmSandboxManager::new(test_cfg("http://127.0.0.1:1")).expect("manager");
    let mut env = BTreeMap::new();
    env.insert("SECRET".to_string(), "leak".to_string());
    let spec = CommandSpec::new("echo").with_env(env);
    let mut policy = SandboxPolicy::full_access();
    policy.env_allowlist = vec!["PATH".to_string()];
    let err = mgr.execute(&spec, &policy).await.unwrap_err();
    assert!(matches!(err, ChronoVmError::InvalidPolicy(_)));
    assert!(mgr.active_sandbox_id().is_none());
}

#[tokio::test]
async fn execute_passes_allowed_env_and_quotes_program() {
    // 2 requests: create sandbox + exec.
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-exec"}"#.to_string()),
            (
                200,
                r#"{"daemon":{"stdout":"__OI_CVM_EXIT__:0\n","exit_code":0}}"#.to_string(),
            ),
        ],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let mut env = BTreeMap::new();
    env.insert("MY_VAR".to_string(), "hello world".to_string());
    let spec = CommandSpec::new("echo").with_args(vec!["hi".to_string()]).with_env(env);
    let mut policy = SandboxPolicy::full_access();
    policy.env_allowlist = vec!["MY_VAR".to_string()];
    let out = mgr.execute(&spec, &policy).await.expect("execute");
    assert_eq!(out.exit_code, 0);
    assert_eq!(out.sandbox_id, "sbx-exec");
    let requests = server.await.expect("server");
    assert_eq!(requests[0].path, "/edge/v1/sandboxes");
    assert_eq!(requests[1].path, "/edge/v1/sandboxes/sbx-exec/exec");
    let exec_body = json_body(&requests[1]);
    let cmd = exec_body["command"].as_str().unwrap();
    // Program and args are single-quoted.
    assert!(cmd.contains("'echo'"), "cmd: {cmd}");
    assert!(cmd.contains("'hi'"), "cmd: {cmd}");
    // Env is rendered as export with shell-quoted value.
    assert!(cmd.contains("export MY_VAR='hello world'"), "cmd: {cmd}");
}

#[tokio::test]
async fn execute_with_cwd_prepends_cd() {
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-cwd"}"#.to_string()),
            (
                200,
                r#"{"daemon":{"stdout":"__OI_CVM_EXIT__:0\n","exit_code":0}}"#.to_string(),
            ),
        ],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let spec = CommandSpec::new("ls").with_cwd("/work");
    let policy = SandboxPolicy::full_access();
    mgr.execute(&spec, &policy).await.expect("execute");
    let requests = server.await.expect("server");
    let cmd = json_body(&requests[1])["command"].as_str().unwrap().to_string();
    assert!(cmd.contains("cd '/work' &&"), "cmd: {cmd}");
}

#[tokio::test]
async fn execute_with_timeout_wraps_in_timeout() {
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"sbx-to"}"#.to_string()),
            (
                200,
                r#"{"daemon":{"stdout":"__OI_CVM_EXIT__:0\n","exit_code":0}}"#.to_string(),
            ),
        ],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let spec = CommandSpec::new("sleep").with_args(vec!["10".to_string()]).with_timeout_ms(5000);
    let policy = SandboxPolicy::full_access();
    mgr.execute(&spec, &policy).await.expect("execute");
    let requests = server.await.expect("server");
    let cmd = json_body(&requests[1])["command"].as_str().unwrap().to_string();
    assert!(cmd.contains("timeout 5 "), "cmd: {cmd}");
}

#[tokio::test]
async fn write_file_base64_encodes_and_mkdirs_parent() {
    let content: Vec<u8> = b"tab\there\temoji \xf0\x9f\x98\x80\n".to_vec();
    let encoded = openinterpreter_chronovm_sandbox::client::encode_base64(&content);
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            r#"{"daemon":{"stdout":"__OI_CVM_EXIT__:0\n","exit_code":0}}"#.to_string(),
        )],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    mgr.write_file("vm-file", "/work/nested/data.bin", &content)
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
    let encoded = openinterpreter_chronovm_sandbox::client::encode_base64(&content);
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            format!(r#"{{"daemon":{{"stdout":"{encoded}\n__OI_CVM_EXIT__:0\n"}}}}"#),
        )],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let decoded = mgr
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
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let err = mgr
        .read_file("vm-file", "/missing")
        .await
        .unwrap_err();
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
    let ckpt = mgr.checkpoint("vm-ckpt").await.expect("checkpoint");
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
        let ckpt = mgr.checkpoint("vm-x").await.expect("checkpoint");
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
    let forked = mgr.fork("ckpt-42", 2, 2048).await.expect("fork");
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
    mgr.sleep("vm-sleep").await.expect("sleep");
    mgr.wake("vm-wake").await.expect("wake");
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
    let (base_url, _server) = mock_server(
        0,
        vec![],
    )
    .await;
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");
    let destroyed = mgr.destroy_active().await.expect("destroy_active");
    assert!(!destroyed);
}

#[tokio::test]
async fn full_lifecycle_create_exec_checkpoint_fork_sleep_wake_destroy() {
    // 8 requests total:
    // 1. create (ensure_sandbox)
    // 2. exec (execute)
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
                r#"{"daemon":{"stdout":"__OI_CVM_EXIT__:0\n","exit_code":0}}"#.to_string(),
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
    let mgr = ChronoVmSandboxManager::new(test_cfg(&base_url)).expect("manager");

    // 1. ensure + 2. execute
    let spec = CommandSpec::new("echo").with_args(vec!["hi".to_string()]);
    let policy = SandboxPolicy::full_access();
    let out = mgr.execute(&spec, &policy).await.expect("execute");
    assert_eq!(out.exit_code, 0);
    assert_eq!(out.sandbox_id, "sbx-life");

    // 3. checkpoint
    let ckpt = mgr.checkpoint("sbx-life").await.expect("checkpoint");
    assert_eq!(ckpt, "ckpt-life");

    // 4. fork
    let forked = mgr.fork(&ckpt, 2, 2048).await.expect("fork");
    assert_eq!(forked, "sbx-fork");

    // 5-6. sleep + wake
    mgr.sleep("sbx-life").await.expect("sleep");
    mgr.wake("sbx-life").await.expect("wake");

    // 7-8. destroy both
    mgr.destroy("sbx-life").await.expect("destroy");
    mgr.destroy("sbx-fork").await.expect("destroy");

    let requests = server.await.expect("server");
    assert_eq!(requests.len(), 8);
}