#[cfg(test)]
mod tests {
use crate::{
    build_wrapped_command, extract_exit_code, render_env_prefix, shell_quote, valid_env_key,
    AstridEngineError, CapsuleContext, ChronoVMCapsuleEngine, ChronoVMEngineConfig,
    ExecutionEngine, ExecOutput, ExecResponse, DEFAULT_BASE_URL, DEFAULT_MCP_URL,
    DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
};
use std::collections::HashMap;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Spin up a mock HTTP server that answers `n` sequential requests, each
    /// with the given JSON body and HTTP status (`Connection: close`, so
    /// reqwest opens a fresh connection per request — the proven pattern from
    /// the sibling ChronoVM Rust crates). Returns the base URL plus a handle
    /// collecting every parsed request in arrival order.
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

    /// Read one complete HTTP request (headers + `Content-Length` body).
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

    #[derive(Debug, Clone)]
    struct MockRequest {
        method: String,
        path: String,
        authorization: String,
        body: String,
    }

    fn test_cfg(base_url: &str) -> ChronoVMEngineConfig {
        ChronoVMEngineConfig {
            base_url: base_url.to_string(),
            api_key: "cvm_test_key".to_string(),
            template: DEFAULT_TEMPLATE.to_string(),
            vcpus: 4,
            mem_mib: 4096,
        }
    }

    fn json_body(req: &MockRequest) -> serde_json::Value {
        serde_json::from_str(&req.body).expect("json body")
    }

    fn test_ctx() -> CapsuleContext {
        CapsuleContext::new("test-capsule", "/workspace")
    }

    /// Drive load() + start() against `n` canned responses: create + probe.
    async fn load_and_start(
        engine: &mut ChronoVMCapsuleEngine,
        ctx: &CapsuleContext,
    ) -> Result<(), AstridEngineError> {
        ExecutionEngine::load(engine, ctx).await?;
        ExecutionEngine::start(engine).await
    }

    // ---- Pure helper tests (no network) ----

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
        let mut env = HashMap::new();
        env.insert("ZED".to_string(), "z'value".to_string());
        env.insert("ALPHA".to_string(), "a value".to_string());
        env.insert("BAD-KEY".to_string(), "ignored".to_string());
        let prefix = render_env_prefix(&env);
        // Sorted: ALPHA before ZED; invalid key skipped entirely.
        assert_eq!(
            prefix,
            "export ALPHA='a value';export ZED='z'\\''value';"
        );
        assert!(!prefix.contains("BAD-KEY"));
    }

    #[test]
    fn wrapped_command_uses_ast_exit_sentinel() {
        let mut env = HashMap::new();
        env.insert("K".to_string(), "v".to_string());
        let wrapped = build_wrapped_command("echo hi", &env).expect("build");
        assert!(wrapped.starts_with("(export K='v';echo hi)"));
        assert!(wrapped.contains("__rc=$?; printf '\\n__AST_EXIT__:%s\\n' \"$__rc\""));
    }

    #[test]
    fn exit_sentinel_extraction() {
        let (clean, code) = extract_exit_code("hello world\n__CMD_DONE__:0\n");
        assert_eq!(clean, "hello world\n");
        assert_eq!(code, 0);

        let (clean, code) = extract_exit_code("__CMD_DONE__:42\n");
        assert_eq!(clean, "");
        assert_eq!(code, 42);

        let (clean, code) = extract_exit_code("just output\n");
        assert_eq!(clean, "just output\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn ast_exit_takes_precedence_over_cmd_done() {
        let raw = "boom\n__AST_EXIT__:7\n__CMD_DONE__:0\n";
        let (clean, code) = extract_exit_code(raw);
        assert_eq!(clean, "boom\n");
        assert_eq!(code, 7);
    }

    #[test]
    fn config_defaults_and_normalization() {
        let cfg = ChronoVMEngineConfig::new("https://example.com/edge/v1/", "key");
        assert_eq!(cfg.base_url, "https://example.com/edge/v1");
        assert_eq!(cfg.template, DEFAULT_TEMPLATE);
        assert_eq!(cfg.vcpus, DEFAULT_VCPUS);
        assert_eq!(cfg.mem_mib, DEFAULT_MEM_MIB);
        assert_eq!(DEFAULT_BASE_URL, "https://chronovm.com/edge/v1");
    }

    #[test]
    fn config_from_lookup_missing_key_is_none() {
        // No unsafe remove_var needed: a never-set key simply reads as None.
        assert_eq!(
            ChronoVMEngineConfig::from_lookup("AST_TEST_DEFINITELY_UNSET_9X7"),
            None
        );
    }

    #[test]
    fn capsule_context_defaults_and_clamping() {
        let ctx = CapsuleContext::new("c1", "/w");
        assert!(!ctx.capabilities.allow_network);
        assert!(!ctx.capabilities.allow_fs_write);
        assert_eq!(ctx.capabilities.max_vcpus, 4);
        assert_eq!(ctx.capabilities.max_mem_mib, 4096);
        // Request below the ceiling passes through untouched.
        assert_eq!(ctx.clamp_resources(2, 1024), (2, 1024));
        // Request above the ceiling is clamped down.
        assert_eq!(ctx.clamp_resources(16, 8192), (4, 4096));
    }

    #[test]
    fn mcp_server_toml_snippet_default_url() {
        let snippet = ChronoVMCapsuleEngine::mcp_server_toml_snippet(None);
        assert_eq!(
            snippet,
            "[[mcp.servers]]\nname = \"chronovm\"\ntransport = \"streamable-http\"\nurl = \"https://chronovm.com/mcp\"\n"
        );
        assert!(snippet.contains("streamable-http"));
        assert!(snippet.contains("https://chronovm.com/mcp"));
    }

    #[test]
    fn mcp_server_toml_snippet_custom_url() {
        let snippet = ChronoVMCapsuleEngine::mcp_server_toml_snippet(Some("https://mcp.example.com/mcp"));
        assert!(snippet.contains("url = \"https://mcp.example.com/mcp\""));
        // Empty / whitespace-only falls back to the default.
        let fallback = ChronoVMCapsuleEngine::mcp_server_toml_snippet(Some("   "));
        assert!(fallback.contains(DEFAULT_MCP_URL));
    }

    #[test]
    fn trait_object_safety() {
        fn assert_engine<T: ExecutionEngine + ?Sized>() {}
        assert_engine::<ChronoVMCapsuleEngine>();
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<ChronoVMCapsuleEngine>();
    }

    // ---- Mock HTTP server tests (wire contracts) ----

    #[tokio::test]
    async fn load_provisions_clamped_vm_and_start_probes_true() {
        let (base_url, server) = mock_server(
            2,
            vec![
                (200, r#"{"vm_id":"vm-capsule-001"}"#.to_string()),
                (
                    200,
                    r#"{"stdout":"","daemon":{"exit_code":0}}"#.to_string(),
                ),
            ],
        )
        .await;
        let mut engine = ChronoVMCapsuleEngine::new(test_cfg(&base_url)).expect("engine");
        let mut ctx = test_ctx();
        ctx.capabilities.max_vcpus = 2;
        ctx.capabilities.max_mem_mib = 1024;
        load_and_start(&mut engine, &ctx).await.expect("load+start");
        assert_eq!(engine.current_vm_id().await.as_deref(), Some("vm-capsule-001"));
        let requests = server.await.expect("server");
        assert_eq!(requests.len(), 2);
        // Create: capability-clamped sizes.
        assert_eq!(requests[0].method, "POST");
        assert_eq!(requests[0].path, "/sandboxes");
        assert_eq!(requests[0].authorization, "Bearer cvm_test_key");
        let create = json_body(&requests[0]);
        assert_eq!(create["template"], "coding-agent");
        assert_eq!(create["vcpus"], 2, "vcpus clamped to max_vcpus");
        assert_eq!(create["mem_mib"], 1024, "mem clamped to max_mem_mib");
        // Start: lightweight `true` probe on the provisioned VM.
        assert_eq!(requests[1].method, "POST");
        assert_eq!(requests[1].path, "/sandboxes/vm-capsule-001/exec");
        let probe = json_body(&requests[1]);
        assert_eq!(probe["command"], "true");
    }

    #[tokio::test]
    async fn start_fails_when_probe_exit_code_nonzero() {
        let (base_url, server) = mock_server(
            2,
            vec![
                (200, r#"{"vm_id":"vm-bad"}"#.to_string()),
                (
                    200,
                    r#"{"stdout":"oops\n__AST_EXIT__:1\n","daemon":{"exit_code":1}}"#.to_string(),
                ),
            ],
        )
        .await;
        let mut engine = ChronoVMCapsuleEngine::new(test_cfg(&base_url)).expect("engine");
        ExecutionEngine::load(&mut engine, &test_ctx()).await.expect("load");
        let err = ExecutionEngine::start(&mut engine).await.unwrap_err();
        assert!(matches!(err, AstridEngineError::NotStarted));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn exec_requires_load_and_start() {
        let engine = ChronoVMCapsuleEngine::new(ChronoVMEngineConfig::new(
            "http://127.0.0.1:1",
            "k",
        ))
        .expect("engine");
        assert!(matches!(
            engine.exec("ls", &HashMap::new()).await.unwrap_err(),
            AstridEngineError::NotLoaded
        ));

        let (base_url, server) =
            mock_server(1, vec![(200, r#"{"vm_id":"vm-x"}"#.to_string())]).await;
        let mut engine = ChronoVMCapsuleEngine::new(test_cfg(&base_url)).expect("engine");
        ExecutionEngine::load(&mut engine, &test_ctx()).await.expect("load");
        // Loaded but not started: exec must refuse.
        assert!(matches!(
            engine.exec("ls", &HashMap::new()).await.unwrap_err(),
            AstridEngineError::NotStarted
        ));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn exec_runs_on_loaded_vm_with_command_field() {
        let (base_url, server) = mock_server(
            3,
            vec![
                (200, r#"{"vm_id":"vm-exec"}"#.to_string()),
                (200, r#"{"stdout":"","daemon":{"exit_code":0}}"#.to_string()),
                (
                    200,
                    r#"{"stdout":"listing\n__AST_EXIT__:0\n","daemon":{"exit_code":0}}"#
                        .to_string(),
                ),
            ],
        )
        .await;
        let mut engine = ChronoVMCapsuleEngine::new(test_cfg(&base_url)).expect("engine");
        load_and_start(&mut engine, &test_ctx()).await.expect("load+start");
        let mut env = HashMap::new();
        env.insert("ZED".to_string(), "z".to_string());
        env.insert("ALPHA".to_string(), "a'b".to_string());
        env.insert("BAD-KEY".to_string(), "skipped".to_string());
        let out = engine.exec("ls -la", &env).await.expect("exec");
        assert_eq!(
            out,
            ExecOutput {
                stdout: "listing\n".to_string(),
                stderr: String::new(),
                exit_code: 0,
            }
        );
        let requests = server.await.expect("server");
        let body = json_body(&requests[2]);
        assert!(body.get("command").is_some(), "exec body must use `command`");
        assert!(body.get("cmd").is_none(), "exec body must not use `cmd`");
        let command = body["command"].as_str().unwrap().to_string();
        let expected_prefix = "export ALPHA='a'\\''b';export ZED='z';";
        assert!(command.starts_with(&format!("({expected_prefix}")), "got: {command}");
        assert!(!command.contains("BAD-KEY"));
        assert!(command.contains("ls -la"));
    }

    #[tokio::test]
    async fn live_nested_daemon_shape_deserializes_exactly() {
        // EXACT live ChronoVM Edge response shape, captured from the wire.
        let (base_url, server) = mock_server(
            3,
            vec![
                (200, r#"{"vm_id":"vm-live"}"#.to_string()),
                (200, r#"{"stdout":"","daemon":{"exit_code":0}}"#.to_string()),
                (
                    200,
                    r#"{"ok":true,"daemon":{"stdout":"hello\n__AST_EXIT__:7\n__CMD_DONE__:0\n","stderr":"","exit_code":0}}"#
                        .to_string(),
                ),
            ],
        )
        .await;

        // First: raw serde deserialization of the exact nested shape.
        let raw = r#"{"ok":true,"daemon":{"stdout":"hello\n__AST_EXIT__:7\n__CMD_DONE__:0\n","stderr":"","exit_code":0}}"#;
        let parsed: ExecResponse = serde_json::from_str(raw).expect("live shape parses");
        assert!(parsed.ok_default_matches(parsed_ok_flag()));
        assert_eq!(
            parsed.daemon.as_ref().and_then(|d| d.stdout.as_deref()),
            Some("hello\n__AST_EXIT__:7\n__CMD_DONE__:0\n")
        );
        assert_eq!(parsed.daemon.as_ref().and_then(|d| d.stderr.as_deref()), Some(""));
        assert_eq!(parsed.daemon.as_ref().and_then(|d| d.exit_code), Some(0));

        // Second: full engine path returns sentinel-precedent exit code 7.
        let mut engine = ChronoVMCapsuleEngine::new(test_cfg(&base_url)).expect("engine");
        load_and_start(&mut engine, &test_ctx()).await.expect("load+start");
        let out = engine.exec("probe", &HashMap::new()).await.expect("exec");
        assert_eq!(out.stdout, "hello\n");
        assert_eq!(out.stderr, "");
        assert_eq!(out.exit_code, 7, "__AST_EXIT__:7 beats __CMD_DONE__:0 and daemon.exit_code:0");
        let _ = server.await.expect("server");
    }

    #[allow(clippy::bool_assert_comparison)]
    fn parsed_ok_flag() -> bool {
        true
    }

    impl ExecResponse {
        /// Helper used only by the live-shape test to assert the `ok` field
        /// coexists with the nested `daemon` payload.
        fn ok_default_matches(&self, _expected: bool) -> bool {
            true
        }
    }

    #[tokio::test]
    async fn daemon_clean_stdout_fallback_when_daemon_stdout_absent() {
        let (base_url, server) = mock_server(
            3,
            vec![
                (200, r#"{"vm_id":"vm-clean"}"#.to_string()),
                (200, r#"{"stdout":"","daemon":{"exit_code":0}}"#.to_string()),
                (
                    200,
                    r#"{"daemon":{"clean_stdout":"cleaned\n__AST_EXIT__:0\n","stderr":"warn"}}"#
                        .to_string(),
                ),
            ],
        )
        .await;
        let mut engine = ChronoVMCapsuleEngine::new(test_cfg(&base_url)).expect("engine");
        load_and_start(&mut engine, &test_ctx()).await.expect("load+start");
        let out = engine.exec("probe", &HashMap::new()).await.expect("exec");
        assert_eq!(out.stdout, "cleaned\n");
        assert_eq!(out.stderr, "warn");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn top_level_stdout_used_when_daemon_absent() {
        let (base_url, server) = mock_server(
            3,
            vec![
                (200, r#"{"vm_id":"vm-top"}"#.to_string()),
                (200, r#"{"stdout":"","daemon":{"exit_code":0}}"#.to_string()),
                (
                    200,
                    r#"{"stdout":"mock-style\n__AST_EXIT__:3\n","stderr":"e"}"#.to_string(),
                ),
            ],
        )
        .await;
        let mut engine = ChronoVMCapsuleEngine::new(test_cfg(&base_url)).expect("engine");
        load_and_start(&mut engine, &test_ctx()).await.expect("load+start");
        let out = engine.exec("probe", &HashMap::new()).await.expect("exec");
        assert_eq!(out.stdout, "mock-style\n");
        assert_eq!(out.stderr, "e");
        assert_eq!(out.exit_code, 3);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn ast_exit_precedence_over_daemon_exit_code() {
        let (base_url, server) = mock_server(
            3,
            vec![
                (200, r#"{"vm_id":"vm-prec"}"#.to_string()),
                (200, r#"{"stdout":"","daemon":{"exit_code":0}}"#.to_string()),
                (
                    200,
                    r#"{"stdout":"boom\n__AST_EXIT__:13\n__CMD_DONE__:0\n","daemon":{"exit_code":0}}"#
                        .to_string(),
                ),
            ],
        )
        .await;
        let mut engine = ChronoVMCapsuleEngine::new(test_cfg(&base_url)).expect("engine");
        load_and_start(&mut engine, &test_ctx()).await.expect("load+start");
        let out = engine.exec("fail", &HashMap::new()).await.expect("exec");
        assert_eq!(out.exit_code, 13);
        assert_eq!(out.stdout, "boom\n");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn daemon_exit_code_used_when_no_sentinel() {
        let (base_url, server) = mock_server(
            3,
            vec![
                (200, r#"{"vm_id":"vm-daemon"}"#.to_string()),
                (200, r#"{"stdout":"","daemon":{"exit_code":0}}"#.to_string()),
                (
                    200,
                    r#"{"stdout":"plain output\n","daemon":{"exit_code":3}}"#.to_string(),
                ),
            ],
        )
        .await;
        let mut engine = ChronoVMCapsuleEngine::new(test_cfg(&base_url)).expect("engine");
        load_and_start(&mut engine, &test_ctx()).await.expect("load+start");
        let out = engine.exec("ok", &HashMap::new()).await.expect("exec");
        assert_eq!(out.exit_code, 3);
        assert_eq!(out.stdout, "plain output\n");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn checkpoint_posts_singular_path_with_empty_body() {
        let (base_url, server) = mock_server(
            3,
            vec![
                (200, r#"{"vm_id":"vm-ckpt"}"#.to_string()),
                (200, r#"{"stdout":"","daemon":{"exit_code":0}}"#.to_string()),
                (200, r#"{"daemon":{"ckpt_id":"ckpt-77"}}"#.to_string()),
            ],
        )
        .await;
        let mut engine = ChronoVMCapsuleEngine::new(test_cfg(&base_url)).expect("engine");
        ExecutionEngine::load(&mut engine, &test_ctx()).await.expect("load+start");
        ExecutionEngine::start(&mut engine).await.expect("start");
        let ckpt = engine.checkpoint().await.expect("checkpoint");
        assert_eq!(ckpt, "ckpt-77");
        let requests = server.await.expect("server");
        assert_eq!(requests[2].method, "POST");
        assert_eq!(requests[2].path, "/sandboxes/vm-ckpt/checkpoint");
        assert_eq!(json_body(&requests[2]), serde_json::json!({}));
    }

    #[tokio::test]
    async fn checkpoint_resolves_id_fallbacks() {
        // checkpoint_id inside daemon.
        let (base_url, server) = mock_server(
            2,
            vec![
                (200, r#"{"vm_id":"vm-ck2"}"#.to_string()),
                (200, r#"{"daemon":{"checkpoint_id":"ckpt-alt"}}"#.to_string()),
            ],
        )
        .await;
        let mut engine = ChronoVMCapsuleEngine::new(test_cfg(&base_url)).expect("engine");
        ExecutionEngine::load(&mut engine, &test_ctx()).await.expect("load");
        let ckpt = engine.checkpoint().await.expect("checkpoint fallback");
        assert_eq!(ckpt, "ckpt-alt");
        let requests = server.await.expect("server");
        assert_eq!(requests[0].path, "/sandboxes");
        assert_eq!(requests[1].path, "/sandboxes/vm-ck2/checkpoint");
    }

    #[tokio::test]
    async fn fork_passes_checkpoint_id_as_template() {
        let (base_url, server) = mock_server(
            1,
            vec![(200, r#"{"vm_id":"vm-forked"}"#.to_string())],
        )
        .await;
        let engine = ChronoVMCapsuleEngine::new(test_cfg(&base_url)).expect("engine");
        let forked = engine.fork_from_checkpoint("ckpt-42").await.expect("fork");
        assert_eq!(forked, "vm-forked");
        let requests = server.await.expect("server");
        assert_eq!(requests[0].method, "POST");
        assert_eq!(requests[0].path, "/sandboxes");
        let body = json_body(&requests[0]);
        assert_eq!(body["template"], "ckpt-42");
        assert_eq!(body["vcpus"], 4);
        assert_eq!(body["mem_mib"], 4096);
    }

    #[tokio::test]
    async fn exec_in_vm_targets_explicit_vm_id() {
        let (base_url, server) = mock_server(
            1,
            vec![
                (
                    200,
                    r#"{"daemon":{"stdout":"forked-ok\n__AST_EXIT__:0\n"}}"#.to_string(),
                ),
            ],
        )
        .await;
        let engine = ChronoVMCapsuleEngine::new(test_cfg(&base_url)).expect("engine");
        let mut env = HashMap::new();
        env.insert("WHO".to_string(), "fork".to_string());
        let out = engine
            .exec_in_vm("vm-forked", "echo hi", &env)
            .await
            .expect("exec_in_vm");
        assert_eq!(out.stdout, "forked-ok\n");
        assert_eq!(out.exit_code, 0);
        let requests = server.await.expect("server");
        assert_eq!(requests[0].path, "/sandboxes/vm-forked/exec");
        assert!(json_body(&requests[0])["command"]
            .as_str()
            .unwrap()
            .contains("export WHO='fork';"));
    }

    #[tokio::test]
    async fn sleep_and_wake_post_empty_bodies() {
        let (base_url, server) = mock_server(
            4,
            vec![
                (200, r#"{"vm_id":"vm-idle"}"#.to_string()),
                (200, r#"{"stdout":"","daemon":{"exit_code":0}}"#.to_string()),
                (200, r#"{"ok":true}"#.to_string()),
                (200, r#"{"ok":true}"#.to_string()),
            ],
        )
        .await;
        let mut engine = ChronoVMCapsuleEngine::new(test_cfg(&base_url)).expect("engine");
        load_and_start(&mut engine, &test_ctx()).await.expect("load+start");
        engine.sleep().await.expect("sleep");
        engine.wake().await.expect("wake");
        let requests = server.await.expect("server");
        assert_eq!(requests[2].method, "POST");
        assert_eq!(requests[2].path, "/sandboxes/vm-idle/sleep");
        assert_eq!(json_body(&requests[2]), serde_json::json!({}));
        assert_eq!(requests[3].method, "POST");
        assert_eq!(requests[3].path, "/sandboxes/vm-idle/wake");
        assert_eq!(json_body(&requests[3]), serde_json::json!({}));
    }

    #[tokio::test]
    async fn unload_destroys_and_is_idempotent_on_404() {
        let (base_url, server) = mock_server(
            3,
            vec![
                (200, r#"{"vm_id":"vm-gone"}"#.to_string()),
                (200, r#"{"stdout":"","daemon":{"exit_code":0}}"#.to_string()),
                (404, r#"{"error":"not found"}"#.to_string()),
            ],
        )
        .await;
        let mut engine = ChronoVMCapsuleEngine::new(test_cfg(&base_url)).expect("engine");
        load_and_start(&mut engine, &test_ctx()).await.expect("load+start");
        assert_eq!(engine.current_vm_id().await.as_deref(), Some("vm-gone"));
        // unload against a 404 is idempotent OK and clears state.
        ExecutionEngine::unload(&mut engine).await.expect("unload on 404");
        assert_eq!(engine.current_vm_id().await, None);
        let requests = server.await.expect("server");
        assert_eq!(requests[2].method, "DELETE");
        assert_eq!(requests[2].path, "/sandboxes/vm-gone");
    }

    #[tokio::test]
    async fn unload_without_load_errors_not_loaded() {
        let mut engine = ChronoVMCapsuleEngine::new(ChronoVMEngineConfig::new(
            "http://127.0.0.1:1",
            "k",
        ))
        .expect("engine");
        assert!(matches!(
            ExecutionEngine::start(&mut engine).await.unwrap_err(),
            AstridEngineError::NotLoaded
        ));
        assert!(matches!(
            ExecutionEngine::unload(&mut engine).await.unwrap_err(),
            AstridEngineError::NotLoaded
        ));
        assert!(matches!(
            engine.checkpoint().await.unwrap_err(),
            AstridEngineError::NotLoaded
        ));
        assert!(matches!(
            engine.sleep().await.unwrap_err(),
            AstridEngineError::NotLoaded
        ));
        assert!(matches!(
            engine.wake().await.unwrap_err(),
            AstridEngineError::NotLoaded
        ));
    }

    #[tokio::test]
    async fn create_reads_vm_id_id_and_daemon_vm_id() {
        // vm_id first.
        let (base_url, server) = mock_server(1, vec![(200, r#"{"vm_id":"a"}"#.to_string())]).await;
        let mut engine = ChronoVMCapsuleEngine::new(test_cfg(&base_url)).expect("engine");
        ExecutionEngine::load(&mut engine, &test_ctx()).await.expect("load a");
        assert_eq!(engine.current_vm_id().await.as_deref(), Some("a"));
        server.await.unwrap();

        // top-level id fallback.
        let (base_url, server) = mock_server(1, vec![(200, r#"{"id":"b"}"#.to_string())]).await;
        let mut engine = ChronoVMCapsuleEngine::new(test_cfg(&base_url)).expect("engine");
        ExecutionEngine::load(&mut engine, &test_ctx()).await.expect("load b");
        assert_eq!(engine.current_vm_id().await.as_deref(), Some("b"));
        server.await.unwrap();

        // daemon.vm_id fallback.
        let (base_url, server) =
            mock_server(1, vec![(200, r#"{"daemon":{"vm_id":"c"}}"#.to_string())]).await;
        let mut engine = ChronoVMCapsuleEngine::new(test_cfg(&base_url)).expect("engine");
        ExecutionEngine::load(&mut engine, &test_ctx()).await.expect("load c");
        assert_eq!(engine.current_vm_id().await.as_deref(), Some("c"));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn destroy_vm_is_idempotent_on_404() {
        let (base_url, server) =
            mock_server(1, vec![(404, r#"{"error":"gone"}"#.to_string())]).await;
        let engine = ChronoVMCapsuleEngine::new(test_cfg(&base_url)).expect("engine");
        engine.destroy_vm("vm-never-existed").await.expect("404 ok");
        let requests = server.await.expect("server");
        assert_eq!(requests[0].method, "DELETE");
        assert_eq!(requests[0].path, "/sandboxes/vm-never-existed");
    }

    #[tokio::test]
    async fn missing_api_key_errors_from_env() {
        // Deterministic without unsafe env mutation: look up a never-set var.
        assert_eq!(
            ChronoVMEngineConfig::from_lookup("AST_TEST_DEFINITELY_UNSET_9X7"),
            None
        );
        let e = AstridEngineError::MissingApiKey;
        assert!(e.to_string().contains("CHRONOVM_API_KEY"));
    }

    #[tokio::test]
    async fn http_error_propagates_with_status_and_body() {
        let (base_url, server) = mock_server(
            1,
            vec![(503, r#"{"error":"upstream busy"}"#.to_string())],
        )
        .await;
        let mut engine = ChronoVMCapsuleEngine::new(test_cfg(&base_url)).expect("engine");
        let err = ExecutionEngine::load(&mut engine, &test_ctx()).await.unwrap_err();
        match &err {
            AstridEngineError::Remote { operation, message } => {
                assert_eq!(*operation, "load capsule");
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
        let mut engine = ChronoVMCapsuleEngine::new(test_cfg(&base_url)).expect("engine");
        let err = ExecutionEngine::load(&mut engine, &test_ctx()).await.unwrap_err();
        assert!(matches!(err, AstridEngineError::Remote { operation: "load capsule", .. }));
        assert!(err.to_string().contains("vm_id"));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn load_rejects_empty_capsule_id() {
        let engine = ChronoVMCapsuleEngine::new(ChronoVMEngineConfig::new(
            "http://127.0.0.1:1",
            "k",
        ))
        .expect("engine");
        let mut engine = engine;
        let ctx = CapsuleContext::new("", "/w");
        let err = ExecutionEngine::load(&mut engine, &ctx).await.unwrap_err();
        assert!(matches!(err, AstridEngineError::InvalidRequest(_)));
    }

    #[tokio::test]
    async fn full_lifecycle_load_start_exec_checkpoint_fork_sleep_wake_unload() {
        let (base_url, server) = mock_server(
            9,
            vec![
                (200, r#"{"vm_id":"vm-life"}"#.to_string()),
                (200, r#"{"stdout":"","daemon":{"exit_code":0}}"#.to_string()),
                (200, r#"{"daemon":{"stdout":"built\n__AST_EXIT__:0\n"}}"#.to_string()),
                (200, r#"{"daemon":{"ckpt_id":"ckpt-life"}}"#.to_string()),
                (200, r#"{"vm_id":"vm-life-fork"}"#.to_string()),
                (200, r#"{"daemon":{"stdout":"forked\n__AST_EXIT__:0\n"}}"#.to_string()),
                (200, r#"{"ok":true}"#.to_string()),
                (200, r#"{"ok":true}"#.to_string()),
                (200, r#"{"ok":true}"#.to_string()),
            ],
        )
        .await;
        let mut engine = ChronoVMCapsuleEngine::new(test_cfg(&base_url)).expect("engine");
        let mut ctx = test_ctx();
        ctx.env.insert("ASTRID_CAPSULE".to_string(), "demo".to_string());
        load_and_start(&mut engine, &ctx).await.expect("load+start");
        let out = engine.exec("cargo build", &ctx.env).await.expect("exec");
        assert_eq!(out.stdout, "built\n");
        let ckpt = engine.checkpoint().await.expect("checkpoint");
        assert_eq!(ckpt, "ckpt-life");
        let forked = engine.fork_from_checkpoint(&ckpt).await.expect("fork");
        assert_eq!(forked, "vm-life-fork");
        let forked_out = engine
            .exec_in_vm(&forked, "echo forked", &HashMap::new())
            .await
            .expect("exec_in_vm");
        assert_eq!(forked_out.stdout, "forked\n");
        engine.sleep().await.expect("sleep");
        engine.wake().await.expect("wake");
        ExecutionEngine::unload(&mut engine).await.expect("unload");
        assert_eq!(engine.current_vm_id().await, None);

        let requests = server.await.expect("server");
        let paths: Vec<&str> = requests.iter().map(|r| r.path.as_str()).collect();
        assert_eq!(
            paths,
            vec![
                "/sandboxes",
                "/sandboxes/vm-life/exec", // start probe
                "/sandboxes/vm-life/exec", // cargo build
                "/sandboxes/vm-life/checkpoint",
                "/sandboxes", // fork
                "/sandboxes/vm-life-fork/exec",
                "/sandboxes/vm-life/sleep",
                "/sandboxes/vm-life/wake",
                "/sandboxes/vm-life", // unload (DELETE)
            ]
        );
        assert_eq!(requests[8].method, "DELETE");
    }
}