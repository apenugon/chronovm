use wasmer_chronovm_escalation::{
    ChronoVmWasmerEscalator, EscalationReason, EscalationSpec, WasmerKvmEscalator,
};

#[tokio::test]
#[ignore]
async fn live_wasmer_kvm_full_lifecycle() {
    let escalator = ChronoVmWasmerEscalator::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("escalator");

    let result = async {
        // Provision KVM microVM.
        let spec = EscalationSpec {
            name: "wasmer-e2e-workload".to_string(),
            template: "coding-agent".to_string(),
            vcpus: 2,
            mem_mib: 2048,
            reason: EscalationReason::NativeBinaryRequired,
        };
        escalator.provision_kvm(&spec).await?;

        // Sync Wasm artifact.
        let wasm_bytes = [0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00]; // minimal Wasm header
        escalator
            .sync_wasm_artifact("wasmer-e2e-workload", "/workspace/worker.wasm", &wasm_bytes)
            .await?;

        // Read artifact back.
        let read_back = escalator
            .read_artifact("wasmer-e2e-workload", "/workspace/worker.wasm")
            .await?;
        assert_eq!(read_back, wasm_bytes);

        // Execute escalated command.
        let receipt = escalator
            .execute_escalated(
                "wasmer-e2e-workload",
                "echo hello && uname -r && pwd",
                Some("/workspace"),
                Some(30),
            )
            .await?;
        assert_eq!(receipt.exit_code, 0);
        assert!(receipt.stdout.contains("hello"));

        // Checkpoint KVM.
        let ckpt_id = escalator.checkpoint_kvm("wasmer-e2e-workload").await?;
        assert!(!ckpt_id.is_empty());

        // Fork from checkpoint.
        escalator
            .fork_kvm(&ckpt_id, "wasmer-e2e-fork", 2, 2048)
            .await?;

        // Read artifact from fork.
        let forked_bytes = escalator
            .read_artifact("wasmer-e2e-fork", "/workspace/worker.wasm")
            .await?;
        assert_eq!(forked_bytes, wasm_bytes);

        // Sleep idle KVM at $0/hr.
        escalator.sleep_kvm("wasmer-e2e-workload").await?;

        // Wake it back.
        escalator.wake_kvm("wasmer-e2e-workload").await?;

        // Destroy all.
        escalator.destroy_kvm("wasmer-e2e-workload").await?;
        escalator.destroy_kvm("wasmer-e2e-fork").await?;

        Ok::<(), wasmer_chronovm_escalation::Error>(())
    }
    .await;

    // Always cleanup on completion.
    let _ = escalator.engine().destroy_all_sandboxes().await;
    result.expect("live lifecycle");
}

#[tokio::test]
#[ignore]
async fn live_wasmer_idempotent_destroy_unknown_workload() {
    let escalator = ChronoVmWasmerEscalator::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("escalator");

    let result = escalator.destroy_kvm("does-not-exist").await;
    let _ = escalator.engine().destroy_all_sandboxes().await;
    assert!(result.is_ok());
}