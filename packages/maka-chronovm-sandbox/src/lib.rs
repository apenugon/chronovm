//! Pure-Rust community adapter crate for Apache Maka's `Sandbox::External`
//! hardware-isolation contract on ChronoVM Linux 6.12 KVM microVMs.
//!
//! # Overview
//!
//! This crate fulfills the `Sandbox::External` isolation contract by providing
//! a full-featured executor backed by ChronoVM bare-metal AMD Zen 5 KVM microVMs.
//! It supports:
//!
//! - **Create**: Provision new sandboxes from templates or checkpoints
//! - **Exec**: Run shell commands with mode-aware policies (read-only, workspace-write, full-access)
//! - **File I/O**: Write and read files via base64 round-trips
//! - **Checkpoint**: Take Merkle CoW snapshots
//! - **Fork**: Spawn new sandboxes from checkpoints
//! - **Sleep/Wake**: Hibernate and resume sandboxes at $0/hr idle billing
//! - **Destroy**: Clean up sandboxes (idempotent, treating 404 as success)
//!
//! # Example
//!
//! ```rust,no_run
//! use maka_chronovm_sandbox::{
//!     MakaChronoVmExecutor,
//!     PrepareSessionRequest,
//!     Permissions,
//!     Sandbox,
//!     Approval,
//!     Mode,
//!     Network,
//! };
//!
//! # async fn example() -> Result<(), maka_chronovm_sandbox::Error> {
//! let executor = MakaChronoVmExecutor::from_env()?;
//!
//! let perms = Permissions {
//!     sandbox: Sandbox::External { network: Network::Enabled },
//!     approval: Approval::Never,
//! };
//!
//! let prepare_req = PrepareSessionRequest {
//!     name: "my-session".to_string(),
//!     permissions: perms.clone(),
//!     mode: Mode::WorkspaceWrite,
//!     template: None,
//!     vcpus: None,
//!     mem_mib: None,
//! };
//!
//! let result = executor.prepare_session(Mode::WorkspaceWrite, &perms, &prepare_req).await?;
//! // ... use result.sandbox_id, result.name, etc.
//!
//! executor.cleanup("my-session").await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod executor;
pub mod policy;

pub use client::{
    ChronoVmConfig, DEFAULT_BASE_URL, API_KEY_ENV, BASE_URL_ENV, DEFAULT_TEMPLATE,
    DEFAULT_VCPUS, DEFAULT_MEM_MIB, DEFAULT_WORKSPACE_DIR, EXIT_SENTINEL_PREFIX,
    CMD_DONE_PREFIX,
};

pub use engine::ChronoVmEngine;

pub use error::{Error, ErrorKind};

pub use executor::{
    MakaChronoVmExecutor, PrepareSessionRequest, PrepareSessionResult, ExecRequest,
    ExecResult, WriteFileRequest, ReadFileRequest, ReadFileResult, CheckpointRequest,
    CheckpointResult, ForkSessionRequest, ForkSessionResult, CleanupReceipt,
};

pub use policy::{
    Mode, Approval, Network, Sandbox, Permissions, IsolationContract, ChronoVmKvmContract,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        // Verify all public types are accessible
        let _: fn() -> Mode = || Mode::ReadOnly;
        let _: fn() -> Approval = || Approval::Never;
        let _: fn() -> Network = || Network::Disabled;
        let _: fn() -> Sandbox = || Sandbox::Managed;
        let _: fn() -> Permissions = || Permissions::full_access();
        let _: fn() -> ChronoVmKvmContract = || ChronoVmKvmContract::new();
    }
}