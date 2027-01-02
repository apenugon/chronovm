//! Pure-Rust community adapter crate for [Zed](https://github.com/zed-industries/zed)
//! (Apache-2.0): run the Zed Agent Panel / ACP coding agent inside isolated
//! bare-metal AMD Zen 5 Linux 6.12 KVM microVMs on ChronoVM — hardware-isolated
//! edits and commands, Merkle CoW speculative edit branching for parallel
//! candidate patches, and `$0/hr` idle workspace freezing.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create,
//!   exec (sentinel-framed exit codes), base64 file R/W, Merkle CoW
//!   checkpoint, fork, sleep, wake, idempotent destroy, and destroy-all
//!   teardown.
//! - **[`ZedAgentBackend`] trait / [`ChronoVmZedBackend`]**: the workspace
//!   lifecycle — `open_workspace`, `sync_buffer`, `read_buffer`,
//!   `run_terminal_command` (POSIX `export` env + cwd), `snapshot_workspace`,
//!   `fork_speculative_branches` (N parallel CoW branches from isolated
//!   engine clones, registered on the parent engine), `freeze_workspace`
//!   at `$0/hr`, `resume_workspace`, `close_workspace`, `close_all`.
//! - **[`ZedWorkspaceSpec`] / [`ZedAgentCommand`] / [`ZedToolResult`] /
//!   [`ZedBranchSpec`] / [`ZedBranchOutcome`]**: structured workspace,
//!   command, and branching data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use zed_chronovm_agent::{
//!     ChronoVmZedBackend, ZedAgentBackend, ZedWorkspaceSpec, ZedAgentCommand,
//!     ZedBranchSpec, ZedWorkspaceReason,
//! };
//!
//! # async fn example() -> Result<(), zed_chronovm_agent::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"zed-agent","purpose":"agent-panel"}'
//! let backend = ChronoVmZedBackend::from_api_key("cvm_trk_demo_key")?;
//!
//! // Open a hardware-isolated Agent Panel workspace.
//! let ws = backend
//!     .open_workspace(
//!         &ZedWorkspaceSpec::new("zed-ws-1", "/workspace")
//!             .with_reason(ZedWorkspaceReason::SpeculativeEditBranching)
//!             .with_env("RUSTFLAGS", "-C target-cpu=native"),
//!     )
//!     .await?;
//! assert!(!ws.sandbox_id.is_empty());
//!
//! // Sync an editor buffer into the microVM.
//! backend
//!     .sync_buffer("zed-ws-1", "/workspace/src/main.rs", b"fn main() {}")
//!     .await?;
//!
//! // Run a terminal command (POSIX env + cwd honored).
//! let result = backend
//!     .run_terminal_command(
//!         "zed-ws-1",
//!         &ZedAgentCommand::new("cargo build --release")
//!             .with_cwd("/workspace")
//!             .with_env("CARGO_TERM_COLOR", "never")
//!             .with_timeout(300),
//!     )
//!     .await?;
//! assert!(result.is_success());
//!
//! // Read the edited buffer back.
//! let bytes = backend
//!     .read_buffer("zed-ws-1", "/workspace/src/main.rs")
//!     .await?;
//! assert_eq!(bytes, b"fn main() {}");
//!
//! // Snapshot (Merkle CoW) and fan out two speculative edit branches.
//! let ckpt_id = backend.snapshot_workspace("zed-ws-1").await?;
//! let branches = backend
//!     .fork_speculative_branches(
//!         "zed-ws-1",
//!         &ZedBranchSpec::new(
//!             ckpt_id,
//!             vec!["zed-branch-a".to_string(), "zed-branch-b".to_string()],
//!         ),
//!     )
//!     .await?;
//! assert_eq!(branches.len(), 2);
//!
//! // Freeze the idle workspace at $0/hr, then resume it.
//! backend.freeze_workspace("zed-ws-1").await?;
//! backend.resume_workspace("zed-ws-1").await?;
//!
//! // Tear everything down idempotently.
//! backend.close_workspace("zed-ws-1").await?;
//! backend.close_all().await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod workspace;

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

pub use workspace::{
    ChronoVmZedBackend, ZedAgentBackend, ZedAgentCommand, ZedBranchOutcome, ZedBranchSpec,
    ZedToolResult, ZedWorkspace, ZedWorkspaceReason, ZedWorkspaceSpec,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> ZedWorkspaceReason = || ZedWorkspaceReason::IdleCostFreeze;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_workspace_reason_variants() {
        assert_eq!(
            ZedWorkspaceReason::SpeculativeEditBranching.as_str(),
            "speculative_edit_branching"
        );
        assert_eq!(
            ZedWorkspaceReason::IdleCostFreeze.as_str(),
            "idle_cost_freeze"
        );
    }

    #[test]
    fn test_workspace_spec_defaults() {
        let spec = ZedWorkspaceSpec::new("ws-1", "/workspace");
        assert_eq!(spec.template, DEFAULT_TEMPLATE);
        assert_eq!(spec.vcpus, DEFAULT_VCPUS);
        assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn test_command_defaults() {
        let cmd = ZedAgentCommand::new("ls");
        assert!(cmd.cwd.is_none());
        assert!(cmd.env.is_empty());
        assert!(cmd.timeout_secs.is_none());
        assert!(cmd.validate().is_ok());
    }
}