// Integration tests: pure helpers + a local TcpListener mock HTTP server
// exercising the full ChronoVM Edge wire contract. No external deps.

use std::collections::BTreeMap;
use std::path::PathBuf;

use agent_of_empires_sandbox_chronovm::backend::ChronoVmSandboxBackend;
use agent_of_empires_sandbox_chronovm::client::{
    build_wrapped_command, decode_base64_lenient, encode_base64, extract_exit_code,
    render_command_line, render_env_prefix, shell_quote, valid_env_key, ChronoVmConfig,
    CreateSandboxRequest, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_SANDBOX_PREFIX,
    DEFAULT_TEMPLATE, DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
};
use agent_of_empires_sandbox_chronovm::error::ChronoVmError;
use agent_of_empires_sandbox_chronovm::types::{ExecOutput, PreparedLaunch, ResolvedLaunch, SandboxBackend};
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

fn launch(program: &str, args: &[&str], cwd: &str) -> ResolvedLaunch {
    ResolvedLaunch {
        program: PathBuf::from(program),
        args: args.iter().map(|s| s.to_string()).collect(),
        cwd: PathBuf::from(cwd),
        env: BTreeMap::new(),
    }
}

// =====================================================================
// Pure helper tests (no network)
// =====================================================================

#[test]
fn backend_name_is_chronovm() {
    let backend = ChronoVmSandboxBackend::new(test_cfg("https://chronovm.com")).expect("backend");
    assert_eq!(backend.name(), "chronovm");
    fn assert_backend<T: SandboxBackend + ?Sized>() {}
    assert_backend::<ChronoVmSandboxBackend>();
}

#[test]
fn config_defaults_and_trailing_slash_normalization() {
    let cfg = ChronoVmConfig::new("https://example.com///", "key");
    assert_eq!(cfg.base_url, "https://example.com");
    assert_eq!(cfg.template, DEFAULT_TEMPLATE);
    assert_eq!(cfg.vcpus, DEFAULT_VCPUS);
    assert_eq!(cfg.mem_mib, DEFAULT_MEM_MIB);
    assert_eq!(DEFAULT_BASE_URL, "https://chronovm.com");
    assert_eq!(DEFAULT_TEMPLATE, "coding-agent");
    assert_eq!(DEFAULT_VCPUS, 4);
    assert_eq!(DEFAULT_MEM_MIB, 4096);
    assert_eq!(DEFAULT_SANDBOX_PREFIX, "aoe-sandbox-");
}

#[test]
fn shell_quote_escapes_single_quotes() {
    assert_eq!(shell_quote("hello"), "'hello'");
    assert_eq!(shell_quote("it's"), r#"'it'\''s'"#);
    assert_eq!(shell_quote(""), "''");
    assert_eq!(shell_quote("a'b"), r#"'a'\''b'"#);
}

#[test]
fn env_key_validation() {
    assert!(valid_env_key("FOO"));
    assert!(valid_env_key("_FOO9"));
    assert!(!valid_env_key("BAD-KEY"));
    assert!(!valid_env_key("9LEADING"));
    assert!(!valid_env_key(""));
    assert!(!valid_env_key("HAS SPACE"));
}

#[test]
fn env_prefix_is_sorted_and_injection_safe() {
    let mut env = BTreeMap::new();
    env.insert("ZED".to_string(), "z'value".to_string());
    env.insert("ALPHA".to_string(), "a value".to_string());
    // BTreeMap is already sorted, but invalid keys must still be skipped.
    let prefix = render_env_prefix(&env);
    assert_eq!(prefix, "export ALPHA='a value';export ZED='z'\\''value';");
}

#[test]
fn wrapped_command_has_sentinel_footer() {
    let env = BTreeMap::new();
    let wrapped = build_wrapped_command("echo hi", &env);
    assert!(wrapped.starts_with("(echo hi)"));
    assert!(wrapped.contains(&format!("printf '\\n{EXIT_SENTINEL_PREFIX}%s\\n' \"$__rc\"")));
}

#[test]
fn render_command_line_quotes_every_token() {
    let line = render_command_line(
        &PathBuf::from("/usr/bin/my prog"),
        &["a b".to_string(), "it's".to_string()],
    );
    assert_eq!(line, "'/usr/bin/my prog' 'a b' 'it'\\''s'");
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
fn aoe_exit_takes_precedence_over_cmd_done() {
    let raw = "boom\n__AOE_CVM_EXIT__:7\n__CMD_DONE__:0\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(clean, "boom\n");
    assert_eq!(code, 7);
}

#[test]
fn base64_round_trip_handles_tabs_and_non_ascii() {
    let payload = "tab\there\tnon-ascii: \u{e9}\u{4e2d}\u{1f600}\n".as_bytes().to_vec();
    let encoded = encode_base64(&payload);
    let decoded = decode_base64_lenient(&encoded).expect("decode");
    assert_eq!(decoded, payload);

    // Lenient decoding tolerates embedded newlines and trailing whitespace.
    let wrapped = format!("{encoded}\n\n  ");
    assert_eq!(decode_base64_lenient(&wrapped).expect("decode wrapped"), payload);

    // Empty payload decodes to empty bytes.
    assert_eq!(decode_base64_lenient("").expect("empty"), Vec::<u8>::new());
}

#[test]
fn prepare_rejects_empty_program() {
    let backend = ChronoVmSandboxBackend::new(test_cfg("https://chronovm.com")).expect("backend");
    let bad = ResolvedLaunch {
        program: PathBuf::new(),
        args: vec![],
        cwd: PathBuf::from("/work"),
        env: BTreeMap::new(),
    };
    let err = backend.prepare(&bad).unwrap_err();
    assert!(matches!(err, ChronoVmError::InvalidLaunch(_)));
    assert!(err.to_string().contains("empty"));
}

#[test]
fn prepare_injects_chronovm_env_and_preserves_user_env() {
    let backend = ChronoVmSandboxBackend::new(test_cfg("https://chronovm.com")).expect("backend");
    let mut user_env = BTreeMap::new();
    user_env.insert("MY_VAR".to_string(), "kept".to_string());
    let good = launch("/usr/bin/python3", &["-c", "print(1)"], "/work");
    let mut good = good;
    good.env = user_env;

    let prepared = backend.prepare(&good).expect("prepare");
    assert_eq!(prepared.program, PathBuf::from("/usr/bin/python3"));
    assert_eq!(prepared.args, vec!["-c".to_string(), "print(1)".to_string()]);
    assert_eq!(prepared.cwd, PathBuf::from("/work"));
    assert_eq!(prepared.env.get("MY_VAR").map(String::as_str), Some("kept"));
    assert_eq!(
        prepared.env.get("CHRONOVM_BASE_URL").map(String::as_str),
        Some("https://chronovm.com")
    );
    assert_eq!(
        prepared.env.get("CHRONOVM_TEMPLATE").map(String::as_str),
        Some("coding-agent")
    );
    assert_eq!(
        prepared.env.get("CHRONOVM_VCPUS").map(String::as_str),
        Some("4")
    );
    assert_eq!(
        prepared.env.get("CHRONOVM_MEM_MIB").map(String::as_str),
        Some("4096")
    );
    assert_eq!(
        prepared.env.get("CHRONOVM_REMOTE_CWD").map(String::as_str),
        Some("/work")
    );
    assert_eq!(
        prepared.env.get("CHRONOVM_SANDBOX_PREFIX").map(String::as_str),
        Some("aoe-sandbox-")
    );
}

#[test]
fn prepare_round_trips_through_serde() {
    let backend = ChronoVmSandboxBackend::new(test_cfg("https://chronovm.com")).expect("backend");
    let good = launch("/bin/echo", &["hi"], "/work");
    let prepared: PreparedLaunch = backend.prepare(&good).expect("prepare");
    let json = serde_json::to_string(&prepared).expect("serialize");
    let back: PreparedLaunch = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, prepared);
}

#[test]
fn prepare_rejects_invalid_env_key() {
    let backend = ChronoVmSandboxBackend::new(test_cfg("https://chronovm.com")).expect("backend");
    let mut env = BTreeMap::new();
    env.insert("BAD-KEY".to_string(), "v".to_string());
    let good = ResolvedLaunch {
        program: PathBuf::from("/bin/true"),
        args: vec![],
        cwd: PathBuf::from("/work"),
        env,
    };
    let err = backend.prepare(&good).unwrap_err();
    assert!(matches!(err, ChronoVmError::InvalidLaunch(_)));
    assert!(err.to_string().contains("BAD-KEY"));
}

#[test]
fn missing_api_key_error_renders_env_var() {
    let err = ChronoVmError::MissingApiKey;
    assert!(err.to_string().contains("CHRONOVM_API_KEY"));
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
    let backend = ChronoVmSandboxBackend::new(test_cfg(&base_url)).expect("backend");
    let req = CreateSandboxRequest {
        template: "coding-agent".to_string(),
        vcpus: 4,
        mem_mib: 4096,
    };
    let id = backend.create_sandbox(&req).await.expect("create");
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
    let backend = ChronoVmSandboxBackend::new(test_cfg(&base_url)).expect("backend");
    let req = CreateSandboxRequest {
        template: "coding-agent".to_string(),
        vcpus: 4,
        mem_mib: 4096,
    };
    assert_eq!(backend.create_sandbox(&req).await.unwrap(), "vm-nested");
    server.await.unwrap();
}

#[tokio::test]
async fn exec_uses_command_field_not_cmd() {
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            r#"{"daemon":{"stdout":"__AOE_CVM_EXIT__:0\n"}}"#.to_string(),
        )],
    )
    .await;
    let backend = ChronoVmSandboxBackend::new(test_cfg(&base_url)).expect("backend");
    let env = BTreeMap::new();
    backend
        .exec("vm-cmd", "ls -la", None, &env)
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
    let backend = ChronoVmSandboxBackend::new(test_cfg(&base_url)).expect("backend");
    let env = BTreeMap::new();
    let out = backend
        .exec("vm-exec", "echo real output", None, &env)
        .await
        .expect("exec");
    assert_eq!(out.stdout, "real output\n");
    assert_eq!(out.stderr, "warn\n");
    assert_eq!(out.exit_code, 0);
    assert_eq!(out.sandbox_id, "vm-exec");
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn exec_prefers_clean_stdout_then_stdout() {
    // clean_stdout wins over daemon.stdout.
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            r#"{"daemon":{"clean_stdout":"clean\n","stdout":"raw\n"}}"#.to_string(),
        )],
    )
    .await;
    let backend = ChronoVmSandboxBackend::new(test_cfg(&base_url)).expect("backend");
    let out = backend
        .exec("vm-pref", "run", None, &BTreeMap::new())
        .await
        .expect("exec");
    assert_eq!(out.stdout, "clean\n");
    let _ = server.await.expect("server");

    // daemon.stdout is used when clean_stdout is absent.
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            r#"{"daemon":{"stdout":"raw only\n"}}"#.to_string(),
        )],
    )
    .await;
    let backend = ChronoVmSandboxBackend::new(test_cfg(&base_url)).expect("backend");
    let out = backend
        .exec("vm-fallback", "run", None, &BTreeMap::new())
        .await
        .expect("exec");
    assert_eq!(out.stdout, "raw only\n");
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
    let backend = ChronoVmSandboxBackend::new(test_cfg(&base_url)).expect("backend");
    let out = backend
        .exec("vm-top", "fail", None, &BTreeMap::new())
        .await
        .expect("exec");
    assert_eq!(out.stdout, "top level\n");
    assert_eq!(out.exit_code, 5);
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn exec_sentinel_precedence_over_daemon_exit_code() {
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            r#"{"daemon":{"stdout":"boom\n__AOE_CVM_EXIT__:13\n__CMD_DONE__:0\n","exit_code":0}}"#
                .to_string(),
        )],
    )
    .await;
    let backend = ChronoVmSandboxBackend::new(test_cfg(&base_url)).expect("backend");
    let out = backend
        .exec("vm-prec", "fail", None, &BTreeMap::new())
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
    let backend = ChronoVmSandboxBackend::new(test_cfg(&base_url)).expect("backend");
    let out = backend
        .exec("vm-daemon", "ok", None, &BTreeMap::new())
        .await
        .expect("exec");
    assert_eq!(out.exit_code, 3);
    assert_eq!(out.stdout, "plain output\n");
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn exec_injects_env_and_cwd_safely() {
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            r#"{"daemon":{"stdout":"__AOE_CVM_EXIT__:0\n"}}"#.to_string(),
        )],
    )
    .await;
    let backend = ChronoVmSandboxBackend::new(test_cfg(&base_url)).expect("backend");
    let mut env = BTreeMap::new();
    env.insert("ZED".to_string(), "z".to_string());
    env.insert("ALPHA".to_string(), "a'b".to_string());
    backend
        .exec("vm-env", "run", Some("/work dir"), &env)
        .await
        .expect("exec");
    let requests = server.await.expect("server");
    let command = json_body(&requests[0])["command"].as_str().unwrap().to_string();
    assert!(command.contains("cd '/work dir' && "));
    assert!(command.contains("export ALPHA='a'\\''b';"));
    assert!(command.contains("export ZED='z';"));
}

#[tokio::test]
async fn run_launch_lazy_provisions_then_reuses_sandbox() {
    let (base_url, server) = mock_server(
        3,
        vec![
            (200, r#"{"vm_id":"vm-lazy"}"#.to_string()),
            (
                200,
                r#"{"daemon":{"stdout":"first\n__AOE_CVM_EXIT__:0\n"}}"#.to_string(),
            ),
            (
                200,
                r#"{"daemon":{"stdout":"second\n__AOE_CVM_EXIT__:0\n"}}"#.to_string(),
            ),
        ],
    )
    .await;
    let backend = ChronoVmSandboxBackend::new(test_cfg(&base_url)).expect("backend");

    let l1 = launch("/usr/bin/echo", &["first"], "/work");
    let out1 = backend.run_launch(&l1).await.expect("run 1");
    assert_eq!(out1.stdout, "first\n");
    assert_eq!(out1.sandbox_id, "vm-lazy");

    let l2 = launch("/usr/bin/echo", &["second"], "/work");
    let out2 = backend.run_launch(&l2).await.expect("run 2");
    assert_eq!(out2.stdout, "second\n");

    assert_eq!(backend.active_sandbox_id().as_deref(), Some("vm-lazy"));
    let requests = server.await.expect("server");
    assert_eq!(requests.len(), 3);
    // Exactly one create call for two runs.
    assert_eq!(requests.iter().filter(|r| r.path == "/edge/v1/sandboxes").count(), 1);
    assert_eq!(requests[1].path, "/edge/v1/sandboxes/vm-lazy/exec");
    assert_eq!(requests[2].path, "/edge/v1/sandboxes/vm-lazy/exec");
}

#[tokio::test]
async fn run_launch_shell_escapes_program_and_args() {
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"vm_id":"vm-escape"}"#.to_string()),
            (200, r#"{"daemon":{"stdout":"__AOE_CVM_EXIT__:0\n"}}"#.to_string()),
        ],
    )
    .await;
    let backend = ChronoVmSandboxBackend::new(test_cfg(&base_url)).expect("backend");
    let l = launch("/bin/my prog", &["arg with'quote"], "/work");
    backend.run_launch(&l).await.expect("run");
    let requests = server.await.expect("server");
    let command = json_body(&requests[1])["command"].as_str().unwrap().to_string();
    assert!(command.contains("'/bin/my prog'"));
    assert!(command.contains(r"'arg with'\''quote'"));
}

#[tokio::test]
async fn file_round_trip_is_lossless_for_tabs_and_emoji() {
    let content: Vec<u8> = b"tab\there\temoji \xf0\x9f\x98\x80 \xe4\xb8\xad\n".to_vec();
    let encoded = encode_base64(&content);

    // write_file: write -> read-back verify (2 requests).
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"daemon":{"stdout":"__AOE_CVM_EXIT__:0\n"}}"#.to_string()),
            (
                200,
                format!(r#"{{"daemon":{{"stdout":"{encoded}\n__AOE_CVM_EXIT__:0\n"}}}}"#),
            ),
        ],
    )
    .await;
    let backend = ChronoVmSandboxBackend::new(test_cfg(&base_url)).expect("backend");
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
        vec![
            (
                200,
                format!(r#"{{"daemon":{{"stdout":"{encoded}\n__AOE_CVM_EXIT__:0\n"}}}}"#),
            ),
        ],
    )
    .await;
    let backend = ChronoVmSandboxBackend::new(test_cfg(&base_url)).expect("backend");
    let decoded = backend.read_file("vm-file", "/work/data.bin").await.expect("read_file");
    assert_eq!(decoded, content);
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn read_file_str_decodes_utf8() {
    let content = "héllo \u{1f600} 世界\n";
    let encoded = encode_base64(content.as_bytes());
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            format!(r#"{{"daemon":{{"stdout":"{encoded}\n__AOE_CVM_EXIT__:0\n"}}}}"#),
        )],
    )
    .await;
    let backend = ChronoVmSandboxBackend::new(test_cfg(&base_url)).expect("backend");
    let text = backend
        .read_file_str("vm-utf8", "/work/f.txt")
        .await
        .expect("read_file_str");
    assert_eq!(text, content);
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn write_file_reports_read_back_mismatch() {
    let content = b"expected bytes".to_vec();
    let wrong = encode_base64(b"WRONG");
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"daemon":{"stdout":"__AOE_CVM_EXIT__:0\n"}}"#.to_string()),
            (200, format!(r#"{{"daemon":{{"stdout":"{wrong}\n__AOE_CVM_EXIT__:0\n"}}}}"#)),
        ],
    )
    .await;
    let backend = ChronoVmSandboxBackend::new(test_cfg(&base_url)).expect("backend");
    let err = backend
        .write_file("vm-mismatch", "/work/f.bin", &content)
        .await
        .unwrap_err();
    assert!(matches!(err, ChronoVmError::Remote { operation: "write_file", .. }));
    assert!(err.to_string().contains("mismatch"));
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn checkpoint_posts_singular_path_with_empty_body() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"daemon":{"ckpt_id":"ckpt-77"}}"#.to_string())],
    )
    .await;
    let backend = ChronoVmSandboxBackend::new(test_cfg(&base_url)).expect("backend");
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
        let backend = ChronoVmSandboxBackend::new(test_cfg(&base_url)).expect("backend");
        let ckpt = backend.checkpoint("vm-x").await.expect("checkpoint");
        assert!(ckpt.starts_with("top-"), "got {ckpt}");
        server.await.unwrap();
    }
}

#[tokio::test]
async fn checkpoint_missing_id_errors() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"unrelated":true}"#.to_string())],
    )
    .await;
    let backend = ChronoVmSandboxBackend::new(test_cfg(&base_url)).expect("backend");
    let err = backend.checkpoint("vm-x").await.unwrap_err();
    assert!(matches!(err, ChronoVmError::Decode { operation: "checkpoint", .. }));
    server.await.unwrap();
}

#[tokio::test]
async fn fork_passes_checkpoint_id_as_template() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"vm_id":"vm-forked"}"#.to_string())],
    )
    .await;
    let backend = ChronoVmSandboxBackend::new(test_cfg(&base_url)).expect("backend");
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
async fn fork_defaults_to_config_sizing() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"vm_id":"vm-forked-d"}"#.to_string())],
    )
    .await;
    let backend = ChronoVmSandboxBackend::new(test_cfg(&base_url)).expect("backend");
    backend.fork("ckpt-9", None, None).await.expect("fork");
    let requests = server.await.expect("server");
    let body = json_body(&requests[0]);
    assert_eq!(body["vcpus"], DEFAULT_VCPUS);
    assert_eq!(body["mem_mib"], DEFAULT_MEM_MIB);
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
    let backend = ChronoVmSandboxBackend::new(test_cfg(&base_url)).expect("backend");
    backend.sleep("vm-idle").await.expect("sleep");
    backend.wake("vm-idle").await.expect("wake");
    let requests = server.await.expect("server");
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].path, "/edge/v1/sandboxes/vm-idle/sleep");
    assert_eq!(json_body(&requests[0]), serde_json::json!({}));
    assert_eq!(requests[1].method, "POST");
    assert_eq!(requests[1].path, "/edge/v1/sandboxes/vm-idle/wake");
    assert_eq!(json_body(&requests[1]), serde_json::json!({}));
}

#[tokio::test]
async fn destroy_is_idempotent_on_404_and_clears_active_state() {
    let (base_url, server) = mock_server(
        3,
        vec![
            (200, r#"{"vm_id":"vm-gone"}"#.to_string()),
            (200, r#"{"daemon":{"stdout":"__AOE_CVM_EXIT__:0\n"}}"#.to_string()),
            (404, r#"{"error":"not found"}"#.to_string()),
        ],
    )
    .await;
    let backend = ChronoVmSandboxBackend::new(test_cfg(&base_url)).expect("backend");
    // Lazy-provision an active sandbox via run_launch.
    let l = launch("/bin/true", &[], "/work");
    backend.run_launch(&l).await.expect("run");
    assert_eq!(backend.active_sandbox_id().as_deref(), Some("vm-gone"));

    backend.destroy("vm-gone").await.expect("destroy on 404");
    assert_eq!(backend.active_sandbox_id(), None);
    let requests = server.await.expect("server");
    assert_eq!(requests[2].method, "DELETE");
    assert_eq!(requests[2].path, "/edge/v1/sandboxes/vm-gone");
}

#[tokio::test]
async fn destroy_active_requires_provisioned_sandbox() {
    let backend = ChronoVmSandboxBackend::new(test_cfg("http://127.0.0.1:1")).expect("backend");
    let err = backend.destroy_active().await.unwrap_err();
    assert!(matches!(err, ChronoVmError::NoActiveSandbox));
}

#[tokio::test]
async fn destroy_active_destroys_tracked_sandbox() {
    let (base_url, server) = mock_server(
        3,
        vec![
            (200, r#"{"vm_id":"vm-track"}"#.to_string()),
            (200, r#"{"daemon":{"stdout":"__AOE_CVM_EXIT__:0\n"}}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
        ],
    )
    .await;
    let backend = ChronoVmSandboxBackend::new(test_cfg(&base_url)).expect("backend");
    let l = launch("/bin/true", &[], "/work");
    backend.run_launch(&l).await.expect("run");
    backend.destroy_active().await.expect("destroy_active");
    assert_eq!(backend.active_sandbox_id(), None);
    let requests = server.await.expect("server");
    assert_eq!(requests[2].method, "DELETE");
    assert_eq!(requests[2].path, "/edge/v1/sandboxes/vm-track");
}

#[tokio::test]
async fn http_error_propagates_with_status_and_body() {
    let (base_url, server) = mock_server(
        1,
        vec![(503, r#"{"error":"upstream busy"}"#.to_string())],
    )
    .await;
    let backend = ChronoVmSandboxBackend::new(test_cfg(&base_url)).expect("backend");
    let req = CreateSandboxRequest {
        template: "coding-agent".to_string(),
        vcpus: 4,
        mem_mib: 4096,
    };
    let err = backend.create_sandbox(&req).await.unwrap_err();
    match &err {
        ChronoVmError::Remote { operation, message } => {
            assert_eq!(*operation, "create sandbox");
            assert!(message.contains("503"), "message: {message}");
            assert!(message.contains("upstream busy"), "message: {message}");
        }
        other => panic!("unexpected error: {other:?}"),
    }
    server.await.unwrap();
}

#[tokio::test]
async fn create_response_missing_id_errors() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"unrelated":true}"#.to_string())],
    )
    .await;
    let backend = ChronoVmSandboxBackend::new(test_cfg(&base_url)).expect("backend");
    let req = CreateSandboxRequest {
        template: "coding-agent".to_string(),
        vcpus: 4,
        mem_mib: 4096,
    };
    let err = backend.create_sandbox(&req).await.unwrap_err();
    assert!(matches!(err, ChronoVmError::Decode { operation: "create sandbox", .. }));
    assert!(err.to_string().contains("vm_id"));
    server.await.unwrap();
}

#[tokio::test]
async fn exec_output_struct_shape() {
    let out = ExecOutput {
        stdout: "ok\n".to_string(),
        stderr: String::new(),
        exit_code: 0,
        sandbox_id: "vm-1".to_string(),
    };
    assert_eq!(out.exit_code, 0);
    assert_eq!(out.sandbox_id, "vm-1");
}