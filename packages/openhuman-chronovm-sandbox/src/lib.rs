//! Pure-Rust community adapter crate for [tinyhumansai/openhuman](https://github.com/tinyhumansai/openhuman)
//! (MIT): a high-density open-source Rust agent harness that offloads untrusted
//! skills, burst builds, or browser tasks from a lightweight VPS into isolated
//! bare-metal Linux 6.12 KVM microVMs on ChronoVM, with Merkle CoW swarm
//! fanout and `$0/hr` sleep between agent heartbeats.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create,
//!   exec (sentinel-framed exit codes), base64 file R/W, Merkle CoW
//!   checkpoint, fork, sleep, wake, idempotent destroy, and destroy-all
//!   teardown.
//! - **[`SkillIsolationPolicy`] / [`OffloadDecision`] / [`SkillDescriptor`]**:
//!   pure deterministic router — keeps lightweight, trusted skills on the
//!   OpenHuman VPS and offloads untrusted skills, burst builds, browser
//!   tasks, and heavy workloads into KVM microVMs with exact [`OffloadReason`]s.
//! - **[`ChronoVmOpenHumanSandbox`] / [`OpenHumanSandbox`] trait**: the
//!   skill-sandbox lifecycle — create, upload/download, run, checkpoint,
//!   parallel CoW fanout for multi-agent skill trials, sleep at `$0/hr`,
//!   wake, and destroy.
//! - **[`SkillRunOutcome`] / [`SkillSandboxSpec`]**: structured skill-run
//!   data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use openhuman_chronovm_sandbox::{
//!     ChronoVmOpenHumanSandbox, OpenHumanSandbox, SkillIsolationPolicy,
//!     SkillDescriptor, SkillSandboxSpec,
//! };
//!
//! # async fn example() -> Result<(), openhuman_chronovm_sandbox::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"openhuman-agent","purpose":"skill-offload"}'
//! let sandbox = ChronoVmOpenHumanSandbox::from_api_key("cvm_trk_demo_key")?;
//!
//! // Route an untrusted skill via the isolation policy.
//! let policy = SkillIsolationPolicy::default();
//! let skill = SkillDescriptor {
//!     name: "community-web-scraper".to_string(),
//!     trust_tier: 80, // untrusted, community skill
//!     requires_isolation: false,
//!     is_burst_build: false,
//!     is_browser_task: true,
//!     estimated_runtime_secs: 5,
//!     min_vcpus: 1,
//!     min_mem_mib: 1024,
//! };
//! let decision = policy.decide(&skill);
//! assert!(decision.should_offload());
//!
//! // Provision a KVM microVM sandbox for the skill trial.
//! let spec = SkillSandboxSpec::from_decision("skill-trial-1", &decision);
//! sandbox.create_skill_sandbox(&spec).await?;
//!
//! // Upload the skill payload and run it.
//! sandbox
//!     .upload_file("skill-trial-1", "/workspace/skill.py", b"print('hi')")
//!     .await?;
//! let outcome = sandbox
//!     .run_skill("skill-trial-1", "python3 /workspace/skill.py", Some("/workspace"), Some(30))
//!     .await?;
//! assert!(outcome.is_success());
//!
//! // Checkpoint for parallel skill-trial fanout (Merkle CoW).
//! let ckpt_id = sandbox.checkpoint("skill-trial-1").await?;
//! let mut set = sandbox.fanout_parallel(
//!     &ckpt_id,
//!     &["skill-trial-2".to_string(), "skill-trial-3".to_string()],
//!     "python3 /workspace/skill.py",
//!     2,
//!     2048,
//!     Some(30),
//! );
//! while let Some(branch) = set.join_next().await {
//!     if let Ok(branch_outcome) = branch {
//!         assert!(branch_outcome.is_success());
//!     }
//! }
//!
//! // Park idle microVMs at $0/hr between agent heartbeats.
//! sandbox.sleep("skill-trial-1").await?;
//! sandbox.wake("skill-trial-1").await?;
//!
//! // Tear everything down idempotently.
//! sandbox.destroy("skill-trial-1").await?;
//! sandbox.destroy("skill-trial-2").await?;
//! sandbox.destroy("skill-trial-3").await?;
//! sandbox.teardown_all().await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod sandbox;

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

pub use sandbox::{
    ChronoVmOpenHumanSandbox, FanoutBranchOutcome, OffloadDecision, OffloadReason, OpenHumanSandbox,
    SkillDescriptor, SkillExecutionLocation, SkillIsolationPolicy, SkillRunOutcome,
    SkillSandboxSpec,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> SkillExecutionLocation = || SkillExecutionLocation::LocalVps;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }
}