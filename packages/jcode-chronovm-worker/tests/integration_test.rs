// Integration tests: pure helpers + a local TcpListener mock HTTP server
// exercising the full ChronoVM Edge wire contract through the NDJSON worker
// protocol. No external deps beyond tokio.

use jcode_chronovm_worker::client::{
    build_command_with_timeout, build_read_file_script, build_wrapped_command,
    build_write_file_script, decode_base64_lenient, encode_base64, extract_exit_code, shell_quote,
    ChronoVmConfig, CreateSandboxRequest, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE,
    DEFAULT_VCPUS, DEFAULT_WORKDIR, EXIT_SENTINEL_PREFIX,
};
use jcode_chronovm_worker::protocol::{
    is_routed_tool, RemoteHookOutcome, SessionWorkerConfig, WorkerAction, WorkerEnvInfo,
    WorkerRequest, WorkerResponse, ENV_NAME_ENV, ROUTED_TOOLS, WORKDIR_ENV, WORKER_ENV,
};
use jcode_chronovm_worker::{ChronoVmJcodeWorker, Error};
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
        format!(r#"{{"daemon":{{"stdout":"{stdout}\n__JCODE_CVM_EXIT__:0\n","exit_code":0}}}}"#),
    )
}

fn create_response(vm_id: &str) -> (u16, String) {
    (200, format!(r#"{{"vm_id":"{vm_id}"}}"#))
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
    assert_eq!(DEFAULT_WORKDIR, "/work");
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
fn jcode_exit_takes_precedence_over_cmd_done() {
    let raw = "boom\n__JCODE_CVM_EXIT__:7\n__CMD_DONE__:0\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(clean, "boom\n");
    assert_eq!(code, 7);
}

#[test]
fn sentinel_prefix_constant_is_jcode_cvm_exit() {
    assert_eq!(EXIT_SENTINEL_PREFIX, "__JCODE_CVM_EXIT__:");
}

#[test]
fn wrapped_command_uses_percent_s_not_literal_var() {
    let wrapped = build_wrapped_command("echo hi");
    // The printf format MUST use %s (shell interpolates), never the raw
    // variable inside single quotes.
    assert!(wrapped.contains("__JCODE_CVM_EXIT__:%s"), "wrapped: {wrapped}");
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
fn command_with_timeout_puts_timeout_before_cd() {
    let cmd = build_command_with_timeout("ls", Some("/work"), Some(30));
    // `timeout` MUST come BEFORE `cd` and wrap `cd && cmd` inside `sh -c`.
    assert!(cmd.starts_with("timeout 30 sh -c "), "cmd: {cmd}");
    assert!(cmd.contains("cd ") && cmd.contains("/work") && cmd.contains("&& ls"), "cmd: {cmd}");

    // No timeout, with cwd.
    let cmd2 = build_command_with_timeout("ls", Some("/work"), None);
    assert!(!cmd2.contains("timeout"), "cmd2: {cmd2}");
    assert!(cmd2.contains("cd '/work' && ls"), "cmd2: {cmd2}");

    // No cwd.
    let cmd3 = build_command_with_timeout("ls", None, Some(5));
    assert!(cmd3.starts_with("timeout 5 sh -c "), "cmd3: {cmd3}");
    assert!(!cmd3.contains("cd "), "cmd3: {cmd3}");
}

#[test]
fn jcode_protocol_constants_match_upstream() {
    assert_eq!(WORKER_ENV, "JCODE_EXEC_WORKER");
    assert_eq!(WORKDIR_ENV, "JCODE_EXEC_WORKDIR");
    assert_eq!(ENV_NAME_ENV, "JCODE_EXEC_ENV_NAME");
    assert_eq!(
        ROUTED_TOOLS,
        &["bash", "read", "write", "edit", "apply_patch", "agentgrep"]
    );
}

#[test]
fn is_routed_tool_covers_every_routed_name() {
    for tool in ["bash", "read", "write", "edit", "apply_patch", "agentgrep"] {
        assert!(is_routed_tool(tool), "{tool} must be routed");
    }
    assert!(!is_routed_tool("grep"));
    assert!(!is_routed_tool(""));
    assert!(!is_routed_tool("Bash"));
}

#[test]
fn session_worker_config_roundtrip() {
    let cfg = SessionWorkerConfig {
        command: "chronovm-jcode-worker".to_string(),
        working_dir: Some(PathBuf::from("/work")),
    };
    let json = serde_json::to_string(&cfg).expect("serialize");
    let back: SessionWorkerConfig = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, cfg);
}

#[test]
fn session_worker_config_optional_working_dir() {
    let cfg = SessionWorkerConfig {
        command: "worker".to_string(),
        working_dir: None,
    };
    let json = serde_json::to_string(&cfg).expect("serialize");
    assert!(json.contains("\"command\":\"worker\""));
    let back: SessionWorkerConfig = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back.working_dir, None);
}

#[test]
fn worker_env_info_roundtrip() {
    let info = WorkerEnvInfo {
        os: "linux".to_string(),
        arch: "x86_64".to_string(),
        hostname: Some("sbx-abc".to_string()),
        working_dir: Some(PathBuf::from("/work")),
        git_branch: Some("main".to_string()),
    };
    let json = serde_json::to_string(&info).expect("serialize");
    let back: WorkerEnvInfo = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, info);
}

#[test]
fn remote_hook_outcome_roundtrip() {
    let out = RemoteHookOutcome {
        exit_code: 0,
        stdout: "hello\n".to_string(),
        stderr: String::new(),
        timed_out: false,
    };
    let json = serde_json::to_string(&out).expect("serialize");
    let back: RemoteHookOutcome = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, out);
}

#[test]
fn worker_response_success_serialization() {
    let resp = WorkerResponse::success(
        Some("req-1".to_string()),
        serde_json::json!({"exit_code": 0}),
    );
    let line = resp.to_ndjson_line().expect("serialize");
    assert!(line.contains("\"id\":\"req-1\""));
    assert!(line.contains("\"ok\":true"));
    assert!(line.contains("\"exit_code\":0"));
}

#[test]
fn worker_response_failure_serialization() {
    let resp = WorkerResponse::failure(Some("req-2".to_string()), "boom");
    let line = resp.to_ndjson_line().expect("serialize");
    assert!(line.contains("\"ok\":false"));
    assert!(line.contains("\"error\":\"boom\""));
}

#[test]
fn worker_request_deserializes_probe_env() {
    let line = r#"{"id":"r1","action":"probeEnv"}"#;
    let req: WorkerRequest = serde_json::from_str(line).expect("deserialize");
    assert_eq!(req.id.as_deref(), Some("r1"));
    assert_eq!(req.action, WorkerAction::ProbeEnv);
}

#[test]
fn worker_request_deserializes_run_hook() {
    let line = r#"{"id":"r2","action":"runHook","command":"echo hi","working_dir":"/work","timeout_secs":30}"#;
    let req: WorkerRequest = serde_json::from_str(line).expect("deserialize");
    match req.action {
        WorkerAction::RunHook {
            command,
            working_dir,
            timeout_secs,
        } => {
            assert_eq!(command, "echo hi");
            assert_eq!(working_dir, Some(PathBuf::from("/work")));
            assert_eq!(timeout_secs, Some(30));
        }
        _ => panic!("expected RunHook"),
    }
}

#[test]
fn worker_request_deserializes_call_tool() {
    let line = r#"{"id":"r3","action":"callTool","tool":"bash","input":{"command":"ls"}}"#;
    let req: WorkerRequest = serde_json::from_str(line).expect("deserialize");
    match req.action {
        WorkerAction::CallTool { tool, input } => {
            assert_eq!(tool, "bash");
            assert_eq!(input.get("command").and_then(|v| v.as_str()), Some("ls"));
        }
        _ => panic!("expected CallTool"),
    }
}

#[test]
fn worker_request_deserializes_checkpoint_fork_sleep_wake_shutdown() {
    for (action, expected) in [
        ("checkpoint", WorkerAction::Checkpoint),
        ("fork", WorkerAction::Fork),
        ("sleep", WorkerAction::Sleep),
        ("wake", WorkerAction::Wake),
        ("shutdown", WorkerAction::Shutdown),
    ] {
        let line = format!(r#"{{"action":"{action}"}}"#);
        let req: WorkerRequest = serde_json::from_str(&line).expect("deserialize");
        assert_eq!(req.action, expected);
    }
}

// =====================================================================
// Mock HTTP server tests (wire contracts)
// =====================================================================

#[tokio::test]
async fn probe_env_boots_sandbox_and_gathers_info() {
    // 2 requests: create + exec (probe script).
    let (base_url, server) = mock_server(
        2,
        vec![
            create_response("sbx-probe"),
            (
                200,
                r#"{"daemon":{"stdout":"OS=Linux\nARCH=x86_64\nHOSTNAME=sbx-probe\nWORKDIR=/work\nGIT_BRANCH=main\n__JCODE_CVM_EXIT__:0\n","exit_code":0}}"#
                    .to_string(),
            ),
        ],
    )
    .await;
    let worker = ChronoVmJcodeWorker::new(test_cfg(&base_url)).expect("worker");
    let resp = worker
        .handle_ndjson_line(r#"{"id":"r1","action":"probeEnv"}"#)
        .await;
    assert!(resp.ok, "resp: {resp:?}");
    let result = resp.result.expect("result");
    assert_eq!(result["os"], "Linux");
    assert_eq!(result["arch"], "x86_64");
    assert_eq!(result["hostname"], "sbx-probe");
    assert_eq!(result["git_branch"], "main");

    let requests = server.await.expect("server");
    assert_eq!(requests[0].path, "/edge/v1/sandboxes");
    assert_eq!(requests[0].authorization, "Bearer cvm_test_key");
    assert_eq!(requests[1].path, "/edge/v1/sandboxes/sbx-probe/exec");
}

#[tokio::test]
async fn run_hook_executes_command_and_returns_outcome() {
    // 2 requests: create + exec.
    let (base_url, server) = mock_server(
        2,
        vec![
            create_response("sbx-hook"),
            ok_exec("hello from hook"),
        ],
    )
    .await;
    let worker = ChronoVmJcodeWorker::new(test_cfg(&base_url)).expect("worker");
    let resp = worker
        .handle_ndjson_line(
            r#"{"id":"r1","action":"runHook","command":"echo hello from hook"}"#,
        )
        .await;
    assert!(resp.ok, "resp: {resp:?}");
    let result = resp.result.expect("result");
    assert_eq!(result["exit_code"], 0);
    assert!(result["stdout"].as_str().unwrap().contains("hello from hook"));

    let requests = server.await.expect("server");
    let body = json_body(&requests[1]);
    let command = body["command"].as_str().unwrap();
    assert!(command.contains("echo hello from hook"));
    assert!(command.contains("__JCODE_CVM_EXIT__:%s"));
}

#[tokio::test]
async fn call_tool_bash_routes_to_exec() {
    let (base_url, server) = mock_server(
        2,
        vec![
            create_response("sbx-bash"),
            (
                200,
                r#"{"daemon":{"stdout":"file1\nfile2\n__JCODE_CVM_EXIT__:0\n","exit_code":0}}"#
                    .to_string(),
            ),
        ],
    )
    .await;
    let worker = ChronoVmJcodeWorker::new(test_cfg(&base_url)).expect("worker");
    let resp = worker
        .handle_ndjson_line(
            r#"{"id":"r1","action":"callTool","tool":"bash","input":{"command":"ls"}}"#,
        )
        .await;
    assert!(resp.ok, "resp: {resp:?}");
    let result = resp.result.expect("result");
    assert!(result["stdout"].as_str().unwrap().contains("file1"));
    server.await.expect("server");
}

#[tokio::test]
async fn call_tool_read_round_trips_base64() {
    let content = "line one\nline two\n";
    let encoded = encode_base64(content.as_bytes());
    let (base_url, server) = mock_server(
        2,
        vec![
            create_response("sbx-read"),
            (
                200,
                format!(
                    r#"{{"daemon":{{"stdout":"{encoded}\n__JCODE_CVM_EXIT__:0\n","exit_code":0}}}}"#
                ),
            ),
        ],
    )
    .await;
    let worker = ChronoVmJcodeWorker::new(test_cfg(&base_url)).expect("worker");
    let resp = worker
        .handle_ndjson_line(
            r#"{"id":"r1","action":"callTool","tool":"read","input":{"path":"/work/a.txt"}}"#,
        )
        .await;
    assert!(resp.ok, "resp: {resp:?}");
    let result = resp.result.expect("result");
    assert_eq!(result["content"], content);
    server.await.expect("server");
}

#[tokio::test]
async fn call_tool_write_encodes_base64() {
    let (base_url, server) = mock_server(
        2,
        vec![
            create_response("sbx-write"),
            ok_exec(""),
        ],
    )
    .await;
    let worker = ChronoVmJcodeWorker::new(test_cfg(&base_url)).expect("worker");
    let resp = worker
        .handle_ndjson_line(
            r#"{"id":"r1","action":"callTool","tool":"write","input":{"path":"/work/a.txt","content":"hello"}}"#,
        )
        .await;
    assert!(resp.ok, "resp: {resp:?}");
    let requests = server.await.expect("server");
    let body = json_body(&requests[1]);
    let command = body["command"].as_str().unwrap();
    // The write script should base64-encode "hello" = aGVsbG8=
    assert!(command.contains("aGVsbG8="), "command: {command}");
    assert!(command.contains("mkdir -p"));
    assert!(command.contains("base64 -d"));
}

#[tokio::test]
async fn call_tool_edit_replaces_old_with_new() {
    // edit does: read (base64) -> replace -> write (base64). That's create +
    // read exec + write exec = 3 requests.
    let original = "hello world\n";
    let encoded_orig = encode_base64(original.as_bytes());
    let updated = "hello brave world\n";
    let encoded_new = encode_base64(updated.as_bytes());
    let (base_url, server) = mock_server(
        3,
        vec![
            create_response("sbx-edit"),
            (
                200,
                format!(
                    r#"{{"daemon":{{"stdout":"{encoded_orig}\n__JCODE_CVM_EXIT__:0\n","exit_code":0}}}}"#
                ),
            ),
            ok_exec(""),
        ],
    )
    .await;
    let worker = ChronoVmJcodeWorker::new(test_cfg(&base_url)).expect("worker");
    let resp = worker
        .handle_ndjson_line(
            r#"{"id":"r1","action":"callTool","tool":"edit","input":{"path":"/work/a.txt","old_text":"world","new_text":"brave world"}}"#,
        )
        .await;
    assert!(resp.ok, "resp: {resp:?}");
    let requests = server.await.expect("server");
    // The write command should contain the new base64.
    let body = json_body(&requests[2]);
    let command = body["command"].as_str().unwrap();
    assert!(command.contains(&encoded_new), "command: {command}");
}

#[tokio::test]
async fn call_tool_agentgrep_runs_grep() {
    let (base_url, server) = mock_server(
        2,
        vec![
            create_response("sbx-grep"),
            ok_exec("a.txt:1:match here"),
        ],
    )
    .await;
    let worker = ChronoVmJcodeWorker::new(test_cfg(&base_url)).expect("worker");
    let resp = worker
        .handle_ndjson_line(
            r#"{"id":"r1","action":"callTool","tool":"agentgrep","input":{"pattern":"match","path":"/work"}}"#,
        )
        .await;
    assert!(resp.ok, "resp: {resp:?}");
    let result = resp.result.expect("result");
    assert!(result["output"].as_str().unwrap().contains("match here"));
    server.await.expect("server");
}

#[tokio::test]
async fn call_tool_apply_patch_runs_patch() {
    let (base_url, server) = mock_server(
        2,
        vec![
            create_response("sbx-patch"),
            ok_exec(""),
        ],
    )
    .await;
    let worker = ChronoVmJcodeWorker::new(test_cfg(&base_url)).expect("worker");
    let resp = worker
        .handle_ndjson_line(
            r#"{"id":"r1","action":"callTool","tool":"apply_patch","input":{"patch":"--- a/f\n+++ b/f\n@@ -1 +1 @@\n-old\n+new\n"}}"#,
        )
        .await;
    assert!(resp.ok, "resp: {resp:?}");
    let requests = server.await.expect("server");
    let body = json_body(&requests[1]);
    let command = body["command"].as_str().unwrap();
    assert!(command.contains("patch -p1"), "command: {command}");
}

#[tokio::test]
async fn call_tool_unknown_tool_returns_error() {
    // No HTTP needed: the error is raised before any request.
    let (base_url, _server) = mock_server(0, vec![]).await;
    let worker = ChronoVmJcodeWorker::new(test_cfg(&base_url)).expect("worker");
    let resp = worker
        .handle_ndjson_line(
            r#"{"id":"r1","action":"callTool","tool":"nonexistent","input":{}}"#,
        )
        .await;
    assert!(!resp.ok);
    assert!(resp.error.unwrap().contains("not one of the routed tools"));
}

#[tokio::test]
async fn checkpoint_posts_singular_path_and_extracts_ckpt_id() {
    let (base_url, server) = mock_server(
        2,
        vec![
            create_response("sbx-ckpt"),
            (200, r#"{"daemon":{"ckpt_id":"ckpt-001"}}"#.to_string()),
        ],
    )
    .await;
    let worker = ChronoVmJcodeWorker::new(test_cfg(&base_url)).expect("worker");
    let resp = worker
        .handle_ndjson_line(r#"{"id":"r1","action":"checkpoint"}"#)
        .await;
    assert!(resp.ok, "resp: {resp:?}");
    let result = resp.result.expect("result");
    assert_eq!(result["ckpt_id"], "ckpt-001");

    let requests = server.await.expect("server");
    assert_eq!(requests[1].path, "/edge/v1/sandboxes/sbx-ckpt/checkpoint");
    assert_eq!(json_body(&requests[1]), serde_json::json!({}));
}

#[tokio::test]
async fn fork_creates_from_checkpoint_template() {
    // fork = checkpoint + create(with template=ckpt_id) = 3 requests.
    let (base_url, server) = mock_server(
        3,
        vec![
            create_response("sbx-fork"),
            (200, r#"{"daemon":{"ckpt_id":"ckpt-xyz"}}"#.to_string()),
            create_response("sbx-forked"),
        ],
    )
    .await;
    let worker = ChronoVmJcodeWorker::new(test_cfg(&base_url)).expect("worker");
    let resp = worker
        .handle_ndjson_line(r#"{"id":"r1","action":"fork"}"#)
        .await;
    assert!(resp.ok, "resp: {resp:?}");
    let result = resp.result.expect("result");
    assert_eq!(result["sandbox_id"], "sbx-forked");

    let requests = server.await.expect("server");
    // The fork's create body must use the ckpt id as template.
    let body = json_body(&requests[2]);
    assert_eq!(body["template"], "ckpt-xyz");
}

#[tokio::test]
async fn sleep_and_wake_post_empty_body() {
    let (base_url, server) = mock_server(
        3,
        vec![
            create_response("sbx-sleep"),
            (200, r#"{"ok":true}"#.to_string()),
            (200, r#"{"ok":true}"#.to_string()),
        ],
    )
    .await;
    let worker = ChronoVmJcodeWorker::new(test_cfg(&base_url)).expect("worker");
    worker
        .handle_ndjson_line(r#"{"id":"r1","action":"sleep"}"#)
        .await;
    worker
        .handle_ndjson_line(r#"{"id":"r2","action":"wake"}"#)
        .await;
    let requests = server.await.expect("server");
    assert_eq!(requests[1].path, "/edge/v1/sandboxes/sbx-sleep/sleep");
    assert_eq!(json_body(&requests[1]), serde_json::json!({}));
    assert_eq!(requests[2].path, "/edge/v1/sandboxes/sbx-sleep/wake");
    assert_eq!(json_body(&requests[2]), serde_json::json!({}));
}

#[tokio::test]
async fn shutdown_destroys_sandbox() {
    // 3 requests: create + exec (runHook) + DELETE (shutdown).
    let (base_url, server) = mock_server(
        3,
        vec![
            create_response("sbx-shutdown"),
            ok_exec(""),
            (200, r#"{"ok":true}"#.to_string()),
        ],
    )
    .await;
    let worker = ChronoVmJcodeWorker::new(test_cfg(&base_url)).expect("worker");
    // Boot the sandbox first via a runHook.
    worker
        .handle_ndjson_line(
            r#"{"id":"r0","action":"runHook","command":"true"}"#,
        )
        .await;
    let resp = worker
        .handle_ndjson_line(r#"{"id":"r1","action":"shutdown"}"#)
        .await;
    assert!(resp.ok, "resp: {resp:?}");
    let requests = server.await.expect("server");
    // Last request is DELETE.
    let last = requests.last().expect("requests");
    assert_eq!(last.method, "DELETE");
    assert_eq!(last.path, "/edge/v1/sandboxes/sbx-shutdown");
}

#[tokio::test]
async fn top_level_vm_id_wins_over_daemon_vm_id() {
    // 2 requests: create (with both vm_id fields) + exec.
    let (base_url, server) = mock_server(
        2,
        vec![
            (
                200,
                r#"{"vm_id":"sbx-public","daemon":{"vm_id":"vm-tenant-prefixed"}}"#.to_string(),
            ),
            ok_exec(""),
        ],
    )
    .await;
    let worker = ChronoVmJcodeWorker::new(test_cfg(&base_url)).expect("worker");
    // Trigger a create via exec.
    worker
        .handle_ndjson_line(
            r#"{"id":"r1","action":"runHook","command":"true"}"#,
        )
        .await;
    let requests = server.await.expect("server");
    // The exec path must use the top-level vm_id, not daemon.vm_id.
    assert_eq!(requests[1].path, "/edge/v1/sandboxes/sbx-public/exec");
}

#[tokio::test]
async fn create_falls_back_to_sandbox_id_field() {
    let (base_url, server) = mock_server(
        2,
        vec![
            (200, r#"{"sandbox_id":"sbx-alt"}"#.to_string()),
            ok_exec(""),
        ],
    )
    .await;
    let worker = ChronoVmJcodeWorker::new(test_cfg(&base_url)).expect("worker");
    worker
        .handle_ndjson_line(
            r#"{"id":"r1","action":"runHook","command":"true"}"#,
        )
        .await;
    let requests = server.await.expect("server");
    assert_eq!(requests[1].path, "/edge/v1/sandboxes/sbx-alt/exec");
}

#[tokio::test]
async fn invalid_ndjson_returns_failure_response() {
    let (base_url, _server) = mock_server(0, vec![]).await;
    let worker = ChronoVmJcodeWorker::new(test_cfg(&base_url)).expect("worker");
    let resp = worker.handle_ndjson_line("{not json").await;
    assert!(!resp.ok);
    assert!(resp.error.unwrap().contains("invalid NDJSON"));
}

#[tokio::test]
async fn empty_line_returns_failure_response() {
    let (base_url, _server) = mock_server(0, vec![]).await;
    let worker = ChronoVmJcodeWorker::new(test_cfg(&base_url)).expect("worker");
    let resp = worker.handle_ndjson_line("   ").await;
    assert!(!resp.ok);
    assert!(resp.error.unwrap().contains("empty request line"));
}

#[tokio::test]
async fn exec_uses_command_field_not_cmd() {
    let (base_url, server) = mock_server(
        2,
        vec![
            create_response("sbx-cmd"),
            ok_exec(""),
        ],
    )
    .await;
    let worker = ChronoVmJcodeWorker::new(test_cfg(&base_url)).expect("worker");
    worker
        .handle_ndjson_line(
            r#"{"id":"r1","action":"runHook","command":"echo test"}"#,
        )
        .await;
    let requests = server.await.expect("server");
    let body = json_body(&requests[1]);
    // The field MUST be "command", not "cmd".
    assert!(body.get("command").is_some());
    assert!(body.get("cmd").is_none());
}

#[tokio::test]
async fn destroy_is_idempotent_on_404() {
    // No sandbox booted yet, so destroy is a no-op (no HTTP).
    let (base_url, _server) = mock_server(0, vec![]).await;
    let worker = ChronoVmJcodeWorker::new(test_cfg(&base_url)).expect("worker");
    worker.destroy().await.expect("destroy");

    // Now boot and destroy: create + exec + DELETE (404 is idempotent OK).
    let (base_url2, server2) = mock_server(
        3,
        vec![
            create_response("sbx-destroy"),
            ok_exec(""),
            (404, r#"{"error":"not found"}"#.to_string()),
        ],
    )
    .await;
    let worker2 = ChronoVmJcodeWorker::new(test_cfg(&base_url2)).expect("worker2");
    worker2
        .handle_ndjson_line(
            r#"{"id":"r1","action":"runHook","command":"true"}"#,
        )
        .await;
    worker2.destroy().await.expect("destroy idempotent");
    let requests = server2.await.expect("server2");
    assert_eq!(requests[2].method, "DELETE");
}

#[tokio::test]
async fn remote_error_returns_failure_response() {
    let (base_url, server) = mock_server(
        1,
        vec![(500, r#"{"error":"internal"}"#.to_string())],
    )
    .await;
    let worker = ChronoVmJcodeWorker::new(test_cfg(&base_url)).expect("worker");
    let resp = worker
        .handle_ndjson_line(
            r#"{"id":"r1","action":"runHook","command":"true"}"#,
        )
        .await;
    assert!(!resp.ok);
    assert!(resp.error.unwrap().contains("ChronoVM create sandbox failed"));
    server.await.expect("server");
}

#[tokio::test]
async fn worker_is_send_sync_and_clone() {
    fn _assert<T: Send + Sync + Clone>() {}
    _assert::<ChronoVmJcodeWorker>();
    let cfg = test_cfg("https://chronovm.com");
    let w = ChronoVmJcodeWorker::new(cfg).expect("worker");
    let w2 = w.clone();
    drop(w);
    drop(w2);
}

#[tokio::test]
async fn lazy_sandbox_boot_only_creates_once() {
    // Multiple requests should reuse the same sandbox (only 1 create).
    let (base_url, server) = mock_server(
        3,
        vec![
            create_response("sbx-lazy"),
            ok_exec("first"),
            ok_exec("second"),
        ],
    )
    .await;
    let worker = ChronoVmJcodeWorker::new(test_cfg(&base_url)).expect("worker");
    worker
        .handle_ndjson_line(
            r#"{"id":"r1","action":"runHook","command":"echo first"}"#,
        )
        .await;
    worker
        .handle_ndjson_line(
            r#"{"id":"r2","action":"runHook","command":"echo second"}"#,
        )
        .await;
    let requests = server.await.expect("server");
    // Exactly 1 create + 2 execs = 3 requests.
    assert_eq!(requests.len(), 3);
    let creates = requests
        .iter()
        .filter(|r| r.method == "POST" && r.path == "/edge/v1/sandboxes")
        .count();
    assert_eq!(creates, 1, "expected exactly 1 create");
}

#[test]
fn error_display_messages() {
    let e = Error::MissingApiKey;
    assert!(e.to_string().contains("CHRONOVM_API_KEY"));

    let e = Error::Ndjson("bad".to_string());
    assert!(e.to_string().contains("bad"));

    let e = Error::Tool {
        tool: "bash",
        message: "boom".to_string(),
    };
    assert!(e.to_string().contains("bash"));
    assert!(e.to_string().contains("boom"));
}

#[test]
fn worker_action_serde_roundtrip_all_variants() {
    let actions = vec![
        WorkerAction::ProbeEnv,
        WorkerAction::RunHook {
            command: "echo".to_string(),
            working_dir: None,
            timeout_secs: None,
        },
        WorkerAction::CallTool {
            tool: "bash".to_string(),
            input: BTreeMap::new(),
        },
        WorkerAction::Checkpoint,
        WorkerAction::Fork,
        WorkerAction::Sleep,
        WorkerAction::Wake,
        WorkerAction::Shutdown,
    ];
    for action in actions {
        let json = serde_json::to_string(&action).expect("serialize");
        let back: WorkerAction = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, action);
    }
}