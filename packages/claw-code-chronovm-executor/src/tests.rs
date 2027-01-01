#[cfg(test)]
mod tests {
use crate::{
    build_wrapped_command, extract_exit_code, base64_encode, base64_decode,
    AsyncChronoVMExecutor, ChronoVMExecutorConfig, ChronoVMToolExecutor, ToolError,
    ToolExecutor, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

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

    #[derive(Debug, Clone)]
    struct MockRequest {
        method: String,
        path: String,
        #[allow(dead_code)]
        authorization: String,
        body: String,
    }

    fn test_cfg(base_url: &str) -> ChronoVMExecutorConfig {
        ChronoVMExecutorConfig {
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

    #[test]
    fn base64_encode_roundtrip() {
        let data = b"hello world";
        let encoded = base64_encode(data);
        let decoded = base64_decode(&encoded).expect("decode");
        assert_eq!(decoded, data);
    }

    #[test]
    fn base64_encode_empty() {
        let encoded = base64_encode(b"");
        assert_eq!(encoded, "");
        assert_eq!(base64_decode(&encoded), Some(vec![]));
    }

    #[test]
    fn base64_encode_single_byte() {
        let data = b"A";
        let encoded = base64_encode(data);
        let decoded = base64_decode(&encoded).expect("decode");
        assert_eq!(decoded, data);
    }

    #[test]
    fn base64_encode_two_bytes() {
        let data = b"AB";
        let encoded = base64_encode(data);
        let decoded = base64_decode(&encoded).expect("decode");
        assert_eq!(decoded, data);
    }

    #[test]
    fn base64_non_ascii() {
        let data = "héllo wörld 🦀".as_bytes();
        let encoded = base64_encode(data);
        let decoded = base64_decode(&encoded).expect("decode");
        assert_eq!(decoded, data);
    }

    #[test]
    fn wrapped_command_uses_claw_exit_sentinel() {
        let wrapped = build_wrapped_command("echo hi");
        assert!(wrapped.starts_with("(echo hi)"));
        assert!(wrapped.contains("__rc=$?; printf '\\n__CLAW_EXIT__:%s\\n' \"$__rc\""));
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
    fn claw_exit_takes_precedence_over_cmd_done() {
        let raw = "boom\n__CLAW_EXIT__:7\n__CMD_DONE__:0\n";
        let (clean, code) = extract_exit_code(raw);
        assert_eq!(clean, "boom\n");
        assert_eq!(code, 7);
    }

    #[test]
    fn config_defaults_and_normalization() {
        let cfg = ChronoVMExecutorConfig::new("https://example.com/edge/v1/", "key");
        assert_eq!(cfg.base_url, "https://example.com/edge/v1");
        assert_eq!(cfg.template, DEFAULT_TEMPLATE);
        assert_eq!(cfg.vcpus, DEFAULT_VCPUS);
        assert_eq!(cfg.mem_mib, DEFAULT_MEM_MIB);
        assert_eq!(DEFAULT_BASE_URL, "https://chronovm.com/edge/v1");
    }

    #[test]
    fn config_from_lookup_missing_key_is_none() {
        assert_eq!(
            ChronoVMExecutorConfig::from_lookup("TEST_DEFINITELY_UNSET_9X7"),
            None
        );
    }

    #[test]
    fn tool_error_message() {
        let err = ToolError::new("test error");
        assert_eq!(err.message(), "test error");
        assert_eq!(err.to_string(), "test error");
    }

    #[tokio::test]
    async fn exec_provisions_vm_lazily() {
        let (base_url, server) = mock_server(
            2,
            vec![
                (200, r#"{"vm_id":"vm-exec-001"}"#.to_string()),
                (200, r#"{"stdout":"hello\n__CLAW_EXIT__:0\n","daemon":{"exit_code":0}}"#.to_string()),
            ],
        )
        .await;
        let executor = AsyncChronoVMExecutor::new(test_cfg(&base_url)).expect("executor");
        let (stdout, stderr, exit_code) = executor.exec("echo hello").await.expect("exec");
        assert_eq!(stdout, "hello\n");
        assert_eq!(stderr, "");
        assert_eq!(exit_code, 0);
        let requests = server.await.expect("server");
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].path, "/sandboxes");
        assert_eq!(requests[1].path, "/sandboxes/vm-exec-001/exec");
    }

    #[tokio::test]
    async fn exec_reuses_provisioned_vm() {
        let (base_url, server) = mock_server(
            3,
            vec![
                (200, r#"{"vm_id":"vm-reuse"}"#.to_string()),
                (200, r#"{"stdout":"first\n__CLAW_EXIT__:0\n"}"#.to_string()),
                (200, r#"{"stdout":"second\n__CLAW_EXIT__:0\n"}"#.to_string()),
            ],
        )
        .await;
        let executor = AsyncChronoVMExecutor::new(test_cfg(&base_url)).expect("executor");
        executor.exec("cmd1").await.expect("exec1");
        executor.exec("cmd2").await.expect("exec2");
        let requests = server.await.expect("server");
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[0].path, "/sandboxes");
        assert_eq!(requests[1].path, "/sandboxes/vm-reuse/exec");
        assert_eq!(requests[2].path, "/sandboxes/vm-reuse/exec");
    }

    #[tokio::test]
    async fn read_file_uses_base64() {
        let (base_url, server) = mock_server(
            3,
            vec![
                (200, r#"{"vm_id":"vm-read"}"#.to_string()),
                (200, r#"{"stdout":"","daemon":{"exit_code":0}}"#.to_string()),
                (200, r#"{"stdout":"aGVsbG8K\n__CLAW_EXIT__:0\n"}"#.to_string()),
            ],
        )
        .await;
        let executor = AsyncChronoVMExecutor::new(test_cfg(&base_url)).expect("executor");
        executor.exec("warm").await.expect("warm");
        let content = executor.read_file("/tmp/test.txt").await.expect("read");
        assert_eq!(content, b"hello\n");
        let requests = server.await.expect("server");
        assert_eq!(requests[2].path, "/sandboxes/vm-read/exec");
    }

    #[tokio::test]
    async fn write_file_uses_base64_and_mkdir() {
        let (base_url, server) = mock_server(
            2,
            vec![
                (200, r#"{"vm_id":"vm-write"}"#.to_string()),
                (200, r#"{"stdout":"","daemon":{"exit_code":0}}"#.to_string()),
            ],
        )
        .await;
        let executor = AsyncChronoVMExecutor::new(test_cfg(&base_url)).expect("executor");
        executor.write_file("/tmp/test.txt", b"hi").await.expect("write");
        let requests = server.await.expect("server");
        let body = json_body(&requests[1]);
        let cmd = body["command"].as_str().unwrap();
        assert!(cmd.contains("mkdir -p"));
        assert!(cmd.contains("base64 -d"));
    }

    #[tokio::test]
    async fn checkpoint_posts_singular_path() {
        let (base_url, server) = mock_server(
            3,
            vec![
                (200, r#"{"vm_id":"vm-ckpt"}"#.to_string()),
                (200, r#"{"stdout":"","daemon":{"exit_code":0}}"#.to_string()),
                (200, r#"{"daemon":{"ckpt_id":"ckpt-77"}}"#.to_string()),
            ],
        )
        .await;
        let executor = AsyncChronoVMExecutor::new(test_cfg(&base_url)).expect("executor");
        executor.exec("warm").await.expect("warm");
        let ckpt = executor.checkpoint().await.expect("checkpoint");
        assert_eq!(ckpt, "ckpt-77");
        let requests = server.await.expect("server");
        assert_eq!(requests[2].path, "/sandboxes/vm-ckpt/checkpoint");
        assert_eq!(json_body(&requests[2]), serde_json::json!({}));
    }

    #[tokio::test]
    async fn fork_passes_checkpoint_as_template() {
        let (base_url, server) = mock_server(
            1,
            vec![(200, r#"{"vm_id":"vm-forked"}"#.to_string())],
        )
        .await;
        let executor = AsyncChronoVMExecutor::new(test_cfg(&base_url)).expect("executor");
        let forked = executor.fork_from_checkpoint("ckpt-42").await.expect("fork");
        assert_eq!(forked, "vm-forked");
        let requests = server.await.expect("server");
        assert_eq!(requests[0].path, "/sandboxes");
        let body = json_body(&requests[0]);
        assert_eq!(body["template"], "ckpt-42");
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
        let executor = AsyncChronoVMExecutor::new(test_cfg(&base_url)).expect("executor");
        executor.exec("warm").await.expect("warm");
        executor.sleep().await.expect("sleep");
        executor.wake().await.expect("wake");
        let requests = server.await.expect("server");
        assert_eq!(requests[2].path, "/sandboxes/vm-idle/sleep");
        assert_eq!(requests[3].path, "/sandboxes/vm-idle/wake");
    }

    #[tokio::test]
    async fn destroy_is_idempotent_on_404() {
        let (base_url, server) =
            mock_server(1, vec![(404, r#"{"error":"not found"}"#.to_string())]).await;
        let executor = AsyncChronoVMExecutor::new(test_cfg(&base_url)).expect("executor");
        executor.destroy_vm("vm-never-existed").await.expect("404 ok");
        let requests = server.await.expect("server");
        assert_eq!(requests[0].method, "DELETE");
        assert_eq!(requests[0].path, "/sandboxes/vm-never-existed");
    }

    #[test]
    fn sync_tool_executor_bash() {
        let rt = tokio::runtime::Runtime::new().expect("rt");
        let (base_url, server) = rt.block_on(async {
            mock_server(
                2,
                vec![
                    (200, r#"{"vm_id":"vm-bash"}"#.to_string()),
                    (200, r#"{"stdout":"ls output\n__CLAW_EXIT__:0\n","daemon":{"exit_code":0}}"#.to_string()),
                ],
            )
            .await
        });
        let mut executor = ChronoVMToolExecutor::new(test_cfg(&base_url)).expect("executor");
        let result = executor
            .execute("bash", r#"{"command":"ls"}"#)
            .expect("execute");
        let parsed: serde_json::Value = serde_json::from_str(&result).expect("json");
        assert_eq!(parsed["exit_code"], 0);
        rt.block_on(async { server.await.unwrap() });
    }

    #[test]
    fn sync_tool_executor_shell_alias() {
        let rt = tokio::runtime::Runtime::new().expect("rt");
        let (base_url, server) = rt.block_on(async {
            mock_server(
                2,
                vec![
                    (200, r#"{"vm_id":"vm-shell"}"#.to_string()),
                    (200, r#"{"stdout":"echo test\n__CLAW_EXIT__:0\n","daemon":{"exit_code":0}}"#.to_string()),
                ],
            )
            .await
        });
        let mut executor = ChronoVMToolExecutor::new(test_cfg(&base_url)).expect("executor");
        let result = executor
            .execute("shell", r#"{"command":"echo test"}"#)
            .expect("execute");
        let parsed: serde_json::Value = serde_json::from_str(&result).expect("json");
        assert!(parsed.get("stdout").is_some());
        rt.block_on(async { server.await.unwrap() });
    }

    #[test]
    fn sync_tool_executor_read_file() {
        let rt = tokio::runtime::Runtime::new().expect("rt");
        let (base_url, server) = rt.block_on(async {
            mock_server(
                3,
                vec![
                    (200, r#"{"vm_id":"vm-read"}"#.to_string()),
                    (200, r#"{"stdout":"","daemon":{"exit_code":0}}"#.to_string()),
                    (200, r#"{"stdout":"aGVsbG8K\n__CLAW_EXIT__:0\n"}"#.to_string()),
                ],
            )
            .await
        });
        let mut executor = ChronoVMToolExecutor::new(test_cfg(&base_url)).expect("executor");
        executor.execute("bash", r#"{"command":"echo warm"}"#).expect("warm");
        let result = executor
            .execute("read_file", r#"{"path":"/tmp/test.txt"}"#)
            .expect("execute");
        let parsed: serde_json::Value = serde_json::from_str(&result).expect("json");
        assert_eq!(parsed["path"], "/tmp/test.txt");
        rt.block_on(async { server.await.unwrap() });
    }

    #[test]
    fn sync_tool_executor_unknown_tool_errors() {
        let executor = ChronoVMToolExecutor::new(ChronoVMExecutorConfig::new(
            "http://127.0.0.1:1",
            "k",
        ))
        .expect("executor");
        let mut executor = executor;
        let err = executor.execute("unknown", "{}").unwrap_err();
        assert!(err.message().contains("unknown tool"));
    }

    #[test]
    fn sync_tool_executor_checkpoint() {
        let rt = tokio::runtime::Runtime::new().expect("rt");
        let (base_url, server) = rt.block_on(async {
            mock_server(
                3,
                vec![
                    (200, r#"{"vm_id":"vm-ckpt"}"#.to_string()),
                    (200, r#"{"stdout":"","daemon":{"exit_code":0}}"#.to_string()),
                    (200, r#"{"daemon":{"ckpt_id":"ckpt-88"}}"#.to_string()),
                ],
            )
            .await
        });
        let mut executor = ChronoVMToolExecutor::new(test_cfg(&base_url)).expect("executor");
        executor.execute("bash", r#"{"command":"echo warm"}"#).expect("warm");
        let result = executor.execute("checkpoint", "{}").expect("execute");
        let parsed: serde_json::Value = serde_json::from_str(&result).expect("json");
        assert_eq!(parsed["checkpoint_id"], "ckpt-88");
        rt.block_on(async { server.await.unwrap() });
    }

    #[test]
    fn sync_tool_executor_fork() {
        let rt = tokio::runtime::Runtime::new().expect("rt");
        let (base_url, server) = rt.block_on(async {
            mock_server(
                1,
                vec![(200, r#"{"vm_id":"vm-forked"}"#.to_string())],
            )
            .await
        });
        let mut executor = ChronoVMToolExecutor::new(test_cfg(&base_url)).expect("executor");
        let result = executor
            .execute("fork", r#"{"checkpoint_id":"ckpt-42"}"#)
            .expect("execute");
        let parsed: serde_json::Value = serde_json::from_str(&result).expect("json");
        assert_eq!(parsed["vm_id"], "vm-forked");
        rt.block_on(async { server.await.unwrap() });
    }

    #[test]
    fn sync_tool_executor_sleep() {
        let rt = tokio::runtime::Runtime::new().expect("rt");
        let (base_url, server) = rt.block_on(async {
            mock_server(
                3,
                vec![
                    (200, r#"{"vm_id":"vm-sleep"}"#.to_string()),
                    (200, r#"{"stdout":"","daemon":{"exit_code":0}}"#.to_string()),
                    (200, r#"{"ok":true}"#.to_string()),
                ],
            )
            .await
        });
        let mut executor = ChronoVMToolExecutor::new(test_cfg(&base_url)).expect("executor");
        executor.execute("bash", r#"{"command":"echo warm"}"#).expect("warm");
        let result = executor.execute("sleep", "{}").expect("execute");
        let parsed: serde_json::Value = serde_json::from_str(&result).expect("json");
        assert_eq!(parsed["ok"], true);
        rt.block_on(async { server.await.unwrap() });
    }

    #[test]
    fn sync_tool_executor_wake() {
        let rt = tokio::runtime::Runtime::new().expect("rt");
        let (base_url, server) = rt.block_on(async {
            mock_server(
                3,
                vec![
                    (200, r#"{"vm_id":"vm-wake"}"#.to_string()),
                    (200, r#"{"stdout":"","daemon":{"exit_code":0}}"#.to_string()),
                    (200, r#"{"ok":true}"#.to_string()),
                ],
            )
            .await
        });
        let mut executor = ChronoVMToolExecutor::new(test_cfg(&base_url)).expect("executor");
        executor.execute("bash", r#"{"command":"echo warm"}"#).expect("warm");
        let result = executor.execute("wake", "{}").expect("execute");
        let parsed: serde_json::Value = serde_json::from_str(&result).expect("json");
        assert_eq!(parsed["ok"], true);
        rt.block_on(async { server.await.unwrap() });
    }

    #[test]
    fn trait_object_safety() {
        fn assert_executor<T: ToolExecutor + ?Sized>() {}
        assert_executor::<ChronoVMToolExecutor>();
        fn assert_send<T: Send>() {}
        assert_send::<ChronoVMToolExecutor>();
    }

    #[test]
    fn base64_decode_invalid_char_returns_none() {
        assert_eq!(base64_decode("hello!"), None);
    }

    #[tokio::test]
    async fn create_reads_vm_id_id_and_daemon_vm_id() {
        // vm_id first.
        let (base_url, server) = mock_server(2, vec![(200, r#"{"vm_id":"a"}"#.to_string()), (200, r#"{"stdout":"","daemon":{"exit_code":0}}"#.to_string())]).await;
        let executor = AsyncChronoVMExecutor::new(test_cfg(&base_url)).expect("executor");
        executor.exec("test").await.expect("exec a");
        assert_eq!(executor.current_vm_id().await.as_deref(), Some("a"));
        server.await.unwrap();

        // top-level id fallback.
        let (base_url, server) = mock_server(2, vec![(200, r#"{"id":"b"}"#.to_string()), (200, r#"{"stdout":"","daemon":{"exit_code":0}}"#.to_string())]).await;
        let executor = AsyncChronoVMExecutor::new(test_cfg(&base_url)).expect("executor");
        executor.exec("test").await.expect("exec b");
        assert_eq!(executor.current_vm_id().await.as_deref(), Some("b"));
        server.await.unwrap();

        // daemon.vm_id fallback.
        let (base_url, server) =
            mock_server(2, vec![(200, r#"{"daemon":{"vm_id":"c"}}"#.to_string()), (200, r#"{"stdout":"","daemon":{"exit_code":0}}"#.to_string())]).await;
        let executor = AsyncChronoVMExecutor::new(test_cfg(&base_url)).expect("executor");
        executor.exec("test").await.expect("exec c");
        assert_eq!(executor.current_vm_id().await.as_deref(), Some("c"));
        server.await.unwrap();
    }
}