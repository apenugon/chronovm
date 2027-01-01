#[cfg(test)]
mod provider_tests {
    use crate::{
        base_of, build_wrapped_command, default_environment_specs, extract_exit_code,
        render_env_prefix, shell_quote, valid_env_key, ChronoVMEnvironmentProvider,
        ChronoVMEnvironmentSpec, ChronoVMExecClient, ChronoVMExecConfig, EnvironmentDefault,
        EnvironmentProvider, EnvironmentProviderFuture, EnvironmentProviderSnapshot,
        ExecProviderError, DEFAULT_BASE_URL, DEFAULT_MCP_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE,
        DEFAULT_VCPUS,
    };
    use std::collections::HashMap;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Spin up a mock HTTP server that answers `n` sequential requests, each
    /// with the given JSON body and HTTP status (`Connection: close`, so
    /// reqwest opens a fresh connection per request — the proven pattern from
    /// the sibling ChronoVM Rust crates). Returns the base URL plus a handle
    /// collecting every parsed request in arrival order.
    ///
    /// **Mock server rule:** every test counts the EXACT number of HTTP
    /// requests it will send so `mock_server(n, ..)` never hangs.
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

    fn test_cfg(base_url: &str) -> ChronoVMExecConfig {
        ChronoVMExecConfig {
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

    fn test_provider(base_url: &str) -> ChronoVMEnvironmentProvider {
        ChronoVMEnvironmentProvider::new(test_cfg(base_url)).expect("provider")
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
        assert_eq!(prefix, "export ALPHA='a value';export ZED='z'\\''value';");
        assert!(!prefix.contains("BAD-KEY"));
    }

    #[test]
    fn wrapped_command_uses_cdx_exit_sentinel() {
        let mut env = HashMap::new();
        env.insert("K".to_string(), "v".to_string());
        let wrapped = build_wrapped_command("echo hi", &env).expect("build");
        assert!(wrapped.starts_with("(export K='v';echo hi)"));
        assert!(wrapped.contains("__rc=$?; printf '\\n__CDX_EXIT__:%s\\n' \"$__rc\""));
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
    fn cdx_exit_takes_precedence_over_cmd_done() {
        let raw = "boom\n__CDX_EXIT__:7\n__CMD_DONE__:0\n";
        let (clean, code) = extract_exit_code(raw);
        assert_eq!(clean, "boom\n");
        assert_eq!(code, 7);
    }

    #[test]
    fn config_defaults_and_normalization() {
        let cfg = ChronoVMExecConfig::new("https://example.com/edge/v1/", "key");
        assert_eq!(cfg.base_url, "https://example.com/edge/v1");
        assert_eq!(cfg.template, DEFAULT_TEMPLATE);
        assert_eq!(cfg.vcpus, DEFAULT_VCPUS);
        assert_eq!(cfg.mem_mib, DEFAULT_MEM_MIB);
        assert_eq!(DEFAULT_BASE_URL, "https://chronovm.com/edge/v1");
        assert_eq!(base_of(&cfg), "https://example.com/edge/v1");
    }

    #[test]
    fn config_from_lookup_missing_key_is_none() {
        // No unsafe remove_var needed: a never-set key simply reads as None.
        assert_eq!(
            ChronoVMExecConfig::from_lookup("CDX_TEST_DEFINITELY_UNSET_9X7"),
            None
        );
    }

    #[test]
    fn codex_mcp_toml_snippet_exact_default() {
        let snippet = ChronoVMExecClient::codex_mcp_toml_snippet(None);
        assert_eq!(
            snippet,
            "[mcp_servers.chronovm]\nurl = \"https://chronovm.com/mcp\"\nbearer_token_env_var = \"CHRONOVM_API_KEY\"\n"
        );
        assert!(snippet.contains(DEFAULT_MCP_URL));
        assert!(snippet.contains("CHRONOVM_API_KEY"));
    }

    #[test]
    fn codex_mcp_toml_snippet_custom_and_blank_url() {
        let snippet = ChronoVMExecClient::codex_mcp_toml_snippet(Some("https://mcp.example.com/mcp"));
        assert!(snippet.contains("url = \"https://mcp.example.com/mcp\""));
        // Empty / whitespace-only falls back to the default.
        let fallback = ChronoVMExecClient::codex_mcp_toml_snippet(Some("   "));
        assert!(fallback.contains(DEFAULT_MCP_URL));
    }

    #[test]
    fn default_environment_specs_cover_both_agents() {
        let specs = default_environment_specs();
        assert_eq!(specs.len(), 2);
        assert_eq!(specs[0].id, "chronovm-coding-agent");
        assert_eq!(specs[0].template, "coding-agent");
        assert_eq!(specs[1].id, "chronovm-desktop-agent");
        assert_eq!(specs[1].template, "desktop-agent");
        assert_eq!(specs[0].vcpus, DEFAULT_VCPUS);
        assert_eq!(specs[0].mem_mib, DEFAULT_MEM_MIB);
    }

    #[test]
    fn environment_default_variants() {
        assert_eq!(EnvironmentDefault::default(), EnvironmentDefault::Requested);
        assert_eq!(
            EnvironmentDefault::Remote("chronovm-coding-agent".into()),
            EnvironmentDefault::Remote("chronovm-coding-agent".into())
        );
        assert_ne!(EnvironmentDefault::Local, EnvironmentDefault::Requested);
    }

    #[test]
    fn trait_object_safety() {
        fn assert_provider<T: EnvironmentProvider + ?Sized>() {}
        assert_provider::<ChronoVMEnvironmentProvider>();
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<ChronoVMEnvironmentProvider>();
        assert_send_sync::<ChronoVMExecClient>();
    }

    // ---- Mock HTTP server tests: provider & snapshot ----

    #[tokio::test]
    async fn provider_snapshot_advertises_default_environments() {
        let provider = test_provider("https://unused.example");
        let snap: EnvironmentProviderSnapshot = provider.snapshot().await.expect("snapshot");
        assert!(snap.include_local);
        assert_eq!(snap.default_env, EnvironmentDefault::Requested);
        assert_eq!(snap.environments.len(), 2);
        let coding = &snap.environments[0];
        assert_eq!(coding.id, "chronovm-coding-agent");
        assert_eq!(coding.template, "coding-agent");
        assert_eq!(coding.base_url, "https://unused.example");
        assert_eq!(coding.vcpus, 4);
        assert_eq!(coding.mem_mib, 4096);
        assert_eq!(snap.environments[1].id, "chronovm-desktop-agent");
    }

    #[tokio::test]
    async fn provider_snapshot_honors_toggles() {
        let provider = test_provider("https://unused.example")
            .with_include_local(false)
            .with_default_env(EnvironmentDefault::Remote("chronovm-coding-agent".into()))
            .with_environments(vec![ChronoVMEnvironmentSpec {
                id: "custom-env".into(),
                template: "custom-template".into(),
                vcpus: 2,
                mem_mib: 1024,
            }]);
        let snap = provider.snapshot().await.expect("snapshot");
        assert!(!snap.include_local);
        assert_eq!(
            snap.default_env,
            EnvironmentDefault::Remote("chronovm-coding-agent".into())
        );
        assert_eq!(snap.environments.len(), 1);
        assert_eq!(snap.environments[0].id, "custom-env");
        assert_eq!(snap.environments[0].vcpus, 2);
        assert_eq!(snap.environments[0].mem_mib, 1024);
    }

    #[tokio::test]
    async fn provider_snapshot_future_is_send() {
        // The upstream signature is a boxed Send future; prove it compiles.
        let provider = test_provider("https://unused.example");
        let fut: EnvironmentProviderFuture<'_> = provider.snapshot();
        let snap = fut.await.expect("snapshot");
        assert!(!snap.environments.is_empty());
    }

    #[tokio::test]
    async fn connect_client_shares_config_and_drives_requests() {
        // 2 requests: create + exec.
        let (base_url, server) = mock_server(
            2,
            vec![
                (200, r#"{"vm_id":"vm-connect"}"#.to_string()),
                (200, r#"{"stdout":"linked\n__CDX_EXIT__:0\n"}"#.to_string()),
            ],
        )
        .await;
        let provider = test_provider(&base_url);
        let client = provider.connect_client().expect("connect_client");
        assert_eq!(client.config().base_url, base_url);
        assert_eq!(client.config().api_key, "cvm_test_key");
        let out = client.exec("echo linked", &HashMap::new()).await.expect("exec");
        assert_eq!(out.stdout, "linked\n");
        assert_eq!(out.exit_code, 0);
        let requests = server.await.expect("server");
        assert_eq!(requests[0].path, "/sandboxes");
        assert_eq!(requests[1].path, "/sandboxes/vm-connect/exec");
    }

    // ---- Mock HTTP server tests: wire contracts ----

    #[tokio::test]
    async fn exec_lazily_creates_vm_then_reuses_it() {
        let (base_url, server) = mock_server(
            3,
            vec![
                (200, r#"{"vm_id":"vm-persist-001"}"#.to_string()),
                (200, r#"{"stdout":"ok\n__CDX_EXIT__:0\n","stderr":"","daemon":{"exit_code":0}}"#.to_string()),
                (200, r#"{"stdout":"again\n__CDX_EXIT__:0\n"}"#.to_string()),
            ],
        )
        .await;
        let client = ChronoVMExecClient::new(test_cfg(&base_url)).expect("client");
        let out1 = client.exec("echo one", &HashMap::new()).await.expect("exec 1");
        assert_eq!(out1.stdout, "ok\n");
        let out2 = client.exec("echo two", &HashMap::new()).await.expect("exec 2");
        assert_eq!(out2.stdout, "again\n");
        assert_eq!(client.active_vm_id().await.as_deref(), Some("vm-persist-001"));
        let requests = server.await.expect("server");
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[0].method, "POST");
        assert_eq!(requests[0].path, "/sandboxes");
        assert_eq!(requests[0].authorization, "Bearer cvm_test_key");
        assert_eq!(requests[1].path, "/sandboxes/vm-persist-001/exec");
        assert_eq!(requests[2].path, "/sandboxes/vm-persist-001/exec");
    }

    #[tokio::test]
    async fn create_vm_sends_template_vcpus_mem_body() {
        let (base_url, server) =
            mock_server(1, vec![(200, r#"{"vm_id":"vm-c"}"#.to_string())]).await;
        let client = ChronoVMExecClient::new(test_cfg(&base_url)).expect("client");
        assert_eq!(client.create_vm().await.expect("create"), "vm-c");
        let requests = server.await.expect("server");
        assert_eq!(requests[0].method, "POST");
        assert_eq!(requests[0].path, "/sandboxes");
        let body = json_body(&requests[0]);
        assert_eq!(body["template"], "coding-agent");
        assert_eq!(body["vcpus"], 4);
        assert_eq!(body["mem_mib"], 4096);
    }

    #[tokio::test]
    async fn exec_uses_command_field_not_cmd() {
        let (base_url, server) = mock_server(
            2,
            vec![
                (200, r#"{"vm_id":"vm-cmd"}"#.to_string()),
                (200, r#"{"stdout":"__CDX_EXIT__:0\n"}"#.to_string()),
            ],
        )
        .await;
        let client = ChronoVMExecClient::new(test_cfg(&base_url)).expect("client");
        client.exec("ls -la", &HashMap::new()).await.expect("exec");
        let requests = server.await.expect("server");
        let body = json_body(&requests[1]);
        assert!(body.get("command").is_some(), "exec body must use `command`");
        assert!(body.get("cmd").is_none(), "exec body must not use `cmd`");
        assert!(body["command"].as_str().unwrap().contains("ls -la"));
    }

    #[tokio::test]
    async fn exec_injects_sorted_safe_env_prefix() {
        let (base_url, server) = mock_server(
            2,
            vec![
                (200, r#"{"vm_id":"vm-env"}"#.to_string()),
                (200, r#"{"stdout":"__CDX_EXIT__:0\n"}"#.to_string()),
            ],
        )
        .await;
        let client = ChronoVMExecClient::new(test_cfg(&base_url)).expect("client");
        let mut env = HashMap::new();
        env.insert("ZED".to_string(), "z".to_string());
        env.insert("ALPHA".to_string(), "a'b".to_string());
        env.insert("BAD-KEY".to_string(), "skipped".to_string());
        client.exec("run", &env).await.expect("exec");
        let requests = server.await.expect("server");
        let command = json_body(&requests[1])["command"].as_str().unwrap().to_string();
        let expected_prefix = "export ALPHA='a'\\''b';export ZED='z';";
        assert!(command.starts_with(&format!("({expected_prefix}")), "got: {command}");
        assert!(!command.contains("BAD-KEY"));
    }

    #[tokio::test]
    async fn cdx_exit_precedence_over_cmd_done_and_daemon_exit_code() {
        let (base_url, server) = mock_server(
            2,
            vec![
                (200, r#"{"vm_id":"vm-prec"}"#.to_string()),
                (
                    200,
                    r#"{"stdout":"boom\n__CDX_EXIT__:13\n__CMD_DONE__:0\n","daemon":{"exit_code":0}}"#
                        .to_string(),
                ),
            ],
        )
        .await;
        let client = ChronoVMExecClient::new(test_cfg(&base_url)).expect("client");
        let out = client.exec("fail", &HashMap::new()).await.expect("exec");
        assert_eq!(out.exit_code, 13);
        assert_eq!(out.stdout, "boom\n");
        server.await.expect("server");
    }

    #[tokio::test]
    async fn daemon_stdout_nested_shape_deserializes() {
        let (base_url, server) = mock_server(
            2,
            vec![
                (200, r#"{"vm_id":"vm-nested"}"#.to_string()),
                (
                    200,
                    r#"{"ok":true,"daemon":{"stdout":"hello\n__CDX_EXIT__:0\n","stderr":"warn\n","exit_code":0}}"#
                        .to_string(),
                ),
            ],
        )
        .await;
        let client = ChronoVMExecClient::new(test_cfg(&base_url)).expect("client");
        let out = client.exec("probe", &HashMap::new()).await.expect("exec");
        assert_eq!(out.stdout, "hello\n");
        assert_eq!(out.stderr, "warn\n");
        assert_eq!(out.exit_code, 0);
        server.await.expect("server");
    }

    #[tokio::test]
    async fn daemon_clean_stdout_fallback_when_daemon_stdout_absent() {
        let (base_url, server) = mock_server(
            2,
            vec![
                (200, r#"{"vm_id":"vm-clean"}"#.to_string()),
                (
                    200,
                    r#"{"daemon":{"clean_stdout":"cleaned\n__CDX_EXIT__:0\n","stderr":"warn"}}"#
                        .to_string(),
                ),
            ],
        )
        .await;
        let client = ChronoVMExecClient::new(test_cfg(&base_url)).expect("client");
        let out = client.exec("probe", &HashMap::new()).await.expect("exec");
        assert_eq!(out.stdout, "cleaned\n");
        assert_eq!(out.stderr, "warn");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn top_level_stdout_used_when_daemon_absent() {
        let (base_url, server) = mock_server(
            2,
            vec![
                (200, r#"{"vm_id":"vm-top"}"#.to_string()),
                (
                    200,
                    r#"{"stdout":"mock-style\n__CDX_EXIT__:3\n","stderr":"e"}"#.to_string(),
                ),
            ],
        )
        .await;
        let client = ChronoVMExecClient::new(test_cfg(&base_url)).expect("client");
        let out = client.exec("probe", &HashMap::new()).await.expect("exec");
        assert_eq!(out.stdout, "mock-style\n");
        assert_eq!(out.stderr, "e");
        assert_eq!(out.exit_code, 3);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn daemon_exit_code_used_when_no_sentinel() {
        let (base_url, server) = mock_server(
            2,
            vec![
                (200, r#"{"vm_id":"vm-daemon"}"#.to_string()),
                (200, r#"{"stdout":"plain output\n","daemon":{"exit_code":3}}"#.to_string()),
            ],
        )
        .await;
        let client = ChronoVMExecClient::new(test_cfg(&base_url)).expect("client");
        let out = client.exec("ok", &HashMap::new()).await.expect("exec");
        assert_eq!(out.exit_code, 3);
        assert_eq!(out.stdout, "plain output\n");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn exec_in_vm_targets_explicit_vm_id() {
        let (base_url, server) = mock_server(
            1,
            vec![(200, r#"{"daemon":{"stdout":"forked-ok\n__CDX_EXIT__:0\n"}}"#.to_string())],
        )
        .await;
        let client = ChronoVMExecClient::new(test_cfg(&base_url)).expect("client");
        let mut env = HashMap::new();
        env.insert("WHO".to_string(), "fork".to_string());
        let out = client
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
        // exec_in_vm never touches client state.
        assert_eq!(client.active_vm_id().await, None);
    }

    #[tokio::test]
    async fn checkpoint_posts_singular_path_with_empty_body() {
        let (base_url, server) = mock_server(
            3,
            vec![
                (200, r#"{"vm_id":"vm-ckpt"}"#.to_string()),
                (200, r#"{"stdout":"warm\n__CDX_EXIT__:0\n"}"#.to_string()),
                (200, r#"{"daemon":{"ckpt_id":"ckpt-77"}}"#.to_string()),
            ],
        )
        .await;
        let client = ChronoVMExecClient::new(test_cfg(&base_url)).expect("client");
        // exec() = create + exec, then checkpoint = 1 more request.
        client.exec("warm", &HashMap::new()).await.expect("exec");
        let ckpt = client.checkpoint().await.expect("checkpoint");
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
        let client = ChronoVMExecClient::new(test_cfg(&base_url)).expect("client");
        client.create_vm().await.expect("create");
        let ckpt = client.checkpoint().await.expect("checkpoint fallback");
        assert_eq!(ckpt, "ckpt-alt");
        let requests = server.await.expect("server");
        assert_eq!(requests[0].path, "/sandboxes");
        assert_eq!(requests[1].path, "/sandboxes/vm-ck2/checkpoint");
    }

    #[tokio::test]
    async fn fork_passes_checkpoint_id_as_template() {
        let (base_url, server) =
            mock_server(1, vec![(200, r#"{"vm_id":"vm-forked"}"#.to_string())]).await;
        let client = ChronoVMExecClient::new(test_cfg(&base_url)).expect("client");
        let forked = client.fork_from_checkpoint("ckpt-42").await.expect("fork");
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
    async fn create_reads_vm_id_id_and_daemon_vm_id() {
        // vm_id first.
        let (base_url, server) = mock_server(1, vec![(200, r#"{"vm_id":"a"}"#.to_string())]).await;
        let client = ChronoVMExecClient::new(test_cfg(&base_url)).expect("client");
        assert_eq!(client.create_vm().await.unwrap(), "a");
        server.await.unwrap();

        // top-level id fallback.
        let (base_url, server) = mock_server(1, vec![(200, r#"{"id":"b"}"#.to_string())]).await;
        let client = ChronoVMExecClient::new(test_cfg(&base_url)).expect("client");
        assert_eq!(client.create_vm().await.unwrap(), "b");
        server.await.unwrap();

        // daemon.vm_id fallback.
        let (base_url, server) =
            mock_server(1, vec![(200, r#"{"daemon":{"vm_id":"c"}}"#.to_string())]).await;
        let client = ChronoVMExecClient::new(test_cfg(&base_url)).expect("client");
        assert_eq!(client.create_vm().await.unwrap(), "c");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn sleep_and_wake_post_empty_bodies() {
        let (base_url, server) = mock_server(
            4,
            vec![
                (200, r#"{"vm_id":"vm-idle"}"#.to_string()),
                (200, r#"{"stdout":"prime\n__CDX_EXIT__:0\n"}"#.to_string()),
                (200, r#"{"ok":true}"#.to_string()),
                (200, r#"{"ok":true}"#.to_string()),
            ],
        )
        .await;
        let client = ChronoVMExecClient::new(test_cfg(&base_url)).expect("client");
        // exec() = create + exec, then sleep, then wake.
        client.exec("prime", &HashMap::new()).await.expect("exec");
        client.sleep().await.expect("sleep");
        client.wake().await.expect("wake");
        let requests = server.await.expect("server");
        assert_eq!(requests[2].method, "POST");
        assert_eq!(requests[2].path, "/sandboxes/vm-idle/sleep");
        assert_eq!(json_body(&requests[2]), serde_json::json!({}));
        assert_eq!(requests[3].method, "POST");
        assert_eq!(requests[3].path, "/sandboxes/vm-idle/wake");
        assert_eq!(json_body(&requests[3]), serde_json::json!({}));
    }

    #[tokio::test]
    async fn destroy_is_idempotent_on_404_and_clears_state() {
        let (base_url, server) = mock_server(
            3,
            vec![
                (200, r#"{"vm_id":"vm-gone"}"#.to_string()),
                (200, r#"{"stdout":"prime\n__CDX_EXIT__:0\n"}"#.to_string()),
                (404, r#"{"error":"not found"}"#.to_string()),
            ],
        )
        .await;
        let client = ChronoVMExecClient::new(test_cfg(&base_url)).expect("client");
        // exec() = create + exec, then destroy hits the 404.
        client.exec("prime", &HashMap::new()).await.expect("exec");
        assert_eq!(client.active_vm_id().await.as_deref(), Some("vm-gone"));
        client.destroy().await.expect("destroy on 404");
        assert_eq!(client.active_vm_id().await, None);
        let requests = server.await.expect("server");
        assert_eq!(requests[2].method, "DELETE");
        assert_eq!(requests[2].path, "/sandboxes/vm-gone");
    }

    #[tokio::test]
    async fn destroy_vm_by_id_is_idempotent_on_404() {
        let (base_url, server) =
            mock_server(1, vec![(404, r#"{"error":"gone"}"#.to_string())]).await;
        let client = ChronoVMExecClient::new(test_cfg(&base_url)).expect("client");
        client.destroy_vm("vm-never-existed").await.expect("404 ok");
        let requests = server.await.expect("server");
        assert_eq!(requests[0].method, "DELETE");
        assert_eq!(requests[0].path, "/sandboxes/vm-never-existed");
    }

    #[tokio::test]
    async fn lifecycle_without_vm_errors() {
        let client = ChronoVMExecClient::new(ChronoVMExecConfig::new("http://127.0.0.1:1", "k"))
            .expect("client");
        assert!(matches!(
            client.checkpoint().await.unwrap_err(),
            ExecProviderError::NoActiveVm
        ));
        assert!(matches!(
            client.sleep().await.unwrap_err(),
            ExecProviderError::NoActiveVm
        ));
        assert!(matches!(
            client.wake().await.unwrap_err(),
            ExecProviderError::NoActiveVm
        ));
        assert!(matches!(
            client.destroy().await.unwrap_err(),
            ExecProviderError::NoActiveVm
        ));
        assert_eq!(client.active_vm_id().await, None);
    }

    #[tokio::test]
    async fn http_error_propagates_with_status_and_body() {
        let (base_url, server) =
            mock_server(1, vec![(503, r#"{"error":"upstream busy"}"#.to_string())]).await;
        let client = ChronoVMExecClient::new(test_cfg(&base_url)).expect("client");
        let err = client.create_vm().await.unwrap_err();
        match &err {
            ExecProviderError::Remote { operation, message } => {
                assert_eq!(*operation, "create vm");
                assert!(message.contains("503"), "message: {message}");
                assert!(message.contains("upstream busy"), "message: {message}");
            }
            other => panic!("unexpected error: {other:?}"),
        }
        server.await.unwrap();
    }

    #[tokio::test]
    async fn create_response_missing_id_errors() {
        let (base_url, server) =
            mock_server(1, vec![(200, r#"{"unrelated":true}"#.to_string())]).await;
        let client = ChronoVMExecClient::new(test_cfg(&base_url)).expect("client");
        let err = client.create_vm().await.unwrap_err();
        assert!(matches!(err, ExecProviderError::Remote { operation: "create vm", .. }));
        assert!(err.to_string().contains("vm_id"));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn missing_api_key_error_renders() {
        // Deterministic without unsafe env mutation: look up a never-set var.
        assert_eq!(
            ChronoVMExecConfig::from_lookup("CDX_TEST_DEFINITELY_UNSET_9X7"),
            None
        );
        let e = ExecProviderError::MissingApiKey;
        assert!(e.to_string().contains("CHRONOVM_API_KEY"));
    }

    #[tokio::test]
    async fn full_lifecycle_create_exec_checkpoint_fork_sleep_wake_destroy() {
        let (base_url, server) = mock_server(
            9,
            vec![
                (200, r#"{"vm_id":"vm-life"}"#.to_string()),
                (200, r#"{"stdout":"seed\n__CDX_EXIT__:0\n"}"#.to_string()),
                (200, r#"{"daemon":{"ckpt_id":"ckpt-life"}}"#.to_string()),
                (200, r#"{"vm_id":"vm-branch"}"#.to_string()),
                (200, r#"{"daemon":{"stdout":"branch-ok\n__CDX_EXIT__:0\n"}}"#.to_string()),
                (200, r#"{"ok":true}"#.to_string()),
                (200, r#"{"ok":true}"#.to_string()),
                (200, r#"{"ok":true}"#.to_string()),
                (200, r#"{"ok":true}"#.to_string()),
            ],
        )
        .await;
        let client = ChronoVMExecClient::new(test_cfg(&base_url)).expect("client");

        // create -> exec -> checkpoint
        let vm = client.create_vm().await.expect("create");
        assert_eq!(vm, "vm-life");
        let out = client.exec("seed", &HashMap::new()).await.expect("exec");
        assert_eq!(out.stdout, "seed\n");
        let ckpt = client.checkpoint().await.expect("checkpoint");
        assert_eq!(ckpt, "ckpt-life");

        // fork the checkpoint, exec on the branch, tear it down
        let branch = client.fork_from_checkpoint(&ckpt).await.expect("fork");
        assert_eq!(branch, "vm-branch");
        let branch_out = client
            .exec_in_vm(&branch, "echo branch-ok", &HashMap::new())
            .await
            .expect("exec_in_vm");
        assert_eq!(branch_out.stdout, "branch-ok\n");
        client.destroy_vm(&branch).await.expect("destroy_vm");

        // hibernate + wake + destroy the original
        client.sleep().await.expect("sleep");
        client.wake().await.expect("wake");
        client.destroy().await.expect("destroy");
        assert_eq!(client.active_vm_id().await, None);

        let requests = server.await.expect("server");
        assert_eq!(requests.len(), 9);
        assert_eq!(requests[0].path, "/sandboxes"); // create
        assert_eq!(requests[1].path, "/sandboxes/vm-life/exec"); // exec
        assert_eq!(requests[2].path, "/sandboxes/vm-life/checkpoint"); // checkpoint
        assert_eq!(requests[3].path, "/sandboxes"); // fork
        assert_eq!(requests[4].path, "/sandboxes/vm-branch/exec"); // exec_in_vm
        assert_eq!(requests[5].path, "/sandboxes/vm-branch"); // destroy_vm
        assert_eq!(requests[6].path, "/sandboxes/vm-life/sleep"); // sleep
        assert_eq!(requests[7].path, "/sandboxes/vm-life/wake"); // wake
        assert_eq!(requests[8].method, "DELETE"); // destroy
        assert_eq!(requests[8].path, "/sandboxes/vm-life");
    }

    #[tokio::test]
    async fn parallel_thread_branches_from_one_checkpoint() {
        // Simulates two Codex thread branches forking the same checkpoint:
        // fork + exec for branch A, fork + exec for branch B = 4 requests.
        // Forks are issued sequentially because the mock server answers
        // requests in strict arrival order (one canned response per
        // connection).
        let (base_url, server) = mock_server(
            4,
            vec![
                (200, r#"{"vm_id":"vm-a"}"#.to_string()),
                (200, r#"{"vm_id":"vm-b"}"#.to_string()),
                (200, r#"{"daemon":{"stdout":"a\n__CDX_EXIT__:0\n"}}"#.to_string()),
                (200, r#"{"daemon":{"stdout":"b\n__CDX_EXIT__:0\n"}}"#.to_string()),
            ],
        )
        .await;
        let client = ChronoVMExecClient::new(test_cfg(&base_url)).expect("client");
        let a = client.fork_from_checkpoint("ckpt-shared").await.expect("fork a");
        let b = client.fork_from_checkpoint("ckpt-shared").await.expect("fork b");
        let out_a = client.exec_in_vm(&a, "run-a", &HashMap::new()).await.expect("exec a");
        let out_b = client.exec_in_vm(&b, "run-b", &HashMap::new()).await.expect("exec b");
        assert_eq!(out_a.stdout, "a\n");
        assert_eq!(out_b.stdout, "b\n");
        let requests = server.await.expect("server");
        assert_eq!(requests.len(), 4);
        assert_eq!(requests[0].path, "/sandboxes");
        assert_eq!(requests[1].path, "/sandboxes");
        assert_eq!(requests[2].path, "/sandboxes/vm-a/exec");
        assert_eq!(requests[3].path, "/sandboxes/vm-b/exec");
        assert!(requests[0].body.contains("ckpt-shared"));
        assert!(requests[1].body.contains("ckpt-shared"));
    }
}