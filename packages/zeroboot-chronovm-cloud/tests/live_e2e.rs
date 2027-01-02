use zeroboot_chronovm_cloud::{
    ChronoVmZerobootCloud, CowForkBatch, ZerobootCloudProvider, ZerobootVmSpec,
};

/// Full lifecycle E2E test: boot_template -> upload_file -> exec_in_vm -> download_file
/// -> capture_cow_base -> 2x parallel fork_cow_batch -> freeze_idle/thaw_vm -> destroy_vm.
///
/// Run with:
/// ```bash
/// export CHRONOVM_API_KEY="cvm_trk_..."
/// cargo test --test live_e2e -- --ignored
/// ```
#[tokio::test]
#[ignore]
async fn full_vm_lifecycle() {
    let provider = ChronoVmZerobootCloud::from_api_key(std::env::var("CHRONOVM_API_KEY")
        .expect("CHRONOVM_API_KEY must be set"))
    .expect("provider");

    // Boot a VM from template.
    let spec = ZerobootVmSpec::lightweight("lifecycle-vm", "coding-agent");
    let sandbox_id = provider.boot_template(&spec).await.expect("boot_template");
    assert!(!sandbox_id.is_empty());

    // Upload an artifact.
    provider
        .upload_file("lifecycle-vm", "/workspace/agent.py", b"print('hello zeroboot')")
        .await
        .expect("upload_file");

    // Execute a command.
    let stdout = provider
        .exec_in_vm("lifecycle-vm", "python3 /workspace/agent.py")
        .await
        .expect("exec_in_vm");
    assert!(stdout.trim().contains("hello zeroboot"));

    // Download the artifact.
    let data = provider
        .download_file("lifecycle-vm", "/workspace/agent.py")
        .await
        .expect("download_file");
    assert!(!data.is_empty());

    // Checkpoint the VM.
    let ckpt_id = provider
        .capture_cow_base("lifecycle-vm")
        .await
        .expect("capture_cow_base");
    assert!(!ckpt_id.is_empty());

    // Fork 2 parallel CoW clones.
    let batch = CowForkBatch::new(
        ckpt_id,
        vec![
            "clone-1".to_string(),
            "clone-2".to_string(),
        ],
        2,
        2048,
    );
    let results = provider.fork_cow_batch(&batch).await.expect("fork_cow_batch");
    assert_eq!(results.len(), 2);
    assert!(results.iter().all(|r| r.success));

    // Freeze the VM at $0/hr.
    provider
        .freeze_idle("lifecycle-vm")
        .await
        .expect("freeze_idle");

    // Thaw it.
    provider
        .thaw_vm("lifecycle-vm")
        .await
        .expect("thaw_vm");

    // Destroy all instances.
    provider.destroy_all().await.expect("destroy_all");
}

/// Idempotent destroy of unknown VM should not error.
#[tokio::test]
#[ignore]
async fn idempotent_destroy_unknown() {
    let provider = ChronoVmZerobootCloud::from_api_key(std::env::var("CHRONOVM_API_KEY")
        .expect("CHRONOVM_API_KEY must be set"))
    .expect("provider");

    // Destroy a VM that was never booted.
    // Should succeed (engine treats 404 as success).
    provider
        .destroy_vm("nonexistent-vm")
        .await
        .expect("destroy should be idempotent");
}