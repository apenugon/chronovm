//! Pure-Rust ChronoVM sandbox seam for
//! [exoharness/exo](https://github.com/exoharness/exo), implementing the exact
//! `AgentBackend` managed-agent contract declared in
//! `crates/managed-agents/src/lib.rs` on top of **ChronoVM** bare-metal AMD
//! Zen 5 / Linux 6.12 KVM microVMs.
//!
//! This is Pure-Rust crate #33 in the ChronoVM adapter family. It
//! re-declares a minimal, self-contained mirror of the upstream contract —
//! [`AgentBackend`], [`AgentDefinition`], [`AgentHandle`], [`ThreadOptions`],
//! [`ThreadInfo`], [`ThreadStatus`], [`SessionId`], [`ExecOutcome`],
//! [`SessionEnd`] and [`BackendError`] — so downstream code can depend on this
//! single crate without pulling in the whole `exo` workspace.
//!
//! ```ignore
//! #[async_trait]
//! pub trait AgentBackend: Send + Sync {
//!     fn backend_name(&self) -> &'static str;
//!     async fn create_managed_agent(&self, definition: &AgentDefinition, name: &str, slug: &str) -> Result<AgentHandle, BackendError>;
//!     async fn configure_agent(&self, agent: &AgentHandle, definition: &AgentDefinition) -> Result<(), BackendError>;
//!     async fn configure_thread(&self, agent: &AgentHandle, thread_id: &str, created: bool, options: &ThreadOptions) -> Result<ThreadInfo, BackendError>;
//!     async fn end_session(&self, agent: &AgentHandle, session_id: &SessionId, end: SessionEnd) -> Result<(), BackendError>;
//!     async fn exec_in_agent(&self, agent: &AgentHandle, command: &str, options: &ThreadOptions) -> Result<ExecOutcome, BackendError>;
//!     async fn write_artifact(&self, agent: &AgentHandle, path: &str, content: &[u8]) -> Result<(), BackendError>;
//!     async fn read_artifact(&self, agent: &AgentHandle, path: &str) -> Result<Vec<u8>, BackendError>;
//! }
//! ```
//!
//! [`ChronoVmAgentBackend`] implements this trait and additionally exposes
//! the ChronoVM superpowers [`ChronoVmAgentBackend::checkpoint_agent`],
//! [`ChronoVmAgentBackend::fork_agent`], [`ChronoVmAgentBackend::sleep_agent`],
//! [`ChronoVmAgentBackend::wake_agent`] and
//! [`ChronoVmAgentBackend::delete_agent`].
//!
//! # Hosted service notice
//!
//! This backend talks to the hosted ChronoVM Edge REST service at
//! <https://chronovm.com>. A free Starter tier (no credit card) is available
//! at <https://chronovm.com/studio?tab=billing>. Self-hosted Edge is also
//! supported via [`ChronoVmConfig::from_env`] (reading `CHRONOVM_BASE_URL`).
//!
//! # ChronoVM Edge REST
//!
//! Every sandbox lifecycle call goes through the ChronoVM Edge REST API
//! (default base URL `https://chronovm.com`, overridable via
//! [`ChronoVmConfig::base_url`]):
//!
//! - `POST   /edge/v1/sandboxes`                  — create (`{"template","vcpus","mem_mib"}`;
//!   forking passes the checkpoint id as `template`)
//! - `POST   /edge/v1/sandboxes/{id}/exec`        — run a shell command (field `command`)
//! - `POST   /edge/v1/sandboxes/{id}/checkpoint`  — Merkle CoW checkpoint (SINGULAR path, body `{}`)
//! - `POST   /edge/v1/sandboxes/{id}/sleep`       — hibernate, `$0/hr` (body `{}`)
//! - `POST   /edge/v1/sandboxes/{id}/wake`        — resume (body `{}`)
//! - `DELETE /edge/v1/sandboxes/{id}`             — destroy (404 is idempotent OK)
//!
//! # Wire conventions
//!
//! - **Sandbox ID resolution**: top-level `vm_id` → `sandbox_id` → `id` FIRST;
//!   `daemon.*` fields are only a last-resort fallback (they are internally
//!   tenant-prefixed).
//! - **Exec framing**: commands are wrapped with the
//!   `__EXO_CVM_EXIT__:<code>` sentinel footer. The `printf` format uses `%s`
//!   with `"$__rc"` as a separate argv — never `$__rc` inside single quotes.
//! - **Timeout ordering**: whenever `timeout_secs` is set, the whole
//!   `cd <cwd> && <cmd>` pipeline is wrapped as
//!   `timeout <secs> sh -c '<inner>'`, so POSIX `timeout` never tries to exec
//!   the shell builtin `cd` directly.
//! - **File transfer**: `write_artifact` / `read_artifact` /
//!   [`AgentBackend::configure_agent`] base64 round-trip their payloads.
//!   Writes create the parent directory with `mkdir -p "$(dirname ...)"`. All
//!   base64 payloads are decoded leniently (Linux `base64` wraps at 76
//!   columns, so every ASCII whitespace byte is stripped before decoding).
//! - **Provisioning atomicity**: [`AgentBackend::create_managed_agent`]
//!   destroys the microVM automatically if any post-create setup step fails,
//!   so a failed provisioning never leaks a VM.
//! - **No lock across `.await`**: agent and thread state is snapshotted and
//!   the guard dropped before every remote call.
//!
//! # Purity
//!
//! - **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only.
//! - **Zero `unsafe`** (not even in tests): `#![forbid(unsafe_code)]`.
//! - **Zero warnings** under `cargo clippy --all-targets -- -D warnings`.

#![forbid(unsafe_code)]

pub mod backend;
pub mod client;
pub mod contract;
pub mod error;

pub use backend::{
    is_timeout_exit, map_status_error, map_transport_error, ChronoVmAgentBackend,
};
pub use client::{
    build_command_with_timeout, build_mkdir_script, build_read_file_script,
    build_wrapped_command, build_write_file_script, ChronoVmConfig, CreateSandboxRequest,
    CreateSandboxResponse, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
    DEFAULT_WORKSPACE_DIR, EXIT_SENTINEL_PREFIX,
};
pub use contract::{
    agent_backend_name, AgentBackend, AgentDefinition, AgentHandle, BackendErrorKind, ExecOutcome,
    SessionEnd, SessionId, ThreadInfo, ThreadOptions, ThreadStatus, CHRONOVM_BACKEND_NAME,
};
pub use error::BackendError;