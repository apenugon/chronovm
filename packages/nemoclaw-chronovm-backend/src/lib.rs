//! Pure-Rust `NemoClaw` Backend adapter (Adapter #70, 21st pure-Rust crate!)
//! for [NVIDIA/NemoClaw](https://github.com/NVIDIA/NemoClaw)
//! (`crates/nemoclaw-backend/src/contract.rs`), backed by
//! **ChronoVM** bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs.
//!
//! This crate re-declares a minimal, self-contained mirror of NemoClaw's
//! core [`Backend`] / [`Row`] / [`Mutation`] types — so downstream code can
//! depend on this single crate without pulling in the whole NemoClaw workspace —
//! while implementing the full ChronoVM Edge lifecycle: create, exec,
//! checkpoint, fork, sleep, wake and destroy.
//!
//! # ChronoVM Edge REST
//!
//! Every sandbox lifecycle call goes through the ChronoVM Edge REST API
//! (default base URL `https://chronovm.com`, overridable via
//! [`BASE_URL_ENV`] or [`ChronoVmConfig::base_url`]):
//!
//! - `POST   /edge/v1/sandboxes`                 — create (`{"template","vcpus","mem_mib"}`;
//!   forking passes the checkpoint id as `template`)
//! - `POST   /edge/v1/sandboxes/{id}/exec`       — run a shell command (field `command`)
//! - `POST   /edge/v1/sandboxes/{id}/checkpoint` — Merkle CoW checkpoint (SINGULAR path, body `{}`)
//! - `POST   /edge/v1/sandboxes/{id}/sleep`      — hibernate, `$0/hr` (body `{}`)
//! - `POST   /edge/v1/sandboxes/{id}/wake`       — resume (body `{}`)
//! - `DELETE /edge/v1/sandboxes/{id}`            — destroy (404 is idempotent OK)
//!
//! # Resource kinds
//!
//! This backend supports two NemoClaw resource kinds:
//!
//! - `"sandbox"`: KVM microVM with configurable `template`, `vcpus`, `mem_mib`,
//!   and optional `state` (`"running"` | `"sleeping"`).
//! - `"checkpoint"`: Merkle CoW checkpoint of a sandbox.
//!
//! # Exec framing
//!
//! `exec` wraps the command with the adapter's `__NEMO_CVM_EXIT__:<code>`
//! sentinel footer. Both the adapter sentinel AND ChronoVM's guest daemon
//! `__CMD_DONE__:<code>` marker are stripped from the clean stdout.
//! Precedence: `__NEMO_CVM_EXIT__` wins over `__CMD_DONE__` and over the
//! daemon's `exit_code` JSON field.
//!
//! # File transfer
//!
//! [`ChronoVmNemoClawBackend::write_file`] / [`ChronoVmNemoClawBackend::read_file`]
//! always base64 round-trip payloads on the wire because guest stdout strips
//! raw `\t` and non-ASCII bytes, while the public APIs stay plain
//! bytes / UTF-8.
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

pub use backend::{ChronoVmNemoClawBackend, ExecOutput};
pub use client::{
    ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DEFAULT_BASE_URL,
    DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
};
pub use contract::{Backend, Mutation, ObservationError, Row};
pub use error::ChronoVmError;