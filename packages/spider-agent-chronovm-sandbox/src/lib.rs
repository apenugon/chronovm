//! Pure-Rust community adapter crate for [spider-rs/spider]'s `spider_agent`
//! concurrent web-automation/research agents, providing hardware-isolated
//! Linux 6.12 KVM microVMs via ChronoVM bare-metal AMD Zen 5 servers with
//! Merkle CoW crawl-session forks and `$0/hr` sleep/wake.
//!
//! # Overview
//!
//! This crate fulfills the Spider Agent isolation contract by providing a
//! full-featured executor backed by ChronoVM bare-metal AMD Zen 5 KVM microVMs.
//! It supports:
//!
//! - **Create**: Provision new sandboxes from `coding-agent` or `desktop-agent` templates
//! - **Exec**: Run shell commands with mode-aware policies (cwd & timeout)
//! - **File I/O**: Write and read files via base64 round-trips
//! - **Checkpoint**: Take Merkle CoW snapshots (~7.44 ms)
//! - **Fork**: Spawn new sandboxes from checkpoints (~11.45 ms CoW fork)
//! - **Sleep/Wake**: Hibernate and resume sandboxes at $0/hr idle billing
//! - **Destroy**: Clean up sandboxes (idempotent, treating 404 as success)
//! - **Parallel Fanout**: Fork N concurrent KVM branches from one checkpoint for web crawlers
//!
//! # Example
//!
//! ```rust,no_run
//! use spider_agent_chronovm_sandbox::{
//!     SpiderChronoVmRegistry,
//!     ChronoVmEngine,
//!     ChronoVmConfig,
//! };
//! use serde_json::json;
//! use std::sync::Arc;
//!
//! # async fn example() -> Result<(), spider_agent_chronovm_sandbox::Error> {
//! let engine = ChronoVmEngine::from_env()?;
//! let registry = SpiderChronoVmRegistry::new(Arc::new(engine)).await?;
//!
//! // Create a sandbox
//! let result = registry.dispatch(
//!     "chronovm_create_sandbox",
//!     json!({"name": "my-crawler", "template": "coding-agent"})
//! ).await?;
//!
//! // Execute a command
//! let result = registry.dispatch(
//!     "chronovm_exec",
//!     json!({
//!         "sandbox_id": "my-crawler",
//!         "command": "echo 'Hello from the microVM!'",
//!         "cwd": "/workspace"
//!     })
//! ).await?;
//!
//! // Clean up
//! registry.destroy_all_sandboxes().await?;
//! # Ok(())
//! # }
//! ```
//!
//! # Nine Tools
//!
//! 1. `chronovm_create_sandbox` — provision a microVM under a name
//! 2. `chronovm_exec` — run a shell command (with cwd & timeout)
//! 3. `chronovm_write_file` — write a file (base64 round-trip)
//! 4. `chronovm_read_file` — read a file (base64 round-trip)
//! 5. `chronovm_checkpoint` — Merkle CoW snapshot (~7.44 ms)
//! 6. `chronovm_fork` — new VM from a checkpoint (~11.45 ms CoW fork)
//! 7. `chronovm_sleep` — hibernate at `$0/hr`
//! 8. `chronovm_wake` — resume a hibernated VM
//! 9. `chronovm_destroy` — destroy a VM (idempotent 404)
//!
//! # Wire Conventions
//!
//! - **Sandbox ID resolution**: top-level `vm_id` → `sandbox_id` → `id` FIRST;
//!   `daemon.*` fields are only a last-resort fallback.
//! - **Exec framing**: commands are wrapped with the
//!   `__SPIDER_CVM_EXIT__:<code>` sentinel footer.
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
pub mod engine;
pub mod error;
pub mod tools;

pub use client::{
    ChronoVmConfig, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
    DEFAULT_WORKSPACE_DIR, EXIT_SENTINEL_PREFIX, CMD_DONE_PREFIX,
};
pub use engine::ChronoVmEngine;
pub use error::{Error, ErrorKind};
pub use tools::{
    CustomToolResult, CustomToolSpec, SpiderChronoVmRegistry, SpiderSandboxTool, ToolDefinition,
};

/// All nine ChronoVM tool names exported by [`SpiderChronoVmRegistry`].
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