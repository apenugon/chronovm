//! Pure-Rust ChronoVM backend for
//! [`smol-machines/smolvm`](https://github.com/smol-machines/smolvm),
//! implementing the `PodBackend` trait on top of **ChronoVM** bare-metal AMD
//! Zen 5 / Linux 6.12 KVM microVMs with full checkpoint/fork/sleep/wake
//! lifecycle support.
//!
//! This crate re-declares a minimal, self-contained mirror of smolvm's
//! core pod types — so downstream code can depend on this single crate
//! without pulling in the whole smolvm workspace — while implementing
//! the full ChronoVM Edge lifecycle: create, exec, checkpoint, fork, sleep,
//! wake, destroy.
//!
//! # Hosted service notice
//!
//! This backend talks to the hosted ChronoVM Edge REST service at
//! `https://chronovm.com`. A free Starter tier (no credit card) is available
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
//! # OCI process specs
//!
//! The [`ProcessSpec`] type mirrors smolvm's OCI process specification:
//! bundle, rootfs, stdio, and an optional `exec_spec` JSON payload. When
//! present, the JSON is parsed for `args`, `cwd`, and `env`; otherwise falls
//! back to a default command.
//!
//! # Exec framing
//!
//! [`ChronoVmPodBackend::exec_command`] wraps the rendered command with the
//! `__SMOLVM_CVM_EXIT__:<code>` sentinel footer. Both the adapter sentinel and
//! ChronoVM's guest daemon `__CMD_DONE__:<code>` marker are stripped from the
//! clean stdout. Precedence: `__SMOLVM_CVM_EXIT__` wins over `__CMD_DONE__` and
//! over the daemon's `exit_code` JSON field.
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
pub mod pod;

pub use backend::{ChronoVmPodBackend, ExitWatch, PodBackend};
pub use client::{
    ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DEFAULT_BASE_URL,
    DEFAULT_EXEC_TIMEOUT_SECS, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
    EXIT_SENTINEL_PREFIX,
};
pub use error::ChronoVmError;
pub use pod::{ExitInfo, ProcessSpec, Stdio};