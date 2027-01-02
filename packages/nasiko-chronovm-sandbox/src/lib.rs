//! Pure-Rust ChronoVM sandbox backend for
//! [`Nasiko-Labs/nasiko`](https://github.com/Nasiko-Labs/nasiko),
//! implementing the exact `Sandbox` trait declared in
//! `agents/coding/src/sandbox/mod.rs` on top of **ChronoVM** bare-metal
//! AMD Zen 5 / Linux 6.12 KVM microVMs.
//!
//! The upstream `Sandbox` trait (in `Nasiko-Labs/nasiko`) is the remote-mode
//! contract for the `NASIKO_CODING` agent, gated by `SANDBOX_MODE=remote`
//! (reserved for Phase 2 remote microVM backends):
//!
//! ```ignore
//! pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
//!
//! pub struct ExecResult {
//!     pub stdout: String,
//!     pub stderr: String,
//!     pub exit_code: i32,
//! }
//!
//! pub trait Sandbox: Send + Sync {
//!     fn read_file<'a>(&'a self, path: &'a str, range: Option<(usize, usize)>) -> BoxFuture<'a, Result<String, String>>;
//!     fn read_file_raw<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<String, String>>;
//!     fn write_file<'a>(&'a self, path: &'a str, content: &'a str) -> BoxFuture<'a, Result<(), String>>;
//!     fn list_dir<'a>(&'a self, path: &'a str, depth: Option<usize>) -> BoxFuture<'a, Result<String, String>>;
//!     fn exec<'a>(&'a self, command: &'a str, timeout_s: Option<u64>) -> BoxFuture<'a, Result<ExecResult, String>>;
//! }
//! ```
//!
//! [`ChronoVmSandbox`] implements this trait and additionally exposes
//! ChronoVM superpowers: [`ChronoVmSandbox::checkpoint`],
//! [`ChronoVmSandbox::fork_from_checkpoint`], [`ChronoVmSandbox::sleep`],
//! [`ChronoVmSandbox::wake`], [`ChronoVmSandbox::destroy`].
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
//! - **Sandbox ID resolution**: top-level `vm_id` → `sandbox_id` → `id` →
//!   `daemon.vm_id` → `daemon.sandbox_id`. The live Edge puts the public id at
//!   top-level `vm_id`; `daemon.vm_id` is internally tenant-prefixed.
//! - **Exec framing**: commands are wrapped with the `__NASIKO_CVM_EXIT__:<code>`
//!   sentinel footer. Both the adapter sentinel and ChronoVM's guest daemon
//!   `__CMD_DONE__:<code>` marker are stripped from clean stdout.
//! - **File transfer**: `write_file` / `read_file_raw` base64 round-trip
//!   payloads on the wire (guest stdout strips raw `\t` and non-ASCII bytes).
//!   Writes create the parent directory with `mkdir -p "$(dirname ...)"`.
//!   All base64 payloads are decoded leniently (Linux `base64` wraps at 76
//!   columns, so ALL ASCII whitespace is stripped before decoding).
//!
//! # Workspace path traversal rejection
//!
//! All five trait methods accept relative paths which MUST stay inside the
//! configured workspace root (`CHRONOVM_WORKSPACE_DIR`, default `/work`).
//! The [`workspace::resolve`] function rejects `..` escaping the root and
//! absolute paths outside the root, returning a descriptive `String` error
//! suitable for the `Result<_, String>` trait signature.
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
pub mod sandbox;
pub mod workspace;

pub use client::{
    ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DEFAULT_BASE_URL,
    DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
};
pub use error::ChronoVmError;
pub use manager::ChronoVmSandboxManager;
pub use sandbox::{BoxFuture, ChronoVmSandbox, ExecResult, Sandbox};
pub use workspace::resolve;