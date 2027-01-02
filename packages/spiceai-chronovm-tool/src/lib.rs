//! Pure-Rust ChronoVM tool seam for [spiceai/spiceai]'s `SpiceModelTool` +
//! `SpiceToolCatalog` contract, declared in `crates/runtime/src/tools/mod.rs`,
//! implemented on top of **ChronoVM** bare-metal AMD Zen 5 / Linux 6.12 KVM
//! microVMs.
//!
//! This is Pure-Rust crate #37 in the ChronoVM adapter family. It
//! re-declares a minimal, self-contained mirror of the upstream Spice.ai tool
//! seam — [`ToolAccess`], [`SpiceModelTool`], and [`SpiceToolCatalog`] — so
//! downstream code can depend on this single crate without pulling in the
//! whole `spiceai` workspace.
//!
//! ```ignore
//! #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
//! pub enum ToolAccess { ReadOnly, ReadWrite }
//!
//! #[async_trait]
//! pub trait SpiceModelTool: Send + Sync {
//!     fn name(&self) -> Cow<'_, str>;
//!     fn description(&self) -> Option<Cow<'_, str>>;
//!     fn parameters(&self) -> Option<serde_json::Value>;
//!     fn access(&self) -> ToolAccess;
//!     async fn run(&self, args: &str) -> Result<serde_json::Value, Box<dyn std::error::Error + Send + Sync>>;
//! }
//!
//! #[async_trait]
//! pub trait SpiceToolCatalog: Send + Sync {
//!     fn name(&self) -> &str;
//!     fn as_any(&self) -> &dyn std::any::Any;
//!     async fn all(&self) -> Vec<Arc<dyn SpiceModelTool>>;
//! }
//! ```
//!
//! [`ChronoVmToolCatalog`] implements [`SpiceToolCatalog`], exposing nine
//! [`SpiceModelTool`] tools backed by a shared [`ChronoVmEngine`]:
//!
//! 1. `chronovm_create_sandbox` — provision a microVM under a name
//! 2. `chronovm_exec`          — run a shell command
//! 3. `chronovm_write_file`    — write a file (base64 round-trip)
//! 4. `chronovm_read_file`     — read a file (base64 round-trip)
//! 5. `chronovm_checkpoint`    — Merkle CoW snapshot
//! 6. `chronovm_fork`          — new VM from a checkpoint
//! 7. `chronovm_sleep`         — hibernate at `$0/hr`
//! 8. `chronovm_wake`          — resume a hibernated VM
//! 9. `chronovm_destroy`       — destroy a VM (idempotent 404)
//!
//! # Hosted service notice
//!
//! This tool seam talks to the hosted ChronoVM Edge REST service at
//! <https://chronovm.com>. A free Starter tier (no credit card) is available at
//! <https://chronovm.com/studio?tab=billing>. Self-hosted Edge is also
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
//!   `daemon.*` fields are only a last-resort fallback (they are internally
//!   tenant-prefixed).
//! - **Exec framing**: commands are wrapped with the
//!   `__SPICE_CVM_EXIT__:<code>` sentinel footer. The `printf` format uses `%s`
//!   with `"$__rc"` as a separate argv — never `$__rc` inside single quotes.
//! - **Exec response parsing**: ChronoVM Edge returns output inside
//!   `daemon.clean_stdout` / `daemon.stdout` / `daemon.stderr` /
//!   `daemon.exit_code` (fallback top-level `stdout` / `stderr` /
//!   `exit_code`). BOTH shapes are parsed.
//! - **Timeout ordering**: whenever `timeout_secs` is set, the whole
//!   `cd <cwd> && <cmd>` pipeline is wrapped as
//!   `timeout <secs> sh -c '<inner>'`, so POSIX `timeout` never tries to exec
//!   the shell builtin `cd` directly.
//! - **File transfer**: base64 round-trip. Writes create the parent directory
//!   with `mkdir -p "$(dirname ...)"`. All base64 payloads are decoded
//!   leniently (Linux `base64` wraps at 76 columns, so every ASCII whitespace
//!   byte is stripped before decoding), and the exit sentinel is stripped
//!   BEFORE base64 decoding.
//! - **Sandbox registry**: the engine tracks sandboxes keyed by a
//!   caller-chosen name; `exec` / `write_file` / `read_file` / `checkpoint` /
//!   `fork` / `sleep` / `wake` / `destroy` accept either a registered name or
//!   a raw `sbx-...` id.
//! - **No lock across `.await`**: registry state is snapshotted and the guard
//!   dropped before every remote call.
//!
//! # Purity
//!
//! - **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only.
//! - **Zero `unsafe`** (not even in tests): `#![forbid(unsafe_code)]`.
//! - **Zero warnings** under `cargo clippy --all-targets -- -D warnings`.

#![forbid(unsafe_code)]

pub mod catalog;
pub mod client;
pub mod contract;
pub mod engine;
pub mod error;
pub mod tools;

pub use catalog::ChronoVmToolCatalog;
pub use client::{
    build_command_with_timeout, build_mkdir_script, build_read_file_script,
    build_wrapped_command, build_write_file_script, ChronoVmConfig, CreateSandboxRequest,
    CreateSandboxResponse, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
    DEFAULT_WORKSPACE_DIR, EXIT_SENTINEL_PREFIX,
};
pub use contract::{
    chronovm_tool_catalog_name, SpiceModelTool, SpiceToolCatalog, ToolAccess,
    CHRONOVM_TOOL_CATALOG_NAME,
};
pub use engine::ChronoVmEngine;
pub use error::{Error, ErrorKind};
pub use tools::{
    CheckpointTool, CreateSandboxTool, DestroyTool, ExecTool, ForkTool, ReadFileTool, SleepTool,
    ToolResult, WakeTool, WriteFileTool,
};

/// The nine ChronoVM tool names, in catalog order.
pub const CHRONOVM_TOOL_NAMES: [&str; 9] = [
    "chronovm_create_sandbox",
    "chronovm_exec",
    "chronovm_write_file",
    "chronovm_read_file",
    "chronovm_checkpoint",
    "chronovm_fork",
    "chronovm_sleep",
    "chronovm_wake",
    "chronovm_destroy",
];