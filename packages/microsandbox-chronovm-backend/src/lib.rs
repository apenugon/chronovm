//! Pure-Rust ChronoVM backend for
//! [`superradcompany/microsandbox`](https://github.com/superradcompany/microsandbox),
//! implementing the `SandboxOps` trait on top of **ChronoVM** bare-metal AMD
//! Zen 5 / Linux 6.12 KVM microVMs with full checkpoint/fork/sleep/wake
//! lifecycle support.
//!
//! This is Pure-Rust crate #28 in the ChronoVM adapter family. It re-declares
//! a minimal, self-contained mirror of microsandbox's core sandbox types and
//! the `SandboxOps` trait contract — so downstream code can depend on this
//! single crate without pulling in the whole microsandbox workspace.
//!
//! # Hosted service notice
//!
//! This backend talks to the hosted ChronoVM Edge REST service at
//! <https://chronovm.com>. A free Starter tier (no credit card) is available
//! at <https://chronovm.com/studio?tab=billing>. Self-hosted Edge is also
//! supported via [`BASE_URL_ENV`].
//!
//! # ChronoVM Edge REST
//!
//! Every sandbox lifecycle call goes through the ChronoVM Edge REST API
//! (default base URL `https://chronovm.com`, overridable via
//! [`BASE_URL_ENV`] or [`ChronoVmConfig::base_url`]):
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
//! - **Exec framing**: commands are wrapped with the `__MSB_CVM_EXIT__:<code>`
//!   sentinel footer. `timeout <secs>` is applied BEFORE `cd <workdir> && ...`.
//! - **File transfer**: `write_file` / `read_file` base64 round-trip payloads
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

pub mod backend;
pub mod client;
pub mod error;
pub mod types;

pub use backend::{BoxFuture, ChronoVmSandboxOps, SandboxHandle, SandboxOps, DEFAULT_STOP_TIMEOUT};
pub use client::{
    ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DEFAULT_BASE_URL,
    DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
};
pub use error::Error;
pub use types::{
    ExecOutput, SandboxConfig, SandboxIdentity, SandboxRecord, SandboxStatus,
};