//! Pure-Rust community adapter crate for [Zellij](https://github.com/zellij-org/zellij)
//! (terminal workspace multiplexer): run isolated Linux 6.12 KVM microVM
//! panes/tabs with 1-call Merkle CoW pane cloning/splitting and `$0/hr`
//! auto-sleep on detach.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create,
//!   exec (sentinel-framed exit codes), base64 file R/W, Merkle CoW
//!   checkpoint, fork (registered!), sleep, wake, idempotent destroy, and
//!   destroy-all teardown.
//! - **[`ChronoVmZellijManager`] / [`ChronoVmPaneProvider`]**: Zellij pane
//!   lifecycle — `open_pane`, `run_in_pane`, `sync_file_to_pane`,
//!   `read_file_from_pane`, `snapshot_pane`, `split_pane_cow` (1-call CoW
//!   split into N sibling panes), `detach_pane_freeze` (`$0/hr`),
//!   `attach_pane_wake`, `close_pane`, `close_all_panes`.
//! - **[`PaneSpec`]**: pane descriptor (pane_id, tab_name, template, cwd, env,
//!   vcpus, mem_mib) with validation and shell-prelude composition.
//! - **[`PaneState`]**: `Active`, `Frozen`, `Closed` lifecycle state machine
//!   with explicit `transition_to` validation.
//! - **[`PaneHandle`]** / **[`PaneSplitPlan`]**: live pane bookkeeping and
//!   split fan-out plans.
//!
//! # Example
//!
//! ```rust,no_run
//! use zellij_chronovm_pane::{
//!     ChronoVmEngine, ChronoVmPaneProvider, ChronoVmZellijManager, PaneSpec,
//!     PaneSplitPlan,
//! };
//!
//! # async fn example() -> Result<(), zellij_chronovm_pane::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"zellij-agent","purpose":"panes"}'
//! let engine = ChronoVmEngine::from_api_key("cvm_trk_demo_key")?;
//! let manager = ChronoVmZellijManager::arc(engine);
//!
//! // Open an isolated microVM pane in a Zellij tab.
//! let spec = PaneSpec::new("build-pane")
//!     .with_tab_name("build")
//!     .with_cwd("/workspace")
//!     .with_env("CI", "1");
//! let handle = manager.open_pane(&spec).await?;
//! assert!(handle.is_runnable());
//!
//! // Sync a file into the pane and run a command.
//! manager
//!     .sync_file_to_pane("build-pane", "/workspace/input.txt", b"hello")
//!     .await?;
//! let receipt = manager
//!     .run_in_pane("build-pane", "cat input.txt", Some(30))
//!     .await?;
//! assert!(receipt.is_success());
//!
//! // 1-call Merkle CoW split into parallel sibling panes.
//! let plan = PaneSplitPlan::new(
//!     "build-pane",
//!     vec!["test-a".to_string(), "test-b".to_string()],
//!     2,
//!     2048,
//! )?;
//! let siblings = manager.split_pane_cow(&plan).await?;
//! assert_eq!(siblings.len(), 2);
//!
//! // Auto-sleep at $0/hr when detached; wake on attach.
//! manager.detach_pane_freeze("build-pane").await?;
//! manager.attach_pane_wake("build-pane").await?;
//!
//! // Tear everything down idempotently.
//! manager.close_pane("build-pane").await?;
//! for sibling in siblings {
//!     manager.close_pane(&sibling.pane_id).await?;
//! }
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod pane;

pub use client::{
    build_command_with_timeout, build_env_prefix, build_mkdir_script, build_read_file_script,
    build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error, map_transport_error,
    shell_quote, ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DaemonCreate,
    DaemonExec, ExecOutcome, ExecRequestPayload, ExecResponse, API_KEY_ENV, BASE_URL_ENV,
    CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
    DEFAULT_WORKSPACE_DIR, EXIT_SENTINEL_PREFIX, UNKNOWN_EXIT_CODE,
};

pub use engine::ChronoVmEngine;

pub use error::{Error, ErrorKind};

pub use pane::{
    ChronoVmPaneProvider, ChronoVmZellijManager, PaneHandle, PaneRunReceipt, PaneSpec,
    PaneSplitPlan, PaneState,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> PaneState = || PaneState::Active;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_manager_compose_command_includes_prelude() {
        let spec = PaneSpec::new("p")
            .with_cwd("/work")
            .with_env("K", "v");
        let cmd = ChronoVmZellijManager::compose_command(&spec, "ls");
        assert!(cmd.contains("cd '/work'"));
        assert!(cmd.contains("export 'K'='v'"));
        assert!(cmd.ends_with("ls"));
    }
}