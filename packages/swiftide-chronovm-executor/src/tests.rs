//! Unit tests exercising the ChronoVM Edge client against a lightweight local
//! `tokio::net::TcpListener` HTTP mock server. No external mock deps, no live API
//! calls.

use crate::{
    Command, CommandError, CommandOutput, CommandOutputChunk, ChronoVmConfig, ChronoVMExecutor,
    ToolExecutor,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Spawn a mock Edge server that answers `count` requests from `handler`, returning
/// its base URL and a join handle for the accept loop.
async fn mock_server(
    count: usize,
    handler: impl Fn(&str, usize) -> String + Send + Sync + 'static,
) -> (String, tokio::task::JoinHandle<()>) {
    let handler = std::sync::Arc::new(handler);
    let (tx, rx) = tokio::sync::oneshot::channel::<std::net::SocketAddr>();
    let server = tokio::spawn(async move {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let _ = tx.send(addr);
        for step in 0..count {
            let (mut sock, _) = listener.accept().await.expect("accept");
            let mut buf = vec![0u8; 16384];
            let n = match sock.read(&mut buf).await {
                Ok(0) | Err(_) => 0,
                Ok(n) => n,
            };
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let body = handler(&req, step);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.flush().await;
        }
    });
    let addr = rx.await.expect("addr");
    (format!("http://{addr}"), server)
}

fn encode_b64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(T[((n >> 18) & 63) as usize] as char);
        out.push(T[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(T[((n >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(T[(n & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn frame(nonce: &str, code: i32, stdout: &[u8], stderr: &[u8]) -> String {
    format!(
        "{nonce}:RC:{code}\n{nonce}:OUT:{}\n{nonce}:ERR:{}\n{nonce}:END\n",
        encode_b64(stdout),
        encode_b64(stderr)
    )
}

#[test]
fn shell_quote_escapes_single_quotes() {
    assert_eq!(crate::shell_quote("a'b"), "'a'\"'\"'b'");
}

#[test]
fn command_builders_set_current_dir_and_timeout() {
    let cmd = Command::shell("echo hi")
        .with_current_dir("/work")
        .with_timeout(std::time::Duration::from_secs(5));
    assert_eq!(cmd.current_dir_path(), Some(std::path::Path::new("/work")));
    assert_eq!(
        cmd.timeout_duration(),
        Some(&std::time::Duration::from_secs(5))
    );

    let mut cmd2 = Command::read_file("/etc/hosts");
    cmd2.current_dir("/tmp");
    assert_eq!(cmd2.current_dir_path(), Some(std::path::Path::new("/tmp")));
    cmd2.clear_current_dir();
    assert_eq!(cmd2.current_dir_path(), None);
    cmd2.timeout(std::time::Duration::from_secs(1));
    cmd2.clear_timeout();
    assert_eq!(cmd2.timeout_duration(), None);
}

#[test]
fn command_to_shell_lowers_each_variant() {

    let (s, _) = crate::command_to_shell(&Command::shell("ls -la"));
    assert_eq!(s, "ls -la");

    let (s, _) = crate::command_to_shell(&Command::shell("ls").with_current_dir("/work"));
    assert_eq!(s, "cd '/work' && ls");

    let (s, _) = crate::command_to_shell(&Command::read_file("/etc/hosts"));
    assert_eq!(s, "cat '/etc/hosts'");

    let (s, _) = crate::command_to_shell(&Command::write_file("/tmp/f", "hello"));
    assert!(s.contains("printf '%s' 'hello' > '/tmp/f'"));

    let (s, _) = crate::command_to_shell(&Command::read_file("rel.txt").with_current_dir("/work"));
    assert_eq!(s, "cd '/work' && cat 'rel.txt'");

    let (s, _) = crate::command_to_shell(&Command::write_file("nested/out.txt", "hi").with_current_dir("sub"));
    assert_eq!(
        s,
        "cd 'sub' && mkdir -p \"$(dirname 'nested/out.txt')\" && printf '%s' 'hi' > 'nested/out.txt'"
    );
}

#[test]
fn parse_framed_output_strips_cmd_done_and_decodes() {
    let out = frame("n1", 7, b"hello\x00world\n", b"warn\n");
    let raw = format!("noise\n{out}__CMD_DONE__:7\n");
    let (code, stdout, stderr) = crate::parse_framed_output(&raw, "n1").expect("parses");
    assert_eq!(code, 7);
    assert_eq!(stdout, b"hello\x00world\n");
    assert_eq!(stderr, b"warn\n");
}

#[test]
fn parse_framed_output_rejects_missing_end() {
    let err = crate::parse_framed_output("n1:RC:0\nn1:OUT:\n", "n1").unwrap_err();
    assert!(matches!(err, CommandError::Framing(_)));
}

#[test]
fn command_output_chunks_and_display() {
    let out = CommandOutput::from_chunks([
        CommandOutputChunk::Stdout(b"one".to_vec()),
        CommandOutputChunk::Stderr(b"two".to_vec()),
        CommandOutputChunk::Stdout(b"three".to_vec()),
    ]);
    let so: Vec<&[u8]> = out.stdout().collect();
    assert_eq!(so, vec![&b"one"[..], &b"three"[..]]);
    let se: Vec<&[u8]> = out.stderr().collect();
    assert_eq!(se, vec![&b"two"[..]]);
    assert_eq!(out.as_bytes(), b"onetwothree".as_slice());
    assert_eq!(out.to_string(), "onetwothree");
    assert_eq!(out.len(), 11);
    assert!(!out.is_empty());

    assert!(CommandOutput::empty().is_empty());
}

#[tokio::test]
async fn create_exec_and_idempotent_delete() {
    // create -> exec -> delete (404 on second delete path is idempotent).
    let (base_url, _h) = mock_server(3, |req, step| match step {
        0 => {
            assert!(req.contains("POST /edge/v1/sandboxes"));
            assert!(req.contains("\"template\":\"coding-agent\""));
            r#"{"vm_id":"sbx-mock1234"}"#.to_string()
        }
        1 => {
            assert!(req.contains("/exec"));
            assert!(req.contains("\"command\":"));
            let nonce = req
                .split("scv_")
                .nth(1)
                .and_then(|s| s.split(':').next())
                .map(|s| format!("scv_{s}"))
                .expect("nonce");
            serde_json::json!({
                "daemon": { "clean_stdout": frame(&nonce, 0, b"OK_FROM_MOCK\n", b"") }
            })
            .to_string()
        }
        _ => r#"{"ok":true}"#.to_string(),
    }).await;

    let cfg = ChronoVmConfig {
        base_url,
        api_key: "cvm_test".to_string(),
        template: "coding-agent".to_string(),
        vcpus: 4,
        memory_mb: 2048,
    };
    let mut exec = ChronoVMExecutor::create(cfg).await.expect("create");
    assert_eq!(exec.sandbox_id(), "sbx-mock1234");

    let out = exec
        .exec_cmd(&Command::shell("echo hello"))
        .await
        .expect("exec");
    assert_eq!(out.as_bytes(), b"OK_FROM_MOCK\n".as_slice());

    exec.stop().await.expect("stop");
    // second stop is a no-op (stopped flag).
    exec.stop().await.expect("stop again");
}

#[tokio::test]
async fn exec_nonzero_exit_maps_to_error_and_streaming_reports() {
    let (base_url, _h) = mock_server(2, |req, _step| {
        assert!(req.contains("/exec"));
        let nonce = req
            .split("scv_")
            .nth(1)
            .and_then(|s| s.split(':').next())
            .map(|s| format!("scv_{s}"))
            .expect("nonce");
        serde_json::json!({
            "daemon": { "exit_code": 0, "stdout": frame(&nonce, 2, b"partial\n", b"boom\n") }
        })
        .to_string()
    }).await;

    let cfg = ChronoVmConfig::new(base_url, "cvm_test");
    let exec = ChronoVMExecutor::attach(cfg, "sbx-nz").expect("attach");

    let err = exec
        .exec_cmd(&Command::shell("false"))
        .await
        .unwrap_err();
    match err {
        CommandError::NonZeroExit(out) => {
            let so: Vec<u8> = out.stdout().flat_map(|s| s.iter().copied()).collect();
            assert_eq!(so, b"partial\n");
        }
        other => panic!("expected NonZeroExit, got {other:?}"),
    }

    let mut seen = Vec::new();
    let res = exec
        .exec_cmd_streaming(&Command::shell("false"), &mut |chunk| {
            seen.push(chunk.as_bytes().to_vec());
        })
        .await;
    assert!(res.is_err());
    assert!(!seen.is_empty());
}

#[tokio::test]
async fn checkpoint_fork_sleep_wake_lifecycle() {
    let (base_url, _h) = mock_server(5, |req, step| match step {
        0 => r#"{"vm_id":"sbx-parent"}"#.to_string(),
        1 => r#"{"daemon":{"ckpt_id":"ckpt-42"}}"#.to_string(),
        2 => r#"{"vm_id":"sbx-forked","id":"sbx-forked"}"#.to_string(),
        3 => {
            assert!(req.contains("/sleep") && req.contains("{}"));
            r#"{"ok":true}"#.to_string()
        }
        _ => {
            assert!(req.contains("/wake") && req.contains("{}"));
            r#"{"ok":true}"#.to_string()
        }
    }).await;

    let cfg = ChronoVmConfig::new(base_url, "cvm_test");
    let exec = ChronoVMExecutor::create(cfg).await.expect("create");
    let ckpt = exec.checkpoint(Some("lab")).await.expect("checkpoint");
    assert_eq!(ckpt, "ckpt-42");

    let forked = exec.fork(&ckpt).await.expect("fork");
    assert_eq!(forked.sandbox_id(), "sbx-forked");

    exec.sleep().await.expect("sleep");
    exec.wake().await.expect("wake");
}

#[tokio::test]
async fn stream_files_reads_via_read_file() {
    let (base_url, _h) = mock_server(1, |req, _step| {
        assert!(req.contains("/exec"));
        let nonce = req
            .split("scv_")
            .nth(1)
            .and_then(|s| s.split(':').next())
            .map(|s| format!("scv_{s}"))
            .expect("nonce");
        serde_json::json!({
            "daemon": { "stdout": frame(&nonce, 0, b"file contents\n", b"") }
        })
        .to_string()
    }).await;

    let cfg = ChronoVmConfig::new(base_url, "cvm_test");
    let exec = ChronoVMExecutor::attach(cfg, "sbx-files").expect("attach");
    let files = exec
        .stream_files(std::path::Path::new("/etc/hosts"))
        .await
        .expect("stream_files");
    assert_eq!(files.len(), 1);
    assert_eq!(files[0], b"file contents\n");
}

#[tokio::test]
async fn exec_cmd_trait_object_is_send_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<ChronoVMExecutor>();
    assert_send_sync::<&dyn ToolExecutor>();
}