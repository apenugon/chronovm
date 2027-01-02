//! Pure-Rust ChronoVM cluster worker backend for
//! [the-open-engine/zeroshot](https://github.com/the-open-engine/zeroshot),
//! implementing the exact `openengine.cluster/v6` remote hosted worker
//! execution & artifact transport seam
//! (`crates/openengine-cluster-protocol`) on top of **ChronoVM** bare-metal
//! AMD Zen 5 / Linux 6.12 KVM microVMs.
//!
//! This is Pure-Rust crate #36 in the ChronoVM adapter family. It
//! re-declares a minimal, self-contained mirror of the upstream contract —
//! [`WorkerSpec`], [`WorkerHandle`], [`RunRequest`], [`RunObservation`],
//! [`ArtifactEntry`], [`CheckpointHandle`], and the
//! [`ClusterWorkerBackend`] trait — so downstream code can depend on this
//! single crate without pulling in the whole `zeroshot` workspace.
//!
//! ```ignore
//! #[async_trait]
//! pub trait ClusterWorkerBackend: Send + Sync {
//!     async fn spawn_worker(&self, spec: &WorkerSpec) -> Result<WorkerHandle, Error>;
//!     async fn run_task(&self, req: &RunRequest) -> Result<RunObservation, Error>;
//!     async fn put_artifact(&self, worker_id: &str, path: &str, bytes: &[u8]) -> Result<(), Error>;
//!     async fn get_artifact(&self, worker_id: &str, path: &str) -> Result<Vec<u8>, Error>;
//!     async fn checkpoint_worker(&self, worker_id: &str) -> Result<CheckpointHandle, Error>;
//!     async fn fork_worker(&self, checkpoint: &CheckpointHandle, new_worker_id: &str) -> Result<WorkerHandle, Error>;
//!     async fn sleep_worker(&self, worker_id: &str) -> Result<(), Error>;
//!     async fn wake_worker(&self, worker_id: &str) -> Result<(), Error>;
//!     async fn terminate_worker(&self, worker_id: &str) -> Result<(), Error>;
//! }
//! ```
//!
//! [`ChronoVmWorkerBackend`] implements this trait with ChronoVM superpowers.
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
//!   `__ZS_CVM_EXIT__:<code>` sentinel footer (the `printf` format uses `%s`,
//!   never the raw variable inside single quotes).
//!   `timeout <secs> sh -c 'cd <cwd> && ...'` is applied so POSIX `timeout`
//!   never tries to exec the shell builtin `cd` directly.
//! - **File I/O**: base64 round-trip with `mkdir -p "$(dirname <quoted>)"`,
//!   and ALL ASCII whitespace is stripped before base64 decode.
//! - **No lock across `.await`**: worker state is snapshotted and the guard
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
pub mod error;
pub mod worker;

pub use client::{
    build_command_with_timeout, build_wrapped_command, build_write_file_script,
    build_read_file_script, extract_checkpoint_id, extract_exit_code, shell_quote,
    ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DEFAULT_BASE_URL,
    DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
};
pub use contract::{
    worker_backend_name, ArtifactEntry, CheckpointHandle, ClusterWorkerBackend, RunObservation,
    RunRequest, WorkerHandle, WorkerSpec, WorkerState, PROTOCOL_BASE_PROFILE, PROTOCOL_NAME,
    PROTOCOL_VERSION, ZEROSHOT_WORKER_BACKEND_NAME,
};
pub use error::Error;
pub use worker::{
    is_timeout_exit, map_status_error, map_transport_error, ChronoVmWorkerBackend,
};