use wasmtime_chronovm_escalation::{
    ChronoVmWasmtimeBridge, EscalationSizing, ForkRequest, ProvisionRequest, WasiCapabilityRequest,
    WasiEscalationPolicy, WasiEscalationReason, WasiRouteTarget, WasmtimeBridge,
    WasmtimeStepRequest,
};

/// Full lifecycle: provision -> sync_preopen_file -> run_step -> read_preopen_file
/// -> snapshot -> 2x parallel CoW fork -> sleep/wake -> destroy.
#[tokio::test]
#[ignore]
async fn live_wasmtime_full_lifecycle() {
    let bridge = ChronoVmWasmtimeBridge::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("bridge");

    let result = async {
        // Route a capability-exceeding WASI step: native toolchain + full syscalls.
        let policy = WasiEscalationPolicy::default();
        let request = WasiCapabilityRequest {
            needs_full_syscalls: true,
            needs_native_toolchain: true,
            needs_outbound_network: false,
            needs_browser: false,
            requested_vcpus: 2,
            requested_mem_mib: 2048,
        };
        let decision = policy.decide(&request);
        assert_eq!(decision.target, WasiRouteTarget::EscalateToChronoVmKvm);
        assert_eq!(
            decision.reason,
            Some(WasiEscalationReason::NativeToolchainRequired)
        );

        // Provision the escalation session.
        let session = bridge
            .provision_session(&ProvisionRequest {
                session_id: "wasmtime-e2e-session".to_string(),
                template: "coding-agent".to_string(),
                sizing: EscalationSizing {
                    vcpus: decision.vcpus,
                    mem_mib: decision.mem_mib,
                },
                escalation_reason: decision
                    .reason
                    .unwrap_or(WasiEscalationReason::ExplicitPolicyOverride),
            })
            .await?;
        assert!(!session.sandbox_id.is_empty());

        // Sync a WASI preopen file into the microVM.
        let file_bytes = b"fn main() { println!(\"hello from wasmtime escalation\"); }\n";
        bridge
            .sync_preopen_file("wasmtime-e2e-session", "/workspace/main.rs", file_bytes)
            .await?;

        // Run an escalated step: POSIX env export + cwd support.
        let step = bridge
            .run_step(
                &WasmtimeStepRequest::new(
                    "wasmtime-e2e-session",
                    "echo escalated && uname -r && pwd",
                )
                .with_cwd("/workspace")
                .with_env("WASMTIME_STEP", "kvm-escalated")
                .with_timeout(60),
            )
            .await?;
        assert_eq!(step.exit_code, 0);
        assert!(step.stdout.trim().contains("escalated"));

        // Read the preopen file back.
        let read_back = bridge
            .read_preopen_file("wasmtime-e2e-session", "/workspace/main.rs")
            .await?;
        assert_eq!(read_back, file_bytes);

        // Snapshot (Merkle CoW).
        let ckpt_id = bridge.snapshot_session("wasmtime-e2e-session").await?;
        assert!(!ckpt_id.is_empty());

        // Fan out two parallel sessions via isolated engine clones.
        let forks = bridge
            .fork_parallel_sessions(&ForkRequest {
                ckpt_id,
                session_ids: vec![
                    "wasmtime-e2e-fork-1".to_string(),
                    "wasmtime-e2e-fork-2".to_string(),
                ],
                sizing: EscalationSizing::default(),
            })
            .await?;
        assert_eq!(forks.len(), 2);
        for fork in &forks {
            assert!(!fork.sandbox_id.is_empty());
        }

        // Verify a fork inherited the preopen file (CoW correctness).
        let forked_bytes = bridge
            .read_preopen_file("wasmtime-e2e-fork-1", "/workspace/main.rs")
            .await?;
        assert_eq!(forked_bytes, file_bytes);

        // Sleep the session at $0/hr, then wake it.
        bridge.sleep_session("wasmtime-e2e-session").await?;
        bridge.wake_session("wasmtime-e2e-session").await?;

        // Tear everything down idempotently.
        bridge.destroy_session("wasmtime-e2e-session").await?;
        bridge.destroy_session("wasmtime-e2e-fork-1").await?;
        bridge.destroy_session("wasmtime-e2e-fork-2").await?;

        Ok::<(), wasmtime_chronovm_escalation::Error>(())
    }
    .await;

    // Always cleanup on completion.
    let _ = bridge.destroy_all().await;
    result.expect("live lifecycle");
}

/// Destroying an unknown session must be idempotent (no error).
#[tokio::test]
#[ignore]
async fn live_wasmtime_idempotent_destroy_unknown_session() {
    let bridge = ChronoVmWasmtimeBridge::from_api_key(
        std::env::var("CHRONOVM_API_KEY").unwrap_or_else(|_| "missing-key".to_string()),
    )
    .expect("bridge");

    let result = bridge.destroy_session("does-not-exist").await;
    let _ = bridge.destroy_all().await;
    assert!(result.is_ok());
}