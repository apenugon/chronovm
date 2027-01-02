// Live E2E tests: gated on CHRONOVM_API_KEY env var.
// These tests hit the real ChronoVM Edge API.

use std::path::Path;
use vibe_kanban_chronovm_executor::{
    ChronoVmCodingAgentExecutor, ChronoVmConfig, ExecutionEnv, StandardCodingAgentExecutor,
};

#[tokio::test]
#[ignore]
async fn live_spawn_and_follow_up() {
    // Gated on CHRONOVM_API_KEY
    let api_key = match ChronoVmConfig::from_lookup("CHRONOVM_API_KEY") {
        Some(k) => k,
        None => {
            eprintln!("Skipping live test: CHRONOVM_API_KEY not set");
            return;
        }
    };

    let cfg = ChronoVmConfig::new("https://chronovm.com", api_key)
        .with_template("coding-agent")
        .with_vcpus(2)
        .with_mem_mib(2048);
    let exec = ChronoVmCodingAgentExecutor::new(cfg).expect("executor");

    let env = ExecutionEnv::default();

    // Spawn a fresh session.
    let session = exec
        .spawn(Path::new("/work"), "echo hello from chronovm", &env)
        .await
        .expect("spawn");
    assert!(!session.session_id.is_empty());
    assert!(!session.sandbox_id.is_empty());
    assert!(!session.checkpoint_id.is_empty());

    // Follow-up without fork (reuse sandbox).
    let follow = exec
        .spawn_follow_up(
            Path::new("/work"),
            "echo follow up",
            &session.session_id,
            None,
            &env,
        )
        .await
        .expect("follow_up");
    assert_eq!(follow.sandbox_id, session.sandbox_id);

    // Sleep and wake.
    exec.sleep_session(&session.session_id).await.expect("sleep");
    exec.wake_session(&session.session_id).await.expect("wake");

    // Cleanup.
    exec.destroy_session(&session.session_id).await.expect("destroy");
}

#[tokio::test]
#[ignore]
async fn live_file_io() {
    let api_key = match ChronoVmConfig::from_lookup("CHRONOVM_API_KEY") {
        Some(k) => k,
        None => {
            eprintln!("Skipping live test: CHRONOVM_API_KEY not set");
            return;
        }
    };

    let cfg = ChronoVmConfig::new("https://chronovm.com", api_key)
        .with_vcpus(2)
        .with_mem_mib(2048);
    let exec = ChronoVmCodingAgentExecutor::new(cfg).expect("executor");

    let env = ExecutionEnv::default();
    let session = exec
        .spawn(Path::new("/work"), "echo test", &env)
        .await
        .expect("spawn");

    // Write a file.
    let content = b"hello from rust";
    exec.write_file(&session.sandbox_id, "/work/test.txt", content)
        .await
        .expect("write_file");

    // Read it back.
    let decoded = exec
        .read_file(&session.sandbox_id, "/work/test.txt")
        .await
        .expect("read_file");
    assert_eq!(decoded, content);

    // Read as string.
    let text = exec
        .read_file_str(&session.sandbox_id, "/work/test.txt")
        .await
        .expect("read_file_str");
    assert_eq!(text, "hello from rust");

    exec.destroy_session(&session.session_id).await.expect("destroy");
}

#[tokio::test]
#[ignore]
async fn live_checkpoint_and_fork() {
    let api_key = match ChronoVmConfig::from_lookup("CHRONOVM_API_KEY") {
        Some(k) => k,
        None => {
            eprintln!("Skipping live test: CHRONOVM_API_KEY not set");
            return;
        }
    };

    let cfg = ChronoVmConfig::new("https://chronovm.com", api_key)
        .with_vcpus(2)
        .with_mem_mib(2048);
    let exec = ChronoVmCodingAgentExecutor::new(cfg).expect("executor");

    let env = ExecutionEnv::default();
    let session = exec
        .spawn(Path::new("/work"), "first turn", &env)
        .await
        .expect("spawn");

    // Register a checkpoint for branching.
    exec.register_checkpoint("msg-0", &session.checkpoint_id).await;

    // Fork from the checkpoint.
    let branched = exec
        .spawn_follow_up(
            Path::new("/work"),
            "branch from message 0",
            &session.session_id,
            Some("msg-0"),
            &env,
        )
        .await
        .expect("follow_up with fork");
    assert_ne!(branched.sandbox_id, session.sandbox_id);

    // Cleanup both sessions.
    exec.destroy_session(&session.session_id).await.expect("destroy 1");
    exec.destroy_session(&branched.session_id).await.expect("destroy 2");
}