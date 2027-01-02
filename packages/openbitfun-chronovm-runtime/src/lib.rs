//! Pure-Rust ChronoVM remote microVM execution seam for
//! [openBitFun/OpenBitFun](https://github.com/openBitFun/OpenBitFun), implementing the
//! exact `PtcRuntime` + `SessionExecutionTarget` contract declared in
//! `crates/contracts/runtime-ports/src/lib.rs` on top of **ChronoVM** bare-metal AMD
//! Zen 5 / Linux 6.12 KVM microVMs.
//!
//! This is Pure-Rust crate #35 in the ChronoVM adapter family. It
//! re-declares a minimal, self-contained mirror of the upstream contract —
//! [`PtcRuntime`], [`PtcExecutionRequest`], [`PtcExecutionResponse`],
//! [`WorkspaceSnapshotRef`], [`SessionExecutionTarget`],
//! [`SessionExecutionTargetKind`], [`PtcRuntimeAvailability`], and [`Error`] — so
//! downstream code can depend on this single crate without pulling in the whole
//! OpenBitFun workspace.
//!
//! ```ignore
//! #[async_trait]
//! pub trait PtcRuntime: Send + Sync {
//!     async fn availability(&self) -> PtcRuntimeAvailability;
//!     async fn execute(&self, req: PtcExecutionRequest) -> Result<PtcExecutionResponse, Error>;
//!     async fn snapshot_session(&self, session_id: &str) -> Result<WorkspaceSnapshotRef, Error>;
//!     async fn fork_session(&self, snapshot: &WorkspaceSnapshotRef, new_session_id: &str) -> Result<String, Error>;
//!     async fn sleep_session(&self, session_id: &str) -> Result<(), Error>;
//!     async fn wake_session(&self, session_id: &str) -> Result<(), Error>;
//!     async fn destroy_session(&self, session_id: &str) -> Result<(), Error>;
//! }
//! ```
//!
//! [`ChronoVmPtcRuntime`] implements this trait with per-session VM reuse, lossless
//! base64 file upload/download, and full lifecycle controls.
//!
//! # Hosted service notice
//!
//! This runtime talks to the hosted ChronoVM Edge REST service at
//! <https://chronovm.com>. A free Starter tier (no credit card) is available at
//! <https://chronovm.com/studio?tab=billing>. Self-hosted Edge is also supported via
//! [`ChronoVmConfig::from_env`] (reading `CHRONOVM_BASE_URL`).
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
//!   `__OBF_CVM_EXIT__:<code>` sentinel footer. The `printf` format uses `%s`
//!   with `"$__rc"` as a separate argv — never `$__rc` inside single quotes.
//! - **Timeout ordering**: whenever `timeout_secs` is set, the whole
//!   `cd <cwd> && <cmd>` pipeline is wrapped as
//!   `timeout <secs> sh -c '<inner>'`, so POSIX `timeout` never tries to exec
//!   the shell builtin `cd` directly.
//! - **File transfer**: [`PtcExecutionRequest`] `files` field and
//!   [`PtcRuntime::snapshot_session`] / [`PtcRuntime::fork_session`] base64
//!   round-trip their payloads. Writes create the parent directory with
//!   `mkdir -p "$(dirname ...)"`. All base64 payloads are decoded leniently
//!   (Linux `base64` wraps at 76 columns, so every ASCII whitespace byte is
//!   stripped before decoding).
//! - **Session reuse**: the runtime tracks sessions keyed by `session_id`. The
//!   first `execute` for a session provisions a VM; subsequent calls reuse it.
//!   `destroy_session` tears it down (idempotent: 404 is OK).
//! - **No lock across `.await`**: session state is snapshotted and the guard
//!   dropped before every remote call.
//!
//! # Purity
//!
//! - **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only.
//! - **Zero `unsafe`** (not even in tests): `#![forbid(unsafe_code)]`.
//! - **Zero warnings** under `cargo clippy --all-targets -- -D warnings`.

#![forbid(unsafe_code)]

pub mod client;
pub mod contract;
pub mod runtime;

pub use client::{
    build_command_with_timeout, build_mkdir_script, build_read_file_script,
    build_wrapped_command, build_write_file_script, ChronoVmConfig, CreateSandboxRequest,
    CreateSandboxResponse, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
    DEFAULT_WORKSPACE_DIR, EXIT_SENTINEL_PREFIX,
};
pub use contract::{
    Error, ErrorKind, PtcExecutionRequest, PtcExecutionResponse, PtcRuntime,
    PtcRuntimeAvailability, SessionExecutionTarget, SessionExecutionTargetKind,
    WorkspaceSnapshotRef,
};
pub use runtime::ChronoVmPtcRuntime;