//! Pure-Rust `SandboxBackend` adapter (Adapter #68, 19th pure-Rust crate!)
//! for [agent-of-empires](https://github.com/search?q=agent-of-empires)
//! (`src/plugin/sandbox.rs` & `src/plugin/launch.rs`), backed by
//! **ChronoVM** bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs.
//!
//! This crate re-declares a minimal, self-contained mirror of AoE's core
//! [`SandboxBackend`] / [`ResolvedLaunch`] / [`PreparedLaunch`] types — so
//! downstream code can depend on this single crate without pulling in the
//! whole AoE workspace — while implementing the full ChronoVM Edge lifecycle:
//! create, exec, checkpoint, fork, sleep, wake and destroy.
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
//! # Exec framing
//!
//! `exec` renders the caller's `env` map into a deterministic, injection-safe
//! prefix of sorted POSIX `export KEY='escaped_val';` statements (env key
//! names validated against `[A-Za-z_][A-Za-z0-9_]*`), then wraps the command:
//!
//! ```text
//! (export K='v'; cmd)
//! __rc=$?; printf '\n__AOE_CVM_EXIT__:%s\n' "$__rc"
//! ```
//!
//! Both the adapter's `__AOE_CVM_EXIT__:<code>` sentinel AND ChronoVM's guest
//! daemon `__CMD_DONE__:<code>` marker are stripped from the clean stdout.
//! Precedence: `__AOE_CVM_EXIT__` wins over `__CMD_DONE__` and over the
//! daemon's `exit_code` JSON field.
//!
//! # File transfer
//!
//! [`ChronoVmSandboxBackend::write_file`] / [`ChronoVmSandboxBackend::read_file`]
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
pub mod error;
pub mod types;

pub use backend::ChronoVmSandboxBackend;
pub use client::{
    ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DEFAULT_BASE_URL,
    DEFAULT_MEM_MIB, DEFAULT_SANDBOX_PREFIX, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
    EXIT_SENTINEL_PREFIX,
};
pub use error::ChronoVmError;
pub use types::{ExecOutput, PreparedLaunch, ResolvedLaunch, SandboxBackend};