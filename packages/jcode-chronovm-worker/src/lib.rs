//! Pure-Rust ChronoVM worker for [`1jehuang/jcode`]'s `JCODE_EXEC_WORKER`
//! remote execution seam, implementing the NDJSON worker protocol declared in
//! jcode's `crates/jcode-app-core/src/tool/remote_exec.rs` on top of
//! **ChronoVM** bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs.
//!
//! This is Pure-Rust crate #30 in the ChronoVM adapter family. It ships BOTH
//! a clean library API ([`ChronoVmJcodeWorker`],
//! [`ChronoVmJcodeWorker::handle_ndjson_line`]) AND a real
//! [`chronovm-jcode-worker`](crate) binary that speaks NDJSON on
//! stdin/stdout, so users can point jcode at it with:
//!
//! ```bash
//! export JCODE_EXEC_WORKER=chronovm-jcode-worker
//! ```
//!
//! # The jcode contract
//!
//! jcode selects a remote execution worker via the [`WORKER_ENV`]
//! (`JCODE_EXEC_WORKER`) environment variable. When set, jcode spawns that
//! executable and speaks newline-delimited JSON over its stdin/stdout,
//! routing the [`ROUTED_TOOLS`] (`bash`, `read`, `write`, `edit`,
//! `apply_patch`, `agentgrep`) through the worker instead of executing them
//! locally. The working directory is handed over via [`WORKDIR_ENV`]
//! (`JCODE_EXEC_WORKDIR`) and the environment name via [`ENV_NAME_ENV`]
//! (`JCODE_EXEC_ENV_NAME`).
//!
//! The wire types mirror jcode's contract exactly:
//!
//! - [`SessionWorkerConfig`] — `{ command, working_dir }`
//! - [`WorkerEnvInfo`] — `{ os, arch, hostname, working_dir, git_branch }`
//! - [`RemoteHookOutcome`] — `{ exit_code, stdout, stderr, timed_out }`
//! - [`WorkerRequest`] / [`WorkerResponse`] — the NDJSON protocol supporting
//!   `ProbeEnv`, `RunHook`, `CallTool { tool, input }`, `Checkpoint`, `Fork`,
//!   `Sleep`, `Wake`, `Shutdown`.
//!
//! # Hosted service notice
//!
//! This worker talks to the hosted ChronoVM Edge REST service at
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
//! - **Sandbox ID resolution**: top-level `vm_id` → `sandbox_id` → `id` →
//!   `daemon.vm_id` → `daemon.sandbox_id`. The live Edge puts the public id at
//!   top-level `vm_id`; `daemon.vm_id` is internally tenant-prefixed.
//! - **Exec framing**: commands are wrapped with the `__JCODE_CVM_EXIT__:<code>`
//!   sentinel footer. `timeout <secs>` is applied BEFORE `cd <workdir> && ...`.
//! - **File transfer**: `write` / `read` / `edit` base64 round-trip payloads
//!   on the wire. Writes create the parent directory with
//!   `mkdir -p "$(dirname ...)"`. All base64 payloads are decoded leniently
//!   (Linux `base64` wraps at 76 columns, so ALL ASCII whitespace is stripped
//!   before decoding).
//!
//! # Purity
//!
//! - **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only.
//! - **Zero `unsafe`** (not even in tests): `#![forbid(unsafe_code)]`.
//! - **Zero warnings** under `cargo clippy --all-targets -- -D warnings`.

#![forbid(unsafe_code)]

pub mod client;
pub mod error;
pub mod protocol;
pub mod worker;

pub use client::{
    ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DEFAULT_BASE_URL,
    DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, DEFAULT_WORKDIR, EXIT_SENTINEL_PREFIX,
};
pub use error::Error;
pub use protocol::{
    is_routed_tool, RemoteHookOutcome, SessionWorkerConfig, WorkerAction, WorkerEnvInfo,
    WorkerRequest, WorkerResponse, ENV_NAME_ENV, ROUTED_TOOLS, WORKDIR_ENV, WORKER_ENV,
};
pub use worker::{ChronoVmJcodeWorker, DEFAULT_TIMEOUT_SECS};