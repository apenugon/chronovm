//! Pure-Rust ChronoVM remote runner for
//! [`warpdotdev/warp`](https://github.com/warpdotdev/warp)
//! (`★20k+`), implementing the `OrchestrationConfig` / `OrchestrationExecutionMode`
//! remote agent runner contract on top of **ChronoVM** bare-metal AMD Zen 5 /
//! Linux 6.12 KVM microVMs.
//!
//! This crate re-declares a minimal, self-contained mirror of Warp's core
//! orchestration types — so downstream code can depend on this single crate
//! without pulling in the whole Warp workspace — while implementing the
//! full ChronoVM Edge lifecycle: provision, run, file I/O, checkpoint, fork,
//! sleep, wake, destroy.
//!
//! # Hosted service notice
//!
//! This runner talks to the hosted ChronoVM Edge REST service at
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
//! # Remote runner
//!
//! [`ChronoVmWarpRunner`] provisions a ChronoVM microVM from an
//! [`OrchestrationConfig`], runs agent tasks (commands, prompts) with optional
//! cwd/env/timeout, and manages the full file I/O + lifecycle surface.
//!
//! # Exec framing
//!
//! [`ChronoVmWarpRunner::run_task`] wraps the rendered command with the
//! `__WARP_CVM_EXIT__:<code>` sentinel footer. Both the adapter sentinel and
//! ChronoVM's guest daemon `__CMD_DONE__:<code>` marker are stripped from the
//! clean stdout. Precedence: `__WARP_CVM_EXIT__` wins over `__CMD_DONE__` and
//! over the daemon's `exit_code` JSON field.
//!
//! # File transfer
//!
//! [`ChronoVmWarpRunner::write_file`] / [`ChronoVmWarpRunner::read_file`]
//! always base64 round-trip payloads on the wire because guest stdout strips
//! raw `\t` and non-ASCII bytes, while the public APIs stay plain bytes.
//! Writes create the parent directory with `mkdir -p "$(dirname ...)"`.
//!
//! # Purity
//!
//! - **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only.
//! - **Zero `unsafe`** (not even in tests): `#![forbid(unsafe_code)]`.
//! - **Zero warnings** under `cargo clippy --all-targets -- -D warnings`.

#![forbid(unsafe_code)]

pub mod client;
pub mod config;
pub mod error;
pub mod runner;

pub use client::{
    ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DEFAULT_BASE_URL,
    DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
};
pub use config::{
    OrchestrationConfig, OrchestrationConfigStatus, OrchestrationExecutionMode, RunAgentTask,
};
pub use error::ChronoVmError;
pub use runner::{ChronoVmWarpRunner, TaskOutput};