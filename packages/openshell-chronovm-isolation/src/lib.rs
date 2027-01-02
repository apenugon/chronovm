//! Pure-Rust ChronoVM isolation backend for
//! [NVIDIA OpenShell](https://github.com/ai-openshell/openshell), implementing
//! the exact `IsolationBackend` trait declared in
//! `crates/openshell-isolation-interface/src/contract.rs` on top of
//! **ChronoVM** bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs.
//!
//! This is Pure-Rust crate #31 in the ChronoVM adapter family. It
//! re-declares a minimal, self-contained mirror of the upstream contract —
//! `IsolationBackend`, `BackendError`/`BackendErrorKind`, `ResolveError`,
//! `BackendDescriptor`/`ChronoVmDescriptorPayload`,
//! `ResolvedWorkloadIdentity`, `ExecSpec` and `ExecOutcome` — so downstream
//! code can depend on this single crate without pulling in the whole
//! OpenShell workspace.
//!
//! ```ignore
//! #[async_trait]
//! pub trait IsolationBackend: Send + Sync {
//!     fn backend_name(&self) -> &'static str;
//!     async fn attach(&self, descriptor: &BackendDescriptor) -> Result<ResolvedWorkloadIdentity, BackendError>;
//!     async fn confirm_ready(&self, identity: &ResolvedWorkloadIdentity) -> Result<(), BackendError>;
//!     async fn exec(&self, identity: &ResolvedWorkloadIdentity, spec: &ExecSpec) -> Result<ExecOutcome, BackendError>;
//!     async fn write_file(&self, identity: &ResolvedWorkloadIdentity, path: &str, content: &str) -> Result<(), BackendError>;
//!     async fn read_file(&self, identity: &ResolvedWorkloadIdentity, path: &str) -> Result<String, BackendError>;
//!     async fn terminate(&self, identity: &ResolvedWorkloadIdentity) -> Result<(), BackendError>;
//! }
//! ```
//!
//! [`ChronoVmIsolationBackend`] implements this trait and additionally
//! exposes ChronoVM superpowers: [`ChronoVmIsolationBackend::checkpoint_boundary`],
//! [`ChronoVmIsolationBackend::fork_boundary`],
//! [`ChronoVmIsolationBackend::sleep_boundary`],
//! [`ChronoVmIsolationBackend::wake_boundary`].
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
//!   `__OPENSHELL_CVM_EXIT__:<code>` sentinel footer (the `printf` format
//!   uses `%s`, never the raw variable inside single quotes).
//!   `timeout <secs>` is applied BEFORE `cd <cwd> && ...`.
//! - **File transfer**: `write_file` / `read_file` base64 round-trip payloads
//!   on the wire. Writes create the parent directory with
//!   `mkdir -p "$(dirname ...)"`. All base64 payloads are decoded leniently
//!   (Linux `base64` wraps at 76 columns, so ALL ASCII whitespace is stripped
//!   before decoding).
//!
//! # Descriptor identity rules
//!
//! [`ResolvedWorkloadIdentity::new`] rejects `uid == 0`, `gid == 0`,
//! `supplementary_gids.contains(&0)`, and empty `source` /
//! `resource_digest`; it also deduplicates and sorts `supplementary_gids`.
//! Serde deserialization routes through `TryFrom`, so invalid zero-UID
//! descriptors NEVER bypass validation.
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
    map_status_error, map_transport_error, ChronoVmIsolationBackend,
};
pub use client::{
    ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DEFAULT_BASE_URL,
    DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
};
pub use contract::{
    BackendDescriptor, BackendErrorKind, ChronoVmDescriptorPayload, ExecOutcome, ExecSpec,
    IsolationBackend, ResolvedWorkloadIdentity,
};
pub use error::{BackendError, ResolveError};