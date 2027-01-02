//! Pure-Rust community adapter crate for [deeplethe/sandstorm](https://github.com/deeplethe/sandstorm):
//! a high-density Rust AI agent sandbox orchestrator that plugs ChronoVM
//! bare-metal AMD Zen 5 Linux 6.12 KVM microVMs with Merkle CoW swarm cloning
//! and `$0/hr` idle freeze into Sandstorm fleets as a burst/cloud provider.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create,
//!   exec (sentinel-framed exit codes), base64 file R/W, Merkle CoW
//!   checkpoint, fork, sleep, wake, idempotent destroy, and destroy-all
//!   teardown.
//! - **[`SandboxQuota`] / [`PlacementRouter`] / [`PlacementDecision`]**:
//!   pure deterministic router — keeps lightweight, trusted instances on the
//!   local host and offloads untrusted workloads, burst builds, browser
//!   tasks, and resource-heavy instances into KVM microVMs with exact
//!   [`PlacementReason`]s.
//! - **[`ChronoVmSandstormProvider`] / [`SandstormProvider`] trait**: the
//!   fleet lifecycle — provision, exec, artifact I/O, snapshot, parallel CoW
//!   fleet clone, hibernate at `$0/hr`, resume, terminate, and terminate-all.
//! - **[`SandstormInstance`] / [`InstanceState`] / [`FleetPlacement`]**:
//!   structured fleet data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use sandstorm_chronovm_provider::{
//!     ChronoVmSandstormProvider, SandstormProvider, SandboxQuota,
//!     PlacementRouter, InstanceDescriptor, FleetPlacement,
//! };
//!
//! # async fn example() -> Result<(), sandstorm_chronovm_provider::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"sandstorm-agent","purpose":"fleet-burst"}'
//! let provider = ChronoVmSandstormProvider::from_api_key("cvm_trk_demo_key")?;
//!
//! // Route an untrusted workload via the placement router.
//! let router = PlacementRouter::default();
//! let instance = InstanceDescriptor {
//!     name: "agent-1".to_string(),
//!     trust_tier: 80, // untrusted, community agent
//!     requires_isolation: false,
//!     is_burst_build: true, // burst build
//!     is_browser_task: false,
//!     min_vcpus: 2,
//!     min_mem_mib: 2048,
//! };
//! let decision = router.decide(&instance);
//! assert!(decision.should_offload());
//! assert_eq!(decision.location, FleetPlacement::ChronoVmBurst);
//!
//! // Provision a KVM microVM instance with conservative quota.
//! let quota = SandboxQuota::default();
//! let sandbox_id = provider.provision("agent-1", &quota).await?;
//! assert!(!sandbox_id.is_empty());
//!
//! // Upload an artifact and run a command.
//! provider
//!     .put_artifact("agent-1", "/workspace/task.py", b"print('sandstorm')")
//!     .await?;
//! let stdout = provider
//!     .exec("agent-1", "python3 /workspace/task.py")
//!     .await?;
//! assert!(stdout.contains("sandstorm"));
//!
//! // Download the artifact.
//! let _data = provider.get_artifact("agent-1", "/workspace/task.py").await?;
//!
//! // Snapshot for parallel fleet clone (Merkle CoW).
//! let ckpt_id = provider.snapshot_instance("agent-1").await?;
//! let mut clone_ids = vec![
//!     "agent-2".to_string(),
//!     "agent-3".to_string(),
//! ];
//! let clone_results = provider
//!     .clone_fleet_cow(&ckpt_id, &clone_ids, &quota)
//!     .await?;
//! assert_eq!(clone_results.len(), 2);
//!
//! // Hibernate idle instances at $0/hr between heartbeats.
//! provider.hibernate("agent-1").await?;
//! provider.resume("agent-1").await?;
//!
//! // Tear everything down idempotently.
//! provider.terminate("agent-1").await?;
//! provider.terminate("agent-2").await?;
//! provider.terminate("agent-3").await?;
//! provider.terminate_all().await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod fleet;

pub use client::{
    build_command_with_timeout, build_mkdir_script, build_read_file_script,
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

pub use fleet::{
    ChronoVmSandstormProvider, FleetPlacement, InstanceDescriptor, InstanceState,
    PlacementDecision, PlacementReason, PlacementRouter, SandboxQuota, SandstormInstance,
    SandstormProvider,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> FleetPlacement = || FleetPlacement::LocalHost;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_quota_default() {
        let q = SandboxQuota::default();
        assert_eq!(q.vcpus, 2);
        assert_eq!(q.mem_mib, 2048);
        assert_eq!(q.timeout_secs, 60);
        assert_eq!(q.max_concurrent_forks, 8);
    }

    #[test]
    fn test_placement_location_variants() {
        assert!(FleetPlacement::ChronoVmBurst.is_microvm());
        assert!(!FleetPlacement::LocalHost.is_microvm());
    }

    #[test]
    fn test_instance_state_variants() {
        assert_eq!(InstanceState::Ready.as_str(), "ready");
        assert_eq!(InstanceState::Hibernated.as_str(), "hibernated");
        assert_eq!(InstanceState::Terminating.as_str(), "terminating");
        assert_eq!(InstanceState::Terminated.as_str(), "terminated");
    }
}