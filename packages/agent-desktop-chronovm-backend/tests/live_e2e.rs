// Live end-to-end smoke test against the real ChronoVM Edge API.
// Gated on `CHRONOVM_API_KEY`; run with:
//   CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored

use agent_desktop_chronovm_backend::{
    ChronoVmConfig, ChronoVmDesktopBackend, DesktopAction,
};

fn live_backend() -> Option<ChronoVmDesktopBackend> {
    let api_key = std::env::var("CHRONOVM_API_KEY")
        .ok()
        .filter(|s| !s.trim().is_empty())?;
    let cfg = ChronoVmConfig::new("https://chronovm.com", api_key);
    Some(ChronoVmDesktopBackend::new(cfg).expect("backend"))
}

#[tokio::test]
#[ignore]
async fn live_desktop_lifecycle() {
    let Some(backend) = live_backend() else {
        eprintln!("CHRONOVM_API_KEY not set; skipping live smoke test");
        return;
    };

    // Boot a desktop-agent microVM.
    let sandbox_id = backend.create_desktop().await.expect("create_desktop");
    assert!(!sandbox_id.is_empty());

    // Run a command via RunCommand action.
    let out = backend
        .perform(
            &sandbox_id,
            &DesktopAction::RunCommand {
                command: "echo chronovm-desktop-live-ok".to_string(),
                cwd: None,
            },
        )
        .await
        .expect("perform");
    assert_eq!(out.exit_code, 0, "stderr: {}", out.stderr);
    assert!(
        out.stdout.contains("chronovm-desktop-live-ok"),
        "stdout: {}",
        out.stdout
    );

    // File round-trip.
    let content = b"live round-trip \t byte \xf0\x9f\x98\x80\n";
    backend
        .write_file(&sandbox_id, "/tmp/desktop-live.bin", content)
        .await
        .expect("write_file");
    let read_back = backend
        .read_file(&sandbox_id, "/tmp/desktop-live.bin")
        .await
        .expect("read_file");
    assert_eq!(read_back, content, "lossless byte round-trip");

    // Checkpoint.
    let ckpt = backend.checkpoint(&sandbox_id).await.expect("checkpoint");
    assert!(!ckpt.is_empty());

    // Fork.
    let forked = backend
        .fork_desktop(&ckpt, 2, 2048)
        .await
        .expect("fork");
    assert!(!forked.is_empty());

    // Verify forked desktop inherited the written file, then sleep and wake.
    let fork_read = backend
        .read_file(&forked, "/tmp/desktop-live.bin")
        .await
        .expect("fork read_file");
    assert_eq!(fork_read, content, "fork inherited file");

    backend.sleep(&forked).await.expect("sleep");
    backend.wake(&forked).await.expect("wake");

    // Destroy both.
    backend.destroy(&sandbox_id).await.expect("destroy");
    backend.destroy(&forked).await.expect("destroy");
}

#[tokio::test]
#[ignore]
async fn live_desktop_actions() {
    let Some(backend) = live_backend() else {
        eprintln!("CHRONOVM_API_KEY not set; skipping live smoke test");
        return;
    };

    // Provision a sandbox.
    let sandbox_id = backend.ensure_sandbox().await.expect("ensure_sandbox");

    // Capture a screenshot (just checks it doesn't error; file may or may not exist).
    let _ = backend
        .perform(
            &sandbox_id,
            &DesktopAction::CaptureScreen {
                path: "/tmp/live-screenshot.png".to_string(),
            },
        )
        .await;

    // Write and read via the DesktopAction surface.
    let content = "live desktop action test";
    let encoded = agent_desktop_chronovm_backend::client::encode_base64(content.as_bytes());
    backend
        .perform(
            &sandbox_id,
            &DesktopAction::WriteFile {
                path: "/tmp/desktop-action-test.txt".to_string(),
                content: encoded,
            },
        )
        .await
        .expect("write via action");

    let result = backend
        .perform(
            &sandbox_id,
            &DesktopAction::ReadFile("/tmp/desktop-action-test.txt".to_string()),
        )
        .await
        .expect("read via action");

    assert_eq!(result.exit_code, 0);
    assert_eq!(result.bytes, Some(content.as_bytes().to_vec()));

    let _ = backend.destroy_active().await;
}