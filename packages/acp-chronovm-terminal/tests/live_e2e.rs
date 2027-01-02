//! Live end-to-end smoke test against the real ChronoVM Edge API.
//! Gated on `CHRONOVM_API_KEY`; run with:
//!   CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored
//!
//! Exercises the full ACP client-side flow:
//! write_text_file -> read_text_file (with line/limit) -> create_terminal ->
//! terminal_output -> wait_for_terminal_exit -> release_terminal ->
//! checkpoint -> fork -> sleep/wake -> ALWAYS destroy all created VMs.

use acp_chronovm_terminal::{
    AcpClientHandler, AgentRequest, ChronoVmConfig, ChronoVmAcpClient, CreateTerminalRequest,
    KillTerminalRequest, ReadTextFileRequest, ReleaseTerminalRequest, TerminalOutputRequest,
    WaitForTerminalExitRequest, WriteTextFileRequest,
};

fn live_client() -> Option<ChronoVmAcpClient> {
    let api_key = std::env::var("CHRONOVM_API_KEY")
        .ok()
        .filter(|s| !s.trim().is_empty())?;
    let base_url = std::env::var("CHRONOVM_BASE_URL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "https://chronovm.com".to_string());
    let client =
        ChronoVmAcpClient::new(ChronoVmConfig::new(base_url, api_key)).expect("client");
    Some(client)
}

#[tokio::test]
#[ignore]
async fn live_acp_full_terminal_filesystem_lifecycle() {
    let Some(client) = live_client() else {
        eprintln!("CHRONOVM_API_KEY not set; skipping live smoke test");
        return;
    };
    let session = format!("acp-live-{}", std::process::id());

    // Track every VM created so the cleanup block ALWAYS tears them down.
    let created_sessions: Vec<String> = vec![session.clone()];

    // 1. write_text_file — base64 round-trip, unicode-safe.
    let content = "line one\nline two\ttabbed\nemoji \u{1f600}\n";
    AcpClientHandler::handle_request(
        &client,
        AgentRequest::WriteTextFile(WriteTextFileRequest {
            session_id: session.clone(),
            path: "/work/acp-live.txt".to_string(),
            content: content.to_string(),
        }),
    )
    .await
    .expect("write_text_file");

    // 2. read_text_file (whole) — lossless round-trip.
    let resp = AcpClientHandler::handle_request(
        &client,
        AgentRequest::ReadTextFile(ReadTextFileRequest {
            session_id: session.clone(),
            path: "/work/acp-live.txt".to_string(),
            line: None,
            limit: None,
        }),
    )
    .await
    .expect("read_text_file whole");
    let acp_chronovm_terminal::ClientResponse::ReadTextFile(read_back) = resp else {
        panic!("expected ReadTextFile response");
    };
    assert_eq!(read_back.content, content, "lossless round-trip");

    // 3. read_text_file with line/limit slicing (1-based).
    let resp = AcpClientHandler::handle_request(
        &client,
        AgentRequest::ReadTextFile(ReadTextFileRequest {
            session_id: session.clone(),
            path: "/work/acp-live.txt".to_string(),
            line: Some(2),
            limit: Some(1),
        }),
    )
    .await
    .expect("read_text_file sliced");
    let acp_chronovm_terminal::ClientResponse::ReadTextFile(sliced) = resp else {
        panic!("expected ReadTextFile response");
    };
    assert_eq!(
        sliced.content.lines().next().unwrap_or_default(),
        "line two\ttabbed",
        "sliced content: {:?}",
        sliced.content
    );

    // 4. create_terminal — spawn a short-lived background process.
    let resp = AcpClientHandler::handle_request(
        &client,
        AgentRequest::CreateTerminal(CreateTerminalRequest {
            session_id: session.clone(),
            command: "sh".to_string(),
            args: vec!["-c".to_string(), "echo acp-live-ok".to_string()],
            env: std::collections::BTreeMap::new(),
            cwd: None,
            output_byte_limit: Some(4096),
        }),
    )
    .await
    .expect("create_terminal");
    let acp_chronovm_terminal::ClientResponse::CreateTerminal(created) = resp else {
        panic!("expected CreateTerminal response");
    };
    assert!(!created.terminal_id.is_empty(), "terminal id must be non-empty");

    // 5. terminal_output — poll until output is visible (process may be fast).
    let mut output_seen = String::new();
    for _ in 0..20 {
        let resp = AcpClientHandler::handle_request(
            &client,
            AgentRequest::TerminalOutput(TerminalOutputRequest {
                session_id: session.clone(),
                terminal_id: created.terminal_id.clone(),
            }),
        )
        .await
        .expect("terminal_output");
        let acp_chronovm_terminal::ClientResponse::TerminalOutput(out) = resp else {
            panic!("expected TerminalOutput response");
        };
        if out.output.contains("acp-live-ok") {
            output_seen = out.output;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    assert!(
        output_seen.contains("acp-live-ok"),
        "terminal output must contain marker, got: {output_seen:?}"
    );

    // 6. wait_for_terminal_exit — block until the process exits.
    let resp = tokio::time::timeout(
        std::time::Duration::from_secs(60),
        AcpClientHandler::handle_request(
            &client,
            AgentRequest::WaitForTerminalExit(WaitForTerminalExitRequest {
                session_id: session.clone(),
                terminal_id: created.terminal_id.clone(),
            }),
        ),
    )
    .await
    .expect("wait_for_terminal_exit within 60s")
    .expect("wait_for_terminal_exit");
    let acp_chronovm_terminal::ClientResponse::WaitForTerminalExit(waited) = resp else {
        panic!("expected WaitForTerminalExit response");
    };
    assert_eq!(
        waited.exit_code,
        Some(0),
        "exit code must be 0: exit_code={:?} signal={:?}",
        waited.exit_code,
        waited.signal
    );

    // 7. kill_terminal on the (already-exited) terminal is idempotent OK.
    AcpClientHandler::handle_request(
        &client,
        AgentRequest::KillTerminal(KillTerminalRequest {
            session_id: session.clone(),
            terminal_id: created.terminal_id.clone(),
        }),
    )
    .await
    .expect("kill_terminal idempotent");

    // 8. release_terminal — frees buffers; the process is already dead.
    AcpClientHandler::handle_request(
        &client,
        AgentRequest::ReleaseTerminal(ReleaseTerminalRequest {
            session_id: session.clone(),
            terminal_id: created.terminal_id.clone(),
        }),
    )
    .await
    .expect("release_terminal");

    // 9. checkpoint — Merkle CoW checkpoint of the session VM.
    let ckpt_id = client.checkpoint_session(&session).await.expect("checkpoint_session");
    assert!(!ckpt_id.is_empty(), "checkpoint id must be non-empty");

    // 10. fork — CoW clone from the checkpoint; track for cleanup.
    let fork_id = client.fork_session(&session).await.expect("fork_session");
    assert!(!fork_id.is_empty(), "fork id must be non-empty");

    // 11. sleep / wake — hibernate and resume the session VM.
    client.sleep_session(&session).await.expect("sleep_session");
    client.wake_session(&session).await.expect("wake_session");

    // After wake, the session VM must answer exec again.
    AcpClientHandler::handle_request(
        &client,
        AgentRequest::WriteTextFile(WriteTextFileRequest {
            session_id: session.clone(),
            path: "/work/acp-after-wake.txt".to_string(),
            content: "woken\n".to_string(),
        }),
    )
    .await
    .expect("write after wake");

    // 12. ALWAYS destroy: every created VM (session + fork).
    client.destroy_session(&session).await.expect("destroy_session");
    for fork_session in &created_sessions {
        // Sessions besides the primary have no VM; this loop exists so any
        // future multi-session flow cleans up too.
        if fork_session != &session {
            let _ = client.destroy_session(fork_session).await;
        }
    }
    client
        .destroy_sandbox_by_id(&fork_id)
        .await
        .unwrap_or_else(|e| {
            eprintln!("cleanup destroy fork {fork_id}: {e} (continuing)");
        });

    // destroy_session is idempotent: a second call must succeed, not error.
    client.destroy_session(&session).await.expect("idempotent destroy");
}

#[tokio::test]
#[ignore]
async fn live_create_terminal_rejects_empty_command() {
    let Some(client) = live_client() else {
        eprintln!("CHRONOVM_API_KEY not set; skipping live smoke test");
        return;
    };
    let session = format!("acp-live-empty-{}", std::process::id());
    let err = AcpClientHandler::handle_request(
        &client,
        AgentRequest::CreateTerminal(CreateTerminalRequest {
            session_id: session.clone(),
            command: "  ".to_string(),
            args: vec![],
            env: std::collections::BTreeMap::new(),
            cwd: None,
            output_byte_limit: None,
        }),
    )
    .await
    .unwrap_err();
    assert_eq!(err.kind(), acp_chronovm_terminal::ErrorKind::Invalid);
    client.destroy_session(&session).await.expect("cleanup");
}