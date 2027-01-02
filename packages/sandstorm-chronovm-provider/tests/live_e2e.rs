use sandstorm_chronovm_provider::{
    ChronoVmSandstormProvider, SandstormProvider, SandboxQuota,
};

/// Full lifecycle E2E test: provision -> put_artifact -> exec -> get_artifact
/// -> snapshot_instance -> 2x parallel clone_fleet_cow -> hibernate/resume -> terminate.
///
/// Run with:
/// ```bash
/// export CHRONOVM_API_KEY="cvm_trk_..."
/// cargo test --test live_e2e -- --ignored
/// ```
#[tokio::test]
#[ignore]
async fn full_fleet_lifecycle() {
    let provider = ChronoVmSandstormProvider::from_api_key(std::env::var("CHRONOVM_API_KEY")
        .expect("CHRONOVM_API_KEY must be set"))
    .expect("provider");

    let quota = SandboxQuota::default();

    // Provision a base instance.
    let sandbox_id = provider.provision("lifecycle-agent", &quota).await.expect("provision");
    assert!(!sandbox_id.is_empty());

    // Upload an artifact.
    provider
        .put_artifact("lifecycle-agent", "/workspace/agent.py", b"print('hello sandstorm')")
        .await
        .expect("put_artifact");

    // Execute a command.
    let stdout = provider
        .exec("lifecycle-agent", "python3 /workspace/agent.py")
        .await
        .expect("exec");
    assert!(stdout.trim().contains("hello sandstorm"));

    // Download the artifact.
    let data = provider
        .get_artifact("lifecycle-agent", "/workspace/agent.py")
        .await
        .expect("get_artifact");
    assert!(!data.is_empty());

    // Snapshot the instance.
    let ckpt_id = provider
        .snapshot_instance("lifecycle-agent")
        .await
        .expect("snapshot_instance");
    assert!(!ckpt_id.is_empty());

    // Clone 2 parallel fleet members.
    let clone_ids = vec![
        "clone-agent-1".to_string(),
        "clone-agent-2".to_string(),
    ];
    let clones = provider
        .clone_fleet_cow(&ckpt_id, &clone_ids, &quota)
        .await
        .expect("clone_fleet_cow");
    assert_eq!(clones.len(), 2);
    assert!(clones.iter().all(|id| !id.is_empty()));

    // Hibernate an instance.
    provider
        .hibernate("lifecycle-agent")
        .await
        .expect("hibernate");

    // Resume it.
    provider
        .resume("lifecycle-agent")
        .await
        .expect("resume");

    // Terminate all instances.
    provider.terminate_all().await.expect("terminate_all");
}

/// Idempotent terminate of unknown instance should not error.
#[tokio::test]
#[ignore]
async fn idempotent_terminate_unknown() {
    let provider = ChronoVmSandstormProvider::from_api_key(std::env::var("CHRONOVM_API_KEY")
        .expect("CHRONOVM_API_KEY must be set"))
    .expect("provider");

    // Terminate an instance that was never provisioned.
    // Should succeed (engine treats 404 as success).
    provider
        .terminate("nonexistent-instance")
        .await
        .expect("terminate should be idempotent");
}