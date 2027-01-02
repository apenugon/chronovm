//! Pure-Rust ChronoVM sandbox backend for
//! [`openinterpreter/openinterpreter`](https://github.com/openinterpreter/openinterpreter)
//! (`★69,184`), implementing the `SandboxManager` / `SandboxSelection` /
//! `SandboxPolicy` remote sandboxing contract on top of
//! **ChronoVM** bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs.
//!
//! This crate re-declares a minimal, self-contained mirror of OpenInterpreter's
//! core sandbox types — so downstream code can depend on this single crate
//! without pulling in the whole OpenInterpreter workspace — while implementing
//! the full ChronoVM Edge lifecycle: lazy-provision + reuse, exec, file I/O,
//! checkpoint, fork, sleep, wake, destroy.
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
//! # Sandbox selection
//!
//! OpenInterpreter's policy contract offers four backends. ChronoVM implements
//! the KVM-backed variant, and maps the other selections onto KVM microVMs with
//! varying degrees of restriction:
//!
//! - [`SandboxSelection::ChronoVmKvm`]: default full-access KVM microVM.
//! - [`SandboxSelection::ReadOnly`]: no `writable_roots`, no network.
//! - [`SandboxSelection::WorkspaceWrite`]: writable roots only, no network.
//! - [`SandboxSelection::DangerFullAccess`]: writable roots + network.
//!
//! [`ChronoVmSandboxManager::select_backend`] maps each selection to the
//! ChronoVM Edge sandbox template that enforces it.
//!
//! # Exec framing
//!
//! [`ChronoVmSandboxManager::execute`] wraps the rendered command with the
//! `__OI_CVM_EXIT__:<code>` sentinel footer. Both the adapter sentinel and
//! ChronoVM's guest daemon `__CMD_DONE__:<code>` marker are stripped from the
//! clean stdout. Precedence: `__OI_CVM_EXIT__` wins over `__CMD_DONE__` and
//! over the daemon's `exit_code` JSON field.
//!
//! # File transfer
//!
//! [`ChronoVmSandboxManager::write_file`] / [`ChronoVmSandboxManager::read_file`]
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
pub mod error;
pub mod manager;
pub mod policy;

pub use client::{
    ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DEFAULT_BASE_URL,
    DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
};
pub use error::ChronoVmError;
pub use manager::ChronoVmSandboxManager;
pub use policy::{CommandSpec, SandboxExecResult, SandboxPolicy, SandboxSelection};