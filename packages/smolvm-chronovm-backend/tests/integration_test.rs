// Integration tests: pure helpers + a local TcpListener mock HTTP server
// exercising the full ChronoVM Edge wire contract. No external deps.

use smolvm_chronovm_backend::client::{
    extract_exit_code, shell_quote, build_command_with_timeout, build_wrapped_command,
    ChronoVmConfig, CreateSandboxRequest, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE,
    DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX, CMD_DONE_PREFIX,
};
use smolvm_chronovm_backend::pod::{ExitInfo, ProcessSpec, Stdio};
use smolvm_chronovm_backend::backend::{ChronoVmPodBackend, PodBackend};
use smolvm_chronovm_backend::error::ChronoVmError;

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
fn build_command_with_timeout_orders_timeout_before_cd() {
    let cmd = build_command_with_timeout("echo hello", Some("/work"), 30);
    assert!(cmd.starts_with("timeout 30 "));
    assert!(cmd.contains("cd '/work' && "));
    assert!(cmd.ends_with("echo hello"));
    
    let cmd = build_command_with_timeout("echo hello", None, 0);
    assert!(!cmd.contains("timeout"));
    assert!(!cmd.contains("cd"));
    assert_eq!(cmd, "echo hello");
    
    let cmd = build_command_with_timeout("echo hello", Some("/work"), 0);
    assert!(!cmd.contains("timeout"));
    assert!(cmd.contains("cd '/work' && echo hello"));
}

#[test]
fn build_wrapped_command_includes_sentinel() {
    let wrapped = build_wrapped_command("echo test");
    assert!(wrapped.contains("echo test"));
    assert!(wrapped.contains("__rc=$?;"));
    assert!(wrapped.contains("__SMOLVM_CVM_EXIT__"));
    assert!(wrapped.contains("\"$__rc\""));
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
fn smolvm_exit_takes_precedence_over_cmd_done() {
    let raw = "boom\n__SMOLVM_CVM_EXIT__:7\n__CMD_DONE__:0\n";
    let (clean, code) = extract_exit_code(raw);
    assert_eq!(clean, "boom\n");
    assert_eq!(code, 7);
}

#[test]
fn sentinel_prefix_constants_are_correct() {
    assert_eq!(EXIT_SENTINEL_PREFIX, "__SMOLVM_CVM_EXIT__:");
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
fn stdio_default_has_dev_null() {
    let stdio = Stdio::default();
    assert_eq!(stdio.stdin, "/dev/null");
    assert_eq!(stdio.stdout, "/dev/null");
    assert_eq!(stdio.stderr, "/dev/null");
    assert!(!stdio.terminal);
}

#[test]
fn exit_info_serialization() {
    let info = ExitInfo {
        status: 0,
        exited_at_ns: 1234567890,
        oom: false,
    };
    let json = serde_json::to_string(&info).expect("serialize");
    let parsed: ExitInfo = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(parsed.status, 0);
    assert_eq!(parsed.exited_at_ns, 1234567890);
    assert!(!parsed.oom);
}

#[test]
fn process_spec_parse_exec_spec_valid() {
    let spec_json = br#"{"args": ["echo", "hello"], "cwd": "/work", "env": ["PATH=/bin"]}"#;
    let spec = ProcessSpec {
        bundle: "/bundle".to_string(),
        rootfs: "/rootfs".to_string(),
        stdio: Stdio::default(),
        exec_spec: Some(spec_json.to_vec()),
    };
    let parsed = spec.parse_exec_spec().expect("parse").expect("should be Some");
    assert_eq!(parsed.args, vec!["echo", "hello"]);
    assert_eq!(parsed.cwd, Some("/work".to_string()));
    assert_eq!(parsed.env, vec!["PATH=/bin"]);
}

#[test]
fn process_spec_parse_exec_spec_none() {
    let spec = ProcessSpec {
        bundle: "/bundle".to_string(),
        rootfs: "/rootfs".to_string(),
        stdio: Stdio::default(),
        exec_spec: None,
    };
    assert!(spec.parse_exec_spec().expect("parse").is_none());
}

#[test]
fn process_spec_parse_exec_spec_invalid_json() {
    let spec = ProcessSpec {
        bundle: "/bundle".to_string(),
        rootfs: "/rootfs".to_string(),
        stdio: Stdio::default(),
        exec_spec: Some(b"not valid json".to_vec()),
    };
    let result = spec.parse_exec_spec();
    assert!(result.is_err());
    assert!(matches!(result.unwrap_err(), ChronoVmError::ExecSpecParse(_)));
}

#[test]
fn process_spec_render_command_with_exec_spec() {
    let spec_json = br#"{"args": ["/bin/echo", "hello world"]}"#;
    let spec = ProcessSpec {
        bundle: "/bundle".to_string(),
        rootfs: "/rootfs".to_string(),
        stdio: Stdio::default(),
        exec_spec: Some(spec_json.to_vec()),
    };
    let cmd = spec.render_command().expect("render");
    assert!(cmd.contains("'/bin/echo'"));
    assert!(cmd.contains("'hello world'"));
}

#[test]
fn process_spec_render_command_fallback() {
    let spec = ProcessSpec {
        bundle: "/bundle".to_string(),
        rootfs: "/rootfs".to_string(),
        stdio: Stdio::default(),
        exec_spec: None,
    };
    let cmd = spec.render_command().expect("render");
    assert_eq!(cmd, "/bin/sh -c 'echo default'");
}

#[test]
fn process_spec_render_command_with_timeout_and_cwd() {
    let spec_json = br#"{"args": ["ls"], "cwd": "/tmp"}"#;
    let spec = ProcessSpec {
        bundle: "/bundle".to_string(),
        rootfs: "/rootfs".to_string(),
        stdio: Stdio::default(),
        exec_spec: Some(spec_json.to_vec()),
    };
    let cmd = spec.render_command_with_timeout(30).expect("render");
    assert!(cmd.starts_with("timeout 30 "));
    assert!(cmd.contains("cd '/tmp'"));
    assert!(cmd.contains("'/bin/sh'") || cmd.contains("'/ls'") || cmd.contains("ls"));
}

#[test]
fn backend_new_succeeds_with_mock_config() {
    let backend = ChronoVmPodBackend::new(test_cfg("https://chronovm.com")).expect("backend");
    assert_eq!(backend.config().api_key, "cvm_test_key");
    assert_eq!(backend.config().template, "base");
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
    let backend = ChronoVmPodBackend::new(test_cfg(&base_url)).expect("backend");
    let id = backend
        .create_sandbox_raw("base", 2, 2048)
        .await
        .expect("create");
    assert_eq!(id, "sbx-001");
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
async fn create_sandbox_falls_back_to_sandbox_id_field() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"sandbox_id":"sbx-alt"}"#.to_string())],
    )
    .await;
    let backend = ChronoVmPodBackend::new(test_cfg(&base_url)).expect("backend");
    assert_eq!(
        backend.create_sandbox_raw("base", 2, 2048).await.unwrap(),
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
    let backend = ChronoVmPodBackend::new(test_cfg(&base_url)).expect("backend");
    assert_eq!(
        backend.create_sandbox_raw("base", 2, 2048).await.unwrap(),
        "vm-nested"
    );
    server.await.unwrap();
}

#[tokio::test]
async fn pod_backend_create_sandbox_trait_method() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"vm_id":"sbx-pod"}"#.to_string())],
    )
    .await;
    let backend = ChronoVmPodBackend::new(test_cfg(&base_url)).expect("backend");
    let pid = backend
        .create_sandbox("pod-1", "/bundle", None)
        .await
        .expect("create_sandbox");
    assert_eq!(pid, 0);
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn pod_backend_create_container_trait_method() {
    let (base_url, _server) = mock_server(0, vec![]).await;
    let backend = ChronoVmPodBackend::new(test_cfg(&base_url)).expect("backend");
    let spec = ProcessSpec {
        bundle: "/bundle".to_string(),
        rootfs: "/rootfs".to_string(),
        stdio: Stdio::default(),
        exec_spec: None,
    };
    let pid = backend
        .create_container("container-1", spec)
        .await
        .expect("create_container");
    assert_eq!(pid, 0);
}

#[tokio::test]
async fn pod_backend_start_and_wait_channel() {
    let (base_url, _server) = mock_server(0, vec![]).await;
    let backend = ChronoVmPodBackend::new(test_cfg(&base_url)).expect("backend");
    let spec = ProcessSpec {
        bundle: "/bundle".to_string(),
        rootfs: "/rootfs".to_string(),
        stdio: Stdio::default(),
        exec_spec: None,
    };
    backend
        .create_container("test-container", spec)
        .await
        .expect("create");
    backend
        .start("test-container", None)
        .await
        .expect("start");
    let watch = backend
        .wait_channel("test-container", None)
        .await
        .expect("wait_channel");
    // Watch should be None initially.
    assert!(watch.borrow().is_none());
}

#[tokio::test]
async fn pod_backend_kill_signals_exit() {
    let (base_url, _server) = mock_server(0, vec![]).await;
    let backend = ChronoVmPodBackend::new(test_cfg(&base_url)).expect("backend");
    let spec = ProcessSpec {
        bundle: "/bundle".to_string(),
        rootfs: "/rootfs".to_string(),
        stdio: Stdio::default(),
        exec_spec: None,
    };
    backend
        .create_container("kill-test", spec)
        .await
        .expect("create");
    backend
        .start("kill-test", None)
        .await
        .expect("start");
    let watch = backend
        .wait_channel("kill-test", None)
        .await
        .expect("wait_channel");
    backend
        .kill("kill-test", None, 9, false)
        .await
        .expect("kill");
    // Should now have an ExitInfo.
    let info = *watch.borrow();
    assert!(info.is_some());
    let info = info.unwrap();
    assert_eq!(info.status, 137);
    assert!(!info.oom);
}

#[tokio::test]
async fn pod_backend_delete_removes_container() {
    let (base_url, _server) = mock_server(0, vec![]).await;
    let backend = ChronoVmPodBackend::new(test_cfg(&base_url)).expect("backend");
    let spec = ProcessSpec {
        bundle: "/bundle".to_string(),
        rootfs: "/rootfs".to_string(),
        stdio: Stdio::default(),
        exec_spec: None,
    };
    backend
        .create_container("delete-test", spec)
        .await
        .expect("create");
    backend
        .delete("delete-test", None)
        .await
        .expect("delete");
    // wait_channel should fail now.
    let result = backend.wait_channel("delete-test", None).await;
    assert!(result.is_err());
}

#[tokio::test]
async fn pod_backend_pids_returns_default() {
    let (base_url, _server) = mock_server(0, vec![]).await;
    let backend = ChronoVmPodBackend::new(test_cfg(&base_url)).expect("backend");
    let pids = backend.pids("any-id").await.expect("pids");
    assert_eq!(pids, vec![1]);
}

#[tokio::test]
async fn pod_backend_stats_returns_none() {
    let (base_url, _server) = mock_server(0, vec![]).await;
    let backend = ChronoVmPodBackend::new(test_cfg(&base_url)).expect("backend");
    let stats = backend.stats("any-id").await.expect("stats");
    assert!(stats.is_none());
}

#[tokio::test]
async fn exec_uses_command_field_not_cmd() {
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            r#"{"daemon":{"stdout":"__SMOLVM_CVM_EXIT__:0\n"}}"#.to_string(),
        )],
    )
    .await;
    let backend = ChronoVmPodBackend::new(test_cfg(&base_url)).expect("backend");
    let (stdout, stderr, code) = backend
        .exec_command("vm-cmd", "ls -la")
        .await
        .expect("exec");
    assert_eq!(code, 0);
    assert!(!stdout.is_empty() || stderr.is_empty());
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
    let backend = ChronoVmPodBackend::new(test_cfg(&base_url)).expect("backend");
    let (stdout, stderr, code) = backend
        .exec_command("vm-exec", "echo real output")
        .await
        .expect("exec");
    assert_eq!(stdout, "real output\n");
    assert_eq!(stderr, "warn\n");
    assert_eq!(code, 0);
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn exec_sentinel_precedence_over_daemon_exit_code() {
    let (base_url, server) = mock_server(
        1,
        vec![(
            200,
            r#"{"daemon":{"stdout":"boom\n__SMOLVM_CVM_EXIT__:13\n__CMD_DONE__:0\n","exit_code":0}}"#
                .to_string(),
        )],
    )
    .await;
    let backend = ChronoVmPodBackend::new(test_cfg(&base_url)).expect("backend");
    let (_, _, code) = backend
        .exec_command("vm-prec", "fail")
        .await
        .expect("exec");
    assert_eq!(code, 13);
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
    let backend = ChronoVmPodBackend::new(test_cfg(&base_url)).expect("backend");
    let (_, _, code) = backend
        .exec_command("vm-daemon", "ok")
        .await
        .expect("exec");
    assert_eq!(code, 3);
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
    let backend = ChronoVmPodBackend::new(test_cfg(&base_url)).expect("backend");
    let (stdout, _, code) = backend
        .exec_command("vm-top", "fail")
        .await
        .expect("exec");
    assert_eq!(stdout, "top level\n");
    assert_eq!(code, 5);
    let _ = server.await.expect("server");
}

#[tokio::test]
async fn checkpoint_posts_singular_path_with_empty_body() {
    let (base_url, server) = mock_server(
        1,
        vec![(200, r#"{"daemon":{"ckpt_id":"ckpt-77"}}"#.to_string())],
    )
    .await;
    let backend = ChronoVmPodBackend::new(test_cfg(&base_url)).expect("backend");
    let ckpt = backend.checkpoint_pod("vm-ckpt").await.expect("checkpoint");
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
        let backend = ChronoVmPodBackend::new(test_cfg(&base_url)).expect("backend");
        let ckpt = backend.checkpoint_pod("vm-x").await.expect("checkpoint");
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
    let backend = ChronoVmPodBackend::new(test_cfg(&base_url)).expect("backend");
    let forked = backend.fork_pod("ckpt-42", 2, 2048).await.expect("fork");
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
    let backend = ChronoVmPodBackend::new(test_cfg(&base_url)).expect("backend");
    backend.sleep_pod("vm-sleep").await.expect("sleep");
    backend.wake_pod("vm-wake").await.expect("wake");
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
    let backend = ChronoVmPodBackend::new(test_cfg(&base_url)).expect("backend");
    backend.destroy("vm-gone").await.expect("destroy");
    let requests = server.await.expect("server");
    assert_eq!(requests[0].method, "DELETE");
    assert_eq!(requests[0].path, "/edge/v1/sandboxes/vm-gone");
}

#[tokio::test]
async fn full_lifecycle_create_exec_checkpoint_fork_sleep_wake_destroy() {
    // 8 requests total:
    // 1. create (create_sandbox_raw)
    // 2. exec (exec_command)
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
                r#"{"daemon":{"stdout":"__SMOLVM_CVM_EXIT__:0\n","exit_code":0}}"#.to_string(),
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
    let backend = ChronoVmPodBackend::new(test_cfg(&base_url)).expect("backend");

    // 1. create sandbox
    let sandbox_id = backend
        .create_sandbox_raw("base", 2, 2048)
        .await
        .expect("create");
    assert_eq!(sandbox_id, "sbx-life");

    // 2. exec command
    let (_, _, code) = backend
        .exec_command(&sandbox_id, "echo hi")
        .await
        .expect("exec");
    assert_eq!(code, 0);

    // 3. checkpoint
    let ckpt = backend.checkpoint_pod(&sandbox_id).await.expect("checkpoint");
    assert_eq!(ckpt, "ckpt-life");

    // 4. fork
    let forked = backend
        .fork_pod(&ckpt, 2, 2048)
        .await
        .expect("fork");
    assert_eq!(forked, "sbx-fork");

    // 5-6. sleep + wake
    backend.sleep_pod(&sandbox_id).await.expect("sleep");
    backend.wake_pod(&sandbox_id).await.expect("wake");

    // 7-8. destroy both
    backend.destroy(&sandbox_id).await.expect("destroy");
    backend.destroy(&forked).await.expect("destroy");

    let requests = server.await.expect("server");
    assert_eq!(requests.len(), 8);
}

#[tokio::test]
async fn create_exec_registers_exec_and_kill_signals() {
    let (base_url, _server) = mock_server(0, vec![]).await;
    let backend = ChronoVmPodBackend::new(test_cfg(&base_url)).expect("backend");
    let spec = ProcessSpec {
        bundle: "/bundle".to_string(),
        rootfs: "/rootfs".to_string(),
        stdio: Stdio::default(),
        exec_spec: None,
    };
    backend
        .create_container("parent", spec.clone())
        .await
        .expect("create container");
    backend
        .create_exec("parent", "exec-1", spec)
        .await
        .expect("create exec");
    let watch = backend
        .wait_channel("parent", Some("exec-1"))
        .await
        .expect("wait_channel");
    assert!(watch.borrow().is_none());
    backend
        .kill("parent", Some("exec-1"), 15, false)
        .await
        .expect("kill");
    let info = *watch.borrow();
    assert!(info.is_some());
}

#[tokio::test]
async fn create_exec_delete_removes_exec_entry() {
    let (base_url, _server) = mock_server(0, vec![]).await;
    let backend = ChronoVmPodBackend::new(test_cfg(&base_url)).expect("backend");
    let spec = ProcessSpec {
        bundle: "/bundle".to_string(),
        rootfs: "/rootfs".to_string(),
        stdio: Stdio::default(),
        exec_spec: None,
    };
    backend
        .create_container("parent-del", spec.clone())
        .await
        .expect("create container");
    backend
        .create_exec("parent-del", "exec-del", spec)
        .await
        .expect("create exec");
    backend
        .delete("parent-del", Some("exec-del"))
        .await
        .expect("delete exec");
    let result = backend
        .wait_channel("parent-del", Some("exec-del"))
        .await;
    assert!(result.is_err());
}

#[tokio::test]
async fn resize_pty_and_close_io_succeed_as_noops() {
    let (base_url, _server) = mock_server(0, vec![]).await;
    let backend = ChronoVmPodBackend::new(test_cfg(&base_url)).expect("backend");
    backend.resize_pty("pty-test", None, 80, 24).await.expect("resize_pty");
    backend.close_io("pty-test", None).await.expect("close_io");
}

#[tokio::test]
async fn last_output_returns_none_for_unknown() {
    let (base_url, _server) = mock_server(0, vec![]).await;
    let backend = ChronoVmPodBackend::new(test_cfg(&base_url)).expect("backend");
    assert!(backend.last_output("unknown").await.is_none());
}

#[tokio::test]
async fn pod_backend_create_exec_trait_method() {
    let (base_url, _server) = mock_server(0, vec![]).await;
    let backend = ChronoVmPodBackend::new(test_cfg(&base_url)).expect("backend");
    let spec = ProcessSpec {
        bundle: "/bundle".to_string(),
        rootfs: "/rootfs".to_string(),
        stdio: Stdio::default(),
        exec_spec: None,
    };
    backend
        .create_container("parent-trait", spec.clone())
        .await
        .expect("create");
    backend
        .create_exec("parent-trait", "exec-trait", spec)
        .await
        .expect("create_exec");
    let _ = backend
        .wait_channel("parent-trait", Some("exec-trait"))
        .await
        .expect("wait_channel");
}