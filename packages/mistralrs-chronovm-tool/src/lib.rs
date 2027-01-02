//! Pure-Rust ChronoVM agent toolkit for
//! [EricLBuehler/mistral.rs](https://github.com/EricLBuehler/mistral.rs),
//! implementing the exact `Agent` async tool-calling contract
//! (`mistralrs/src/agent.rs`: [`CalledFunction`], [`ToolSpec`],
//! [`AsyncToolCallback`], [`ToolRegistration`]) on top of **ChronoVM**
//! bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs.
//!
//! This is Pure-Rust crate #38 in the ChronoVM adapter family. It
//! re-declares a minimal, self-contained mirror of the upstream contract so
//! downstream code can depend on this single crate without pulling in the
//! whole mistral.rs workspace.
//!
//! ```ignore
//! pub struct CalledFunction { pub name: String, pub arguments: String }
//! pub struct ToolSpec { pub name: String, pub description: String, pub parameters: serde_json::Value }
//! pub type AsyncToolCallback = dyn Fn(CalledFunction) -> Pin<Box<dyn Future<Output = Result<String, Error>> + Send>> + Send + Sync;
//! pub struct ToolRegistration { pub spec: ToolSpec, pub callback: Arc<AsyncToolCallback> }
//! ```
//!
//! [`ChronoVmAgentToolkit`] exposes 9 native async tools ready for
//! `mistralrs::AgentBuilder`:
//!
//! - `chronovm_create_sandbox`
//! - `chronovm_exec`
//! - `chronovm_write_file`
//! - `chronovm_read_file`
//! - `chronovm_checkpoint`
//! - `chronovm_fork`
//! - `chronovm_sleep`
//! - `chronovm_wake`
//! - `chronovm_destroy` (404-idempotent)
//!
//! plus [`ChronoVmAgentToolkit::dispatch`] for name-based routing.
//!
//! # Hosted service notice
//!
//! This toolkit talks to the hosted ChronoVM Edge REST service at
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
//! - **Sandbox ID resolution**: top-level `vm_id` → `sandbox_id` → `id` FIRST;
//!   `daemon.*` fields are only a last-resort fallback.
//! - **Exec framing**: commands are wrapped with the
//!   `__MRS_CVM_EXIT__:<code>` sentinel footer. The `printf` format uses `%s`
//!   with `"$__rc"` as a separate argv — never `$__rc` inside single quotes.
//! - **Timeout ordering**: whenever `timeout_secs` is set, the whole
//!   `cd <cwd> && <cmd>` pipeline is wrapped as
//!   `timeout <secs> sh -c '<inner>'`, so POSIX `timeout` never tries to exec
//!   the shell builtin `cd` directly.
//! - **File transfer**: base64 round-trip with `mkdir -p "$(dirname <quoted>)"`.
//!   All base64 payloads are decoded leniently (Linux `base64` wraps at 76
//!   columns, so every ASCII whitespace byte is stripped before decoding).
//! - **No lock across `.await`**: state is snapshotted and the guard dropped
//!   before every remote call.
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
pub mod toolkit;

pub use client::{
    build_command_with_timeout, build_read_file_script, build_wrapped_command,
    build_write_file_script, ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse,
    DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
};
pub use contract::{
    tool_names, AgentToolkit, AsyncToolCallback, CalledFunction, ToolRegistration, ToolSpec,
};
pub use error::{Error, ErrorKind};
pub use toolkit::{
    is_timeout_exit, map_status_error, map_transport_error, ChronoVmAgentToolkit,
};