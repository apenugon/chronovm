//! Pure-Rust community escalation crate for [Wasmer](https://github.com/wasmerio/wasmer)
//! (MIT): Tier-0 Wasm workloads seamlessly escalate native-binary, Linux-kernel, Docker,
//! or multi-core SMP tasks to hardware-isolated ChronoVM Linux 6.12 KVM microVMs with
//! Merkle CoW checkpoints and `$0/hr` idle sleep.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create,
//!   exec (sentinel-framed exit codes), base64 file R/W, Merkle CoW
//!   checkpoint, fork (registered!), sleep, wake, idempotent destroy, and
//!   destroy-all teardown.
//! - **[`ChronoVmWasmerEscalator`] / [`WasmerKvmEscalator`]**: Wasmer's
//!   Wasm-to-KVM escalation lifecycle — `provision_kvm`, `sync_wasm_artifact`,
//!   `read_artifact`, `execute_escalated`, `checkpoint_kvm`, `fork_kvm`,
//!   `sleep_kvm`, `wake_kvm`, `destroy_kvm`.
//! - **[`ExecutionTier`]**: `Tier0Wasi` (lightweight Wasm),
//!   `Tier1KvmMicroVm` (hardware-isolated Linux KVM).
//! - **[`WorkloadCapabilities`]**: pure deterministic router — stays `Tier0Wasi`
//!   when lightweight; escalates to `Tier1KvmMicroVm` with exact `EscalationReason`
//!   when native binary, Linux syscalls, or `min_vcpus > 1` is needed.
//! - **[`EscalationSpec`]**, **[`EscalationReceipt`]**: escalation data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use wasmer_chronovm_escalation::{
//!     ChronoVmEngine, ChronoVmWasmerEscalator, WasmerKvmEscalator,
//!     WorkloadCapabilities, ExecutionTier, EscalationReason, EscalationSpec,
//! };
//!
//! # async fn example() -> Result<(), wasmer_chronovm_escalation::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"wasmer-agent","purpose":"escalation"}'
//! let engine = ChronoVmEngine::from_api_key("cvm_trk_demo_key")?;
//! let escalator = ChronoVmWasmerEscalator::arc(engine);
//!
//! // Route workload based on capabilities.
//! let caps = WorkloadCapabilities {
//!     needs_native_binary: true,
//!     needs_linux_syscalls: false,
//!     min_vcpus: 2,
//!     min_mem_mib: 2048,
//! };
//! let (tier, reason) = caps.decide_tier();
//! assert!(tier.is_kvm());
//!
//! // Provision a KVM microVM escalation.
//! let spec = EscalationSpec {
//!     name: "wasmer-workload-1".to_string(),
//!     template: "coding-agent".to_string(),
//!     vcpus: 2,
//!     mem_mib: 2048,
//!     reason: reason.unwrap_or(EscalationReason::ExplicitKvmPolicy),
//! };
//! escalator.provision_kvm(&spec).await?;
//!
//! // Sync a Wasm artifact into the microVM.
//! escalator
//!     .sync_wasm_artifact("wasmer-workload-1", "/workspace/worker.wasm", &[0, 1, 2, 3])
//!     .await?;
//!
//! // Read the artifact back.
//! let bytes = escalator
//!     .read_artifact("wasmer-workload-1", "/workspace/worker.wasm")
//!     .await?;
//! assert_eq!(bytes, vec![0, 1, 2, 3]);
//!
//! // Execute an escalated command.
//! let receipt = escalator
//!     .execute_escalated(
//!         "wasmer-workload-1",
//!         "echo hello && uname -r",
//!         Some("/workspace"),
//!         Some(30),
//!     )
//!     .await?;
//! assert!(receipt.exit_code == 0);
//!
//! // Checkpoint the KVM microVM (Merkle CoW).
//! let ckpt_id = escalator.checkpoint_kvm("wasmer-workload-1").await?;
//!
//! // Fork a parallel KVM microVM.
//! escalator
//!     .fork_kvm(&ckpt_id, "wasmer-workload-2", 2, 2048)
//!     .await?;
//!
//! // Park idle microVMs at $0/hr between escalations.
//! escalator.sleep_kvm("wasmer-workload-1").await?;
//! escalator.wake_kvm("wasmer-workload-1").await?;
//!
//! // Tear everything down idempotently.
//! escalator.destroy_kvm("wasmer-workload-1").await?;
//! escalator.destroy_kvm("wasmer-workload-2").await?;
//! escalator.engine().destroy_all_sandboxes().await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod escalation;

pub use client::{
    build_command_with_timeout, build_mkdir_script, build_read_file_script,
    build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error, map_transport_error,
    shell_quote, ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DaemonCreate,
    DaemonExec, ExecOutcome, ExecRequestPayload, ExecResponse, API_KEY_ENV, BASE_URL_ENV,
    CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
    DEFAULT_WORKSPACE_DIR, EXIT_SENTINEL_PREFIX, UNKNOWN_EXIT_CODE,
};

pub use engine::ChronoVmEngine;

pub use error::{Error, ErrorKind};

pub use escalation::{
    ChronoVmWasmerEscalator, EscalationReason, EscalationReceipt, EscalationSpec, ExecutionTier,
    WasmerKvmEscalator, WorkloadCapabilities,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> ExecutionTier = || ExecutionTier::Tier0Wasi;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }
}