//! Pure-Rust community provider crate for Herdr, backed by ChronoVM Linux 6.12
//! KVM microVMs.
//!
//! This crate implements persistent remote panes, sub-10 ms Merkle CoW pane
//! forking/handoff, `$0/hr` hibernation for blocked/idle panes, and isolated
//! process/workspace semantics on top of ChronoVM Edge REST.
//!
//! # Example
//!
//! ```rust,no_run
//! use herdr_chronovm_provider::{
//!     ChronoVmEngine, ChronoVmHerdrProvider, HerdrRemoteProvider,
//!     PaneStatus, RemoteMachineSpec,
//! };
//!
//! # async fn example() -> Result<(), herdr_chronovm_provider::Error> {
//! // Zero-signup trial:
//! // curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //   -H 'Content-Type: application/json' \
//! //   -d '{"agent_name":"herdr-agent","purpose":"runtime"}'
//! let provider = ChronoVmHerdrProvider::from_api_key("cvm_trk_demo_key")?;
//! let spec = RemoteMachineSpec::new("backend-agent");
//! let sandbox_id = provider.spawn_pane(&spec).await?;
//! provider.write_pane_file("backend-agent", "/workspace/README.md", b"hello herdr").await?;
//! let out = provider
//!     .run_in_pane("backend-agent", "cat README.md", Some("/workspace"), Some(30))
//!     .await?;
//! assert!(out.is_success());
//! let snap = provider.snapshot_pane("backend-agent").await?;
//! let handoff = provider
//!     .fork_pane(&snap.ckpt_id, "backend-agent-copy", spec.vcpus, spec.mem_mib)
//!     .await?;
//! assert_eq!(handoff.to_pane, "backend-agent-copy");
//! provider.hibernate_idle_pane("backend-agent").await?;
//! provider.resume_pane("backend-agent").await?;
//! provider.close_pane("backend-agent").await?;
//! provider.close_pane("backend-agent-copy").await?;
//! let _ = provider.engine().tracked_sandbox_count().await;
//! let _ = sandbox_id;
//! let _ = PaneStatus::Idle;
//! provider.engine().destroy_all_sandboxes().await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod provider;

pub use client::{
    build_command_with_timeout, build_mkdir_script, build_read_file_script,
    build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error,
    map_transport_error, shell_quote, ChronoVmConfig, CreateSandboxRequest,
    CreateSandboxResponse, DaemonCreate, DaemonExec, ExecOutcome, ExecRequestPayload,
    ExecResponse, API_KEY_ENV, BASE_URL_ENV, CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_MEM_MIB,
    DEFAULT_TEMPLATE, DEFAULT_VCPUS, DEFAULT_WORKSPACE_DIR, EXIT_SENTINEL_PREFIX,
    UNKNOWN_EXIT_CODE,
};
pub use engine::ChronoVmEngine;
pub use error::{Error, ErrorKind};
pub use provider::{
    ChronoVmHerdrProvider, HandoffBundle, HerdrRemoteProvider, PaneRecordForTest, PaneSnapshot,
    PaneStatus, RemoteMachineSpec,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reexports_compile() {
        let _: fn() -> PaneStatus = || PaneStatus::Working;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let _: fn() -> &'static str = || EXIT_SENTINEL_PREFIX;
        let spec = RemoteMachineSpec::new("demo");
        assert_eq!(spec.name, "demo");
    }
}