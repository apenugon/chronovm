//! Pure-Rust `StandardCodingAgentExecutor` adapter (Adapter #71) for
//! [BloopAI/vibe-kanban](https://github.com/search?q=BloopAI%2Fvibe-kanban)
//! (`crates/executors/src/executors/mod.rs`), backed by **ChronoVM**
//! bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs.
//!
//! This crate re-declares a minimal, self-contained mirror of Vibe Kanban's
//! core executor contract — so downstream code can depend on this single crate
//! without pulling in the whole Vibe Kanban workspace — while implementing
//! the full ChronoVM Edge lifecycle: spawn, follow-up, checkpoint, fork,
//! sleep, wake and destroy.
//!
//! # ChronoVM Edge REST
//!
//! Every sandbox lifecycle call goes through the ChronoVM Edge REST API
//! (default base URL `https://chronovm.com`, overridable via
//! [`CHRONOVM_BASE_URL`]):
//!
//! - `POST   /edge/v1/sandboxes`                 — create/fork (`{"template","vcpus","mem_mib"}`)
//! - `POST   /edge/v1/sandboxes/{id}/exec`       — run shell command (field `command`)
//! - `POST   /edge/v1/sandboxes/{id}/checkpoint` — Merkle CoW checkpoint (body `{}`)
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
//! __rc=$?; printf '\n__VK_CVM_EXIT__:%s\n' "$__rc"
//! ```
//!
//! Both the adapter's `__VK_CVM_EXIT__:<code>` sentinel AND ChronoVM's guest
//! daemon `__CMD_DONE__:<code>` marker are stripped from the clean stdout.
//! Precedence: `__VK_CVM_EXIT__` wins over `__CMD_DONE__` and over the
//! daemon's `exit_code` JSON field.
//!
//! # File transfer
//!
//! [`ChronoVmCodingAgentExecutor::write_file`] / [`ChronoVmCodingAgentExecutor::read_file`]
//! always base64 round-trip payloads on the wire because guest stdout strips
//! raw `\t` and non-ASCII bytes, while the public APIs stay plain bytes / UTF-8.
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
pub mod executor;

pub use client::{
    ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DEFAULT_BASE_URL,
    DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
};
pub use contract::{
    BaseAgentCapability, ExecutorConfig, ExecutionEnv, SpawnedSession,
    StandardCodingAgentExecutor,
};
pub use error::ExecutorError;
pub use executor::ChronoVmCodingAgentExecutor;