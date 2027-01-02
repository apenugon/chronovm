//! Pure-Rust community escalation crate for [Wasmtime](https://github.com/bytecodealliance/wasmtime)
//! (Apache-2.0 with LLVM-exception): run fast WASI Preview 2 components locally
//! and deterministically escalate capability-exceeding steps — native C/Python/Rust
//! toolchains, nested builds, full Linux syscalls, headless Chromium — into isolated
//! bare-metal AMD Zen 5 Linux 6.12 KVM microVMs on ChronoVM with Merkle CoW fork
//! and `$0/hr` idle sleep.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create,
//!   exec (sentinel-framed exit codes), base64 file R/W, Merkle CoW
//!   checkpoint, fork, sleep, wake, idempotent destroy, and destroy-all
//!   teardown.
//! - **[`WasiCapabilityRequest`] / [`WasiEscalationPolicy`] / [`WasiRouteDecision`]**:
//!   pure deterministic router — keeps lightweight WASI Preview 2 steps inside
//!   Wasmtime and escalates capability-exceeding steps to
//!   [`WasiRouteTarget::EscalateToChronoVmKvm`] with an exact
//!   [`WasiEscalationReason`].
//! - **[`WasmtimeBridge`] trait / [`ChronoVmWasmtimeBridge`]**: the
//!   escalation lifecycle — `provision_session`, `run_step` (POSIX `export`
//!   env handling and cwd support), `sync_preopen_file`, `read_preopen_file`,
//!   `snapshot_session`, `fork_parallel_sessions` (isolated engine clones),
//!   `sleep_session` at `$0/hr`, `wake_session`, `destroy_session`,
//!   `destroy_all`.
//! - **[`WasmtimeSession`] / [`WasmtimeStepResult`] / [`WasmtimeStepRequest`]**:
//!   structured session and step data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use wasmtime_chronovm_escalation::{
//!     ChronoVmWasmtimeBridge, WasmtimeBridge, WasiCapabilityRequest,
//!     WasiEscalationPolicy, WasiRouteTarget, WasiEscalationReason,
//!     ProvisionRequest, WasmtimeStepRequest, ForkRequest, EscalationSizing,
//! };
//!
//! # async fn example() -> Result<(), wasmtime_chronovm_escalation::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"wasmtime-agent","purpose":"escalation"}'
//! let bridge = ChronoVmWasmtimeBridge::from_api_key("cvm_trk_demo_key")?;
//!
//! // Route a WASI step: native toolchain demand escalates to KVM.
//! let policy = WasiEscalationPolicy::default();
//! let request = WasiCapabilityRequest {
//!     needs_full_syscalls: false,
//!     needs_native_toolchain: true, // cargo build inside the step
//!     needs_outbound_network: false,
//!     needs_browser: false,
//!     requested_vcpus: 4,
//!     requested_mem_mib: 2048,
//! };
//! let decision = policy.decide(&request);
//! assert!(decision.should_escalate());
//! assert_eq!(decision.reason, Some(WasiEscalationReason::NativeToolchainRequired));
//!
//! // Provision the escalation session.
//! let session = bridge
//!     .provision_session(&ProvisionRequest {
//!         session_id: "wasmtime-step-1".to_string(),
//!         template: "coding-agent".to_string(),
//!         sizing: EscalationSizing {
//!             vcpus: decision.vcpus,
//!             mem_mib: decision.mem_mib,
//!         },
//!         escalation_reason: WasiEscalationReason::NativeToolchainRequired,
//!     })
//!     .await?;
//! assert!(!session.sandbox_id.is_empty());
//!
//! // Sync a WASI preopen file into the microVM.
//! bridge
//!     .sync_preopen_file("wasmtime-step-1", "/workspace/build.rs", b"fn main() {}")
//!     .await?;
//!
//! // Read it back.
//! let bytes = bridge
//!     .read_preopen_file("wasmtime-step-1", "/workspace/build.rs")
//!     .await?;
//! assert_eq!(bytes, b"fn main() {}");
//!
//! // Run an escalated step with POSIX env + cwd support.
//! let result = bridge
//!     .run_step(
//!         &WasmtimeStepRequest::new("wasmtime-step-1", "cargo build --release")
//!             .with_cwd("/workspace")
//!             .with_env("RUSTFLAGS", "-C target-cpu=native")
//!             .with_timeout(300),
//!     )
//!     .await?;
//! assert!(result.is_success());
//!
//! // Snapshot (Merkle CoW) and fan out two parallel sessions via engine clones.
//! let ckpt_id = bridge.snapshot_session("wasmtime-step-1").await?;
//! let forks = bridge
//!     .fork_parallel_sessions(&ForkRequest {
//!         ckpt_id,
//!         session_ids: vec!["wasmtime-fork-1".to_string(), "wasmtime-fork-2".to_string()],
//!         sizing: EscalationSizing::default(),
//!     })
//!     .await?;
//! assert_eq!(forks.len(), 2);
//!
//! // Park idle sessions at $0/hr, then wake.
//! bridge.sleep_session("wasmtime-step-1").await?;
//! bridge.wake_session("wasmtime-step-1").await?;
//!
//! // Tear everything down idempotently.
//! bridge.destroy_session("wasmtime-step-1").await?;
//! bridge.destroy_session("wasmtime-fork-1").await?;
//! bridge.destroy_session("wasmtime-fork-2").await?;
//! bridge.destroy_all().await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod escalation;

pub use client::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export, build_mkdir_script,
    build_read_file_script, build_wrapped_command, build_write_file_script, decode_base64_lenient,
    encode_base64, extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error,
    map_transport_error, shell_quote, ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse,
    DaemonCreate, DaemonExec, ExecOutcome, ExecRequestPayload, ExecResponse, API_KEY_ENV,
    BASE_URL_ENV, CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE,
    DEFAULT_VCPUS, DEFAULT_WORKSPACE_DIR, EXIT_SENTINEL_PREFIX, UNKNOWN_EXIT_CODE,
    WORKSPACE_DIR_ENV,
};

pub use engine::ChronoVmEngine;

pub use error::{Error, ErrorKind};

pub use escalation::{
    ChronoVmWasmtimeBridge, EscalationSizing, ForkRequest, ProvisionRequest, WasiCapabilityRequest,
    WasiEscalationPolicy, WasiEscalationReason, WasiRouteDecision, WasiRouteTarget, WasmtimeBridge,
    WasmtimeSession, WasmtimeStepRequest, WasmtimeStepResult,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> WasiRouteTarget = || WasiRouteTarget::RunInWasmtimeWasi;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_route_target_variants() {
        assert!(WasiRouteTarget::EscalateToChronoVmKvm.is_kvm());
        assert!(!WasiRouteTarget::RunInWasmtimeWasi.is_kvm());
    }

    #[test]
    fn test_escalation_reason_strings() {
        assert_eq!(
            WasiEscalationReason::FullSyscallsRequired.as_str(),
            "full_syscalls_required"
        );
        assert_eq!(
            WasiEscalationReason::ExplicitPolicyOverride.as_str(),
            "explicit_policy_override"
        );
    }

    #[test]
    fn test_capability_request_wasm_only() {
        let req = WasiCapabilityRequest::wasm_only();
        assert!(!req.has_hard_demand());
        assert_eq!(req.requested_vcpus, 1);
    }
}