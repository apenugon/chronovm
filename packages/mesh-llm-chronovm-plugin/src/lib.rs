#![forbid(unsafe_code)]

//! Pure-Rust Mesh-LLM plugin adapter (Crate #20) modeled directly on
//! [Mesh-LLM/mesh-llm](https://github.com/Mesh-LLM/mesh-llm)'s
//! `mesh-llm-plugin` architecture — [`PluginMetadata`], declarative
//! [`OperationSpec`] / tool-router surface, and structured
//! [`ToolCallRequest`] / [`ToolCallResult`] types for MCP & HTTP host-side
//! projections — backed by **ChronoVM** bare-metal AMD Zen 5 / Linux 6.12
//! KVM microVMs.
//!
//! # The 9 typed operations
//!
//! | Operation | Wire call |
//! |---|---|
//! | `chronovm_create_sandbox` | `POST /edge/v1/sandboxes` (`template`, `vcpus`, `mem_mib`) |
//! | `chronovm_exec` | `POST /edge/v1/sandboxes/{id}/exec` (`command`, wrapped in the `__MESH_CVM_EXIT__:$__rc` sentinel) |
//! | `chronovm_write_file` | exec `printf … base64 -d > path` (base64 on the wire, plain UTF-8 to the user) |
//! | `chronovm_read_file` | exec `base64 path` then decode |
//! | `chronovm_checkpoint` | `POST /edge/v1/sandboxes/{id}/checkpoint` (SINGULAR, body `{}`) → `daemon.ckpt_id` |
//! | `chronovm_fork` | `POST /edge/v1/sandboxes` with `template = checkpoint_id` |
//! | `chronovm_sleep` | `POST /edge/v1/sandboxes/{id}/sleep` |
//! | `chronovm_wake` | `POST /edge/v1/sandboxes/{id}/wake` |
//! | `chronovm_destroy` | `DELETE /edge/v1/sandboxes/{id}` (404 = idempotent OK) |
//!
//! # Wire quirks handled
//!
//! - Live Edge nests exec results in `"daemon": { stdout, clean_stdout,
//!   stderr, exit_code, ckpt_id }`; mocks/older builds use top-level fields —
//!   both are supported (`clean_stdout` preferred over `stdout`).
//! - Guest stdout strips raw `\t` and non-ASCII UTF-8, so file I/O always
//!   round-trips **base64** on the wire while staying plain UTF-8 for the
//!   caller.
//! - `__MESH_CVM_EXIT__:<rc>` sentinel takes precedence over ChronoVM's
//!   `__CMD_DONE__:<rc>` marker; both are stripped from clean stdout.
//!
//! # Purity
//!
//! - **Zero OpenSSL**: `reqwest` uses `rustls-tls` only.
//! - **Zero `unsafe`** (`#![forbid(unsafe_code)]`, even in tests).
//! - **Zero warnings** under `cargo clippy --all-targets -- -D warnings`.

pub mod client;
pub mod error;
pub mod plugin;
pub mod types;

pub use client::{
    ChronoVmClient, ChronoVmClientConfig, ExecOutput, BASE_URL_ENV, DEFAULT_BASE_URL,
};
pub use error::ChronoVmError;
pub use plugin::{
    MeshLlmChronoVmPlugin, OperationSpec, PluginMetadata, ToolCallRequest, ToolCallResult,
    ToolContent,
};