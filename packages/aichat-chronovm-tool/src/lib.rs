//! Pure-Rust ChronoVM tool-calling library + CLI for
//! [sigoden/aichat]'s `llm-functions` tool-calling contract, exposing
//! nine ChronoVM microVM tools backed by bare-metal AMD Zen 5 / Linux 6.12
//! KVM microVMs.
//!
//! This is Pure-Rust crate #40 in the ChronoVM adapter family. It
//! implements aichat's `functions.json` schema and JSON-args CLI binary
//! `chronovm-aichat-tool`.
//!
//! ```ignore
//! use aichat_chronovm_tool::ChronoVmAiChatRunner;
//!
//! # async fn example() -> Result<(), Box<dyn std::error::Error>> {
//! let runner = ChronoVmAiChatRunner::from_api_key("cvm_trk_...")?;
//!
//! // Print declarations
//! for decl in ChronoVmAiChatRunner::declarations() {
//!     println!("{}: {}", decl.name, decl.description);
//! }
//!
//! // Execute a tool
//! let result = runner.execute_tool(
//!     "chronovm_create_sandbox",
//!     r#"{"name": "test-vm"}"#
//! ).await?;
//! # Ok(())
//! # }
//! ```
//!
//! # Nine Tools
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
//! # Hosted Service Notice
//!
//! This library talks to the hosted ChronoVM Edge REST service at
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
//! - `POST   /edge/v1/sandboxes`                  — create
//! - `POST   /edge/v1/sandboxes/{id}/exec`        — run a shell command
//! - `POST   /edge/v1/sandboxes/{id}/checkpoint`  — Merkle CoW checkpoint
//! - `POST   /edge/v1/sandboxes/{id}/sleep`       — hibernate, `$0/hr`
//! - `POST   /edge/v1/sandboxes/{id}/wake`        — resume
//! - `DELETE /edge/v1/sandboxes/{id}`             — destroy (404 is idempotent OK)
//!
//! # Wire Conventions
//!
//! - **Sandbox ID resolution**: top-level `vm_id` → `sandbox_id` → `id` FIRST;
//!   `daemon.*` fields are only a last-resort fallback.
//! - **Exec framing**: commands are wrapped with the
//!   `__AICHAT_CVM_EXIT__:<code>` sentinel footer.
//! - **Exec response parsing**: ChronoVM Edge returns output inside
//!   `daemon.clean_stdout` / `daemon.stdout` / `daemon.stderr` /
//!   `daemon.exit_code` (fallback top-level fields). BOTH shapes are parsed.
//! - **Timeout ordering**: whenever `timeout_secs` is set, the whole
//!   `cd <cwd> && <cmd>` pipeline is wrapped as `timeout <secs> sh -c '<inner>'`.
//! - **File transfer**: base64 round-trip with `mkdir -p "$(dirname ...)"` and
//!   full ASCII-whitespace stripping before decode.
//! - **Sandbox registry**: the engine tracks sandboxes keyed by a
//!   caller-chosen name.
//!
//! # Purity
//!
//! - **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only.
//! - **Zero `unsafe`** (not even in tests): `#![forbid(unsafe_code)]`.
//! - **Zero warnings** under `cargo clippy --all-targets -- -D warnings`.

#![forbid(unsafe_code)]

pub mod client;
pub mod declarations;
pub mod engine;
pub mod error;
pub mod runner;

pub use client::{
    build_command_with_timeout, build_mkdir_script, build_read_file_script,
    build_wrapped_command, build_write_file_script, ChronoVmConfig, CreateSandboxRequest,
    CreateSandboxResponse, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
    DEFAULT_WORKSPACE_DIR, EXIT_SENTINEL_PREFIX,
};
pub use declarations::{function_declarations, FunctionDeclaration};
pub use engine::ChronoVmEngine;
pub use error::{Error, ErrorKind};
pub use runner::ChronoVmAiChatRunner;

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