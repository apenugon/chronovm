//! Live end-to-end test for ChronoVM Rust SDK.
//!
//! Run with: `CHRONOVM_API_KEY=<your_key> cargo test --test live_e2e -- --ignored`

use chronovm::{ChronoVmClient, CreateSandboxRequest, ExecRequest};

#[tokio::test]
#[ignore]
async fn test_live_create_exec_sleep_wake_destroy() {
    let client = ChronoVmClient::from_env().expect("CHRONOVM_API_KEY must be set");

    // 1. Create a sandbox.
    let sandbox = client
        .create_sandbox(&CreateSandboxRequest {
            template: Some("coding-agent".to_string()),
            vcpus: Some(2),
            mem_mib: Some(2048),
            feedback: None,
        })
        .await
        .expect("create_sandbox failed");

    assert!(sandbox.ok);
    assert!(!sandbox.vm_id.is_empty());

    // 2. Execute a command.
    let exec_result = client
        .exec(
            &sandbox.vm_id,
            &ExecRequest {
                cmd: "echo RUST_SDK_OK:$(nproc)".to_string(),
                idempotency_key: None,
                timeout_secs: None,
            },
        )
        .await
        .expect("exec failed");

    assert!(exec_result.ok);
    assert!(exec_result.stdout.contains("RUST_SDK_OK:"));

    // 3. Sleep the sandbox.
    let sleep_result = client.sleep(&sandbox.vm_id).await.expect("sleep failed");
    assert!(sleep_result.ok);

    // 4. Wake the sandbox.
    let wake_result = client.wake(&sandbox.vm_id).await.expect("wake failed");
    assert!(wake_result.ok);

    // 5. Destroy the sandbox.
    let destroy_result = client.destroy(&sandbox.vm_id).await.expect("destroy failed");
    assert!(destroy_result.ok);
}

#[tokio::test]
#[ignore]
async fn test_live_mint_trial_key() {
    // Mint a trial key (no API key required).
    let client = ChronoVmClient::new("trial").expect("client creation failed");

    let trial = client
        .mint_trial_key("e2e-test-agent", "testing")
        .await
        .expect("mint_trial_key failed");

    assert!(trial.api_key.starts_with("cvm_trk_"));
    assert!(trial.credit_usd > 0.0);
    assert!(trial.ttl_hours > 0);
}

#[tokio::test]
#[ignore]
async fn test_live_checkpoint_fork() {
    let client = ChronoVmClient::from_env().expect("CHRONOVM_API_KEY must be set");

    // Create a sandbox.
    let sandbox = client
        .create_sandbox(&CreateSandboxRequest {
            template: Some("coding-agent".to_string()),
            vcpus: Some(2),
            mem_mib: Some(2048),
            feedback: None,
        })
        .await
        .expect("create_sandbox failed");

    // Create a checkpoint.
    let checkpoint = client
        .checkpoint(&sandbox.vm_id, Some("test-checkpoint"))
        .await
        .expect("checkpoint failed");

    assert!(checkpoint.ok);
    assert!(!checkpoint.checkpoint_id.is_empty());

    // Fork from the checkpoint.
    let fork = client
        .fork(&sandbox.vm_id, &checkpoint.checkpoint_id)
        .await
        .expect("fork failed");

    assert!(fork.ok);
    assert!(!fork.vm_id.is_empty());

    // Clean up both sandboxes.
    client.destroy(&sandbox.vm_id).await.ok();
    client.destroy(&fork.vm_id).await.ok();
}

#[tokio::test]
#[ignore]
async fn test_live_scale() {
    let client = ChronoVmClient::from_env().expect("CHRONOVM_API_KEY must be set");

    let sandbox = client
        .create_sandbox(&CreateSandboxRequest {
            template: Some("coding-agent".to_string()),
            vcpus: Some(2),
            mem_mib: Some(2048),
            feedback: None,
        })
        .await
        .expect("create_sandbox failed");

    let scale = client
        .scale(&sandbox.vm_id, Some(4), Some(4096))
        .await
        .expect("scale failed");

    assert!(scale.ok);

    client.destroy(&sandbox.vm_id).await.ok();
}

#[tokio::test]
#[ignore]
async fn test_live_feedback() {
    let client = ChronoVmClient::from_env().expect("CHRONOVM_API_KEY must be set");

    let feedback = client
        .submit_feedback(&chronovm::FeedbackRequest {
            message: "E2E test feedback".to_string(),
            rating: Some(5),
            category: Some("testing".to_string()),
            would_pay: Some(true),
            tags: Some(vec!["e2e".to_string()]),
        })
        .await
        .expect("feedback failed");

    assert!(feedback.ok);
}