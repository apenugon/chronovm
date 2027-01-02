//! Pure-Rust community tool adapter for [thClaws/thClaws]'s native `Tool`
//! trait + `ToolRegistry` seam, exposing nine ChronoVM microVM tools backed by
//! bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs.
//!
//! This crate implements thClaws's upstream tool contract from
//! `crates/core/src/tools/mod.rs`:
//!
//! ```ignore
//! pub struct AuditSummary {
//!     pub targets: Vec<String>,
//!     pub summary: Option<String>,
//! }
//!
//! pub enum AuditToolKind {
//!     Builtin,
//!     Mcp,
//!     Workflow,
//!     Sandbox,
//! }
//!
//! pub enum OffBox {
//!     Local,
//!     CloudCompute,
//!     Network,
//! }
//!
//! #[async_trait]
//! pub trait Tool: Send + Sync {
//!     fn name(&self) -> &'static str;
//!     fn description(&self) -> &'static str;
//!     fn input_schema(&self) -> serde_json::Value;
//!     async fn call(&self, input: serde_json::Value) -> Result<String, Error>;
//!     fn requires_approval(&self, _input: &serde_json::Value) -> bool { ... }
//!     fn approval_summary(&self, _input: &serde_json::Value) -> Option<String> { ... }
//!     fn audit_kind(&self) -> AuditToolKind { ... }
//!     fn audit_summary(&self, _input: &serde_json::Value) -> Option<AuditSummary> { ... }
//!     fn parallelizable(&self) -> bool { ... }
//!     fn off_box(&self, _input: &serde_json::Value) -> OffBox { ... }
//! }
//! ```
//!
//! # Example
//!
//! ```ignore
//! use thclaws_chronovm_tool::ChronoVmToolset;
//! use serde_json::json;
//!
//! # async fn example() -> Result<(), Box<dyn std::error::Error>> {
//! let toolset = ChronoVmToolset::from_api_key("cvm_trk_...")?;
//!
//! // Export tool definitions for dynamic registration
//! for def in toolset.tool_defs() {
//!     println!("{}: {}", def.name, def.description);
//! }
//!
//! // Execute a tool
//! let create_tool = toolset.get("chronovm_create_sandbox").unwrap();
//! let result = create_tool.call(json!({
//!     "name": "my-vm",
//!     "template": "coding-agent"
//! })).await?;
//! println!("{}", result);
//! # Ok(())
//! # }
//! ```
//!
//! # Nine Tools
//!
//! 1. `chronovm_create_sandbox` — provision a microVM under a name
//! 2. `chronovm_exec`          — run a shell command (with cwd & timeout)
//! 3. `chronovm_write_file`    — write a file (base64 round-trip)
//! 4. `chronovm_read_file`     — read a file (base64 round-trip)
//! 5. `chronovm_checkpoint`    — Merkle CoW snapshot (~7.44 ms)
//! 6. `chronovm_fork`          — new VM from a checkpoint (~11.45 ms CoW fork)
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
//!   `__THCLAWS_CVM_EXIT__:<code>` sentinel footer.
//! - **Exec response parsing**: ChronoVM Edge returns output inside
//!   `daemon.clean_stdout` / `daemon.stdout` / `daemon.stderr` /
//!   `daemon.exit_code` (fallback top-level fields). BOTH shapes are parsed.
//! - **Timeout ordering**: whenever `timeout_secs` is set, the whole
//!   `cd <cwd> && <cmd>` pipeline is wrapped as `timeout <secs> sh -c '<inner>'`.
//! - **File transfer**: base64 round-trip with `mkdir -p "$(dirname ...)"` and
//!   full ASCII-whitespace stripping before decode.
//! - **Sandbox registry**: the engine tracks sandboxes keyed by a
//!   caller-chosen name (registered via both `chronovm_create_sandbox` and
//!   `chronovm_fork`).
//!
//! # Purity
//!
//! - **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only.
//! - **Zero unsafe**: `#![forbid(unsafe_code)]` enforced.
//! - **Zero `unwrap()`** in library code (except `Option`/`Result` combinators).

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod client;
pub mod contract;
pub mod engine;
pub mod error;
pub mod tools;

pub use client::{
    ChronoVmConfig, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
    DEFAULT_WORKSPACE_DIR,
};
pub use contract::{
    AuditSummary, AuditToolKind, ChronoVmToolset, OffBox, Tool, ToolDefinition,
};
pub use engine::ChronoVmEngine;
pub use error::{Error, ErrorKind};

/// All nine ChronoVM tool names exported by [`ChronoVmToolset`].
#[must_use]
pub fn all_tool_names() -> Vec<&'static str> {
    vec![
        "chronovm_checkpoint",
        "chronovm_create_sandbox",
        "chronovm_destroy",
        "chronovm_exec",
        "chronovm_fork",
        "chronovm_read_file",
        "chronovm_sleep",
        "chronovm_wake",
        "chronovm_write_file",
    ]
}