//! Pure-Rust community adapter crate for [zerobootdev/zeroboot](https://github.com/zerobootdev/zeroboot):
//! a lightweight sub-millisecond CoW VM sandbox orchestrator for AI agents that offloads
//! overflow and burst workloads into ChronoVM bare-metal AMD Zen 5 Linux 6.12 KVM microVMs
//! with Merkle CoW swarm cloning and `$0/hr` idle freeze.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create,
//!   exec (sentinel-framed exit codes), base64 file R/W, Merkle CoW
//!   checkpoint, fork, sleep, wake, idempotent destroy, and destroy-all
//!   teardown.
//! - **[`ZerobootVmSpec`] / [`OverflowPolicy`] / [`OverflowDecisionResult`]**:
//!   pure deterministic router — keeps lightweight, trusted workloads on the
//!   local Zeroboot host and offloads burst builds, high-vCPU/mem demands, and
//!   large swarm fanouts into KVM microVMs with exact [`OverflowReason`]s.
//! - **[`ChronoVmZerobootCloud`] / [`ZerobootCloudProvider`] trait**: the
//!   VM lifecycle — boot, exec (cwd + env), artifact I/O, CoW checkpoint,
//!   parallel CoW fork batch, freeze at `$0/hr`, thaw, destroy, and destroy-all.
//! - **[`CowForkBatch`] / [`CowBranchResult`] / [`ZerobootInstance`] / [`ZerobootInstanceState`]**:
//!   structured CoW fork and instance data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use zeroboot_chronovm_cloud::{
//!     ChronoVmZerobootCloud, ZerobootCloudProvider, ZerobootVmSpec,
//!     OverflowPolicy, CowForkBatch,
//! };
//!
//! # async fn example() -> Result<(), zeroboot_chronovm_cloud::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"zeroboot-agent","purpose":"cow-fork"}'
//! let provider = ChronoVmZerobootCloud::from_api_key("cvm_trk_demo_key")?;
//!
//! // Boot a VM from template.
//! let spec = ZerobootVmSpec::lightweight("agent-1", "coding-agent");
//! let sandbox_id = provider.boot_template(&spec).await?;
//! assert!(!sandbox_id.is_empty());
//!
//! // Execute a command.
//! let stdout = provider
//!     .exec_in_vm("agent-1", "echo hello zeroboot")
//!     .await?;
//! assert!(stdout.contains("hello zeroboot"));
//!
//! // Upload and download an artifact.
//! provider
//!     .upload_file("agent-1", "/workspace/task.py", b"print('zeroboot')")
//!     .await?;
//! let _data = provider
//!     .download_file("agent-1", "/workspace/task.py")
//!     .await?;
//!
//! // Checkpoint for parallel CoW fork (Merkle CoW).
//! let ckpt_id = provider.capture_cow_base("agent-1").await?;
//!
//! // Fork 2 parallel CoW clones.
//! let batch = CowForkBatch::new(
//!     ckpt_id,
//!     vec!["clone-1".to_string(), "clone-2".to_string()],
//!     2,
//!     2048,
//! );
//! let results = provider.fork_cow_batch(&batch).await?;
//! assert!(results.iter().all(|r| r.success));
//!
//! // Freeze idle VM at $0/hr.
//! provider.freeze_idle("agent-1").await?;
//! provider.thaw_vm("agent-1").await?;
//!
//! // Tear everything down idempotently.
//! provider.destroy_vm("agent-1").await?;
//! provider.destroy_vm("clone-1").await?;
//! provider.destroy_vm("clone-2").await?;
//! provider.destroy_all().await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod provider;
pub mod sandbox;

pub use client::{
    build_command_with_timeout, build_env_exports, build_mkdir_script, build_read_file_script,
    build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error,
    map_transport_error, shell_quote, ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse,
    DaemonCreate, DaemonExec, ExecOutcome, ExecRequestPayload, ExecResponse, API_KEY_ENV,
    BASE_URL_ENV, CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE,
    DEFAULT_VCPUS, DEFAULT_WORKSPACE_DIR, EXIT_SENTINEL_PREFIX, UNKNOWN_EXIT_CODE,
    WORKSPACE_DIR_ENV,
};

pub use engine::ChronoVmEngine;

pub use error::{Error, ErrorKind};

pub use provider::ChronoVmZerobootCloud;

pub use sandbox::{
    CowBranchResult, CowForkBatch, OverflowDecision, OverflowDecisionResult, OverflowPolicy,
    OverflowReason, ZerobootCloudProvider, ZerobootInstance, ZerobootInstanceState, ZerobootVmSpec,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> OverflowDecision = || OverflowDecision::LocalZeroboot;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_vm_spec_defaults() {
        let spec = ZerobootVmSpec::lightweight("test", "coding-agent");
        assert_eq!(spec.vcpus, 1);
        assert_eq!(spec.mem_mib, 512);
        assert_eq!(spec.cwd, "/workspace");
    }

    #[test]
    fn test_overflow_decision_variants() {
        assert!(OverflowDecision::ChronoVmCloudBurst.is_cloud());
        assert!(!OverflowDecision::LocalZeroboot.is_cloud());
    }

    #[test]
    fn test_instance_state_variants() {
        assert_eq!(ZerobootInstanceState::Ready.as_str(), "ready");
        assert_eq!(ZerobootInstanceState::Frozen.as_str(), "frozen");
        assert_eq!(ZerobootInstanceState::Terminated.as_str(), "terminated");
    }
}