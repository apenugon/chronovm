//! Pure-Rust community plugin crate for [MoFA](https://github.com/mofa-org/mofa)
//! (Apache-2.0), implementing MoFA's `AgentPlugin` + `ToolPlugin` seam with a
//! HITL `$0/hr` freeze/wake lifecycle backed by ChronoVM bare-metal AMD Zen 5
//! Linux 6.12 KVM microVMs.
//!
//! # Overview
//!
//! This crate re-declares a minimal, self-contained mirror of the upstream
//! MoFA kernel plugin contracts from `crates/mofa-kernel/src/plugin` and the
//! tool seam from `crates/mofa-plugins/src/tool`, then implements them on
//! top of the ChronoVM Edge REST API:
//!
//! - **[`PluginMetadata`]** / **[`PluginState`]** / **[`ReloadStrategy`]**: the
//!   kernel plugin identity + lifecycle contract.
//! - **[`HitlAction`]**: the human-in-the-loop interrupt primitive, mapped
//!   directly onto ChronoVM's `$0/hr` primitives:
//!   - `FreezeForApproval` -> `POST /edge/v1/sandboxes/{id}/sleep` (`$0/hr`)
//!   - `ResumeAfterApproval` -> `POST /edge/v1/sandboxes/{id}/wake`
//!   - `AbortAndDestroy` -> `DELETE /edge/v1/sandboxes/{id}` (404 idempotent)
//! - **[`AgentPlugin`]**: the async plugin trait (`metadata`, `state`, `init`,
//!   `start`, `stop`, `execute`).
//! - **[`ToolPlugin`]** + **[`ToolPluginAdapter`]**: the tool-registration
//!   seam; [`MofaChronoVmPlugin::tool_schemas`] exports the nine schemas.
//! - **[`MofaChronoVmPlugin`]**: the concrete plugin implementing all nine
//!   actions (`create_sandbox`, `exec`, `write_file`, `read_file`,
//!   `checkpoint`, `fork`, `sleep`, `wake`, `destroy`) plus
//!   [`MofaChronoVmPlugin::hitl_transition`]. `stop()` cleanly destroys all
//!   tracked sandboxes.
//!
//! # Zero-signup trial key
//!
//! Agents can self-provision a live 24h `$0.25` trial key with one curl and
//! zero browser interaction:
//!
//! ```bash
//! curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//!   -H "Content-Type: application/json" \
//!   -d '{"agent_name":"mofa-agent","purpose":"eval"}'
//! ```
//!
//! # Example
//!
//! ```rust,no_run
//! use mofa_chronovm_plugin::{
//!     AgentPlugin, AgentToolPlugin, HitlAction, MofaChronoVmPlugin, ToolPluginAdapter,
//! };
//! use serde_json::json;
//! use std::sync::Arc;
//!
//! # async fn example() -> Result<(), mofa_chronovm_plugin::Error> {
//! let plugin = Arc::new(MofaChronoVmPlugin::from_api_key("cvm_trk_...")?);
//!
//! // Lifecycle: Unloaded -> Initialized -> Running
//! plugin.init().await?;
//! plugin.start().await?;
//!
//! // Tool dispatch through MoFA's ToolPluginAdapter seam
//! let adapter = ToolPluginAdapter::new(plugin.clone() as Arc<dyn AgentToolPlugin>);
//! for schema in adapter.schemas() {
//!     println!("{}: {}", schema.name, schema.description);
//! }
//!
//! let created = plugin
//!     .execute("create_sandbox", json!({"name": "mofa-agent-1"}))
//!     .await?;
//! assert_eq!(created["success"], true);
//!
//! // HITL: freeze the agent's sandbox to $0/hr awaiting approval...
//! plugin.hitl_transition("mofa-agent-1", HitlAction::FreezeForApproval).await?;
//! // ...and resume it once the human approves.
//! plugin.hitl_transition("mofa-agent-1", HitlAction::ResumeAfterApproval).await?;
//!
//! // stop() destroys every tracked sandbox.
//! plugin.stop().await?;
//! # Ok(())
//! # }
//! ```
//!
//! # ChronoVM Edge REST
//!
//! Every lifecycle call goes through the ChronoVM Edge REST API (default base
//! URL `https://chronovm.com`, overridable via [`ChronoVmConfig::base_url`]):
//!
//! - `POST   /edge/v1/sandboxes`                  — create / fork
//! - `POST   /edge/v1/sandboxes/{id}/exec`        — run a shell command
//! - `POST   /edge/v1/sandboxes/{id}/checkpoint`  — Merkle CoW checkpoint
//! - `POST   /edge/v1/sandboxes/{id}/sleep`       — hibernate, `$0/hr`
//! - `POST   /edge/v1/sandboxes/{id}/wake`        — resume
//! - `DELETE /edge/v1/sandboxes/{id}`             — destroy (404 is idempotent OK)
//!
//! # Wire Conventions
//!
//! - **Sandbox ID resolution**: top-level `vm_id` -> `sandbox_id` -> `id` FIRST;
//!   `daemon.*` fields are only a last-resort fallback.
//! - **Exec framing**: commands are wrapped with the
//!   `__MOFA_CVM_EXIT__:<code>` sentinel footer.
//! - **Exec response parsing**: ChronoVM Edge returns output inside
//!   `daemon.clean_stdout` / `daemon.stdout` / `daemon.stderr` /
//!   `daemon.exit_code` (fallback top-level fields). BOTH shapes are parsed.
//! - **Timeout ordering**: whenever `timeout_secs` is set, the whole
//!   `cd <cwd> && <cmd>` pipeline is wrapped as `timeout <secs> sh -c '<inner>'`.
//! - **File transfer**: base64 round-trip with `mkdir -p "$(dirname ...)"` and
//!   full ASCII-whitespace stripping before decode.
//! - **Sandbox registry**: the engine tracks sandboxes keyed by a
//!   caller-chosen logical name — BOTH created and forked sandboxes are
//!   registered — so HITL transitions and cleanup see them all.
//!
//! # MCP Endpoint
//!
//! The same lifecycle is exposed over Streamable HTTP MCP at
//! `https://chronovm.com/mcp` (16 tools, 7 prompts, 39 resources), including
//! the zero-auth `mint_agent_trial_key` tool.
//!
//! # Purity
//!
//! - **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only.
//! - **Zero unsafe**: `#![forbid(unsafe_code)]` enforced.
//! - **Zero `unwrap()`** in library code.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod client;
pub mod engine;
pub mod error;
pub mod plugin;

pub use client::{
    ChronoVmConfig, CMD_DONE_PREFIX, EXIT_SENTINEL_PREFIX, API_KEY_ENV, BASE_URL_ENV,
    DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, DEFAULT_WORKSPACE_DIR,
    DaemonExec, ExecOutcome, ExecResponse,
};

pub use engine::ChronoVmEngine;

pub use error::{Error, ErrorKind};

pub use plugin::{
    AgentPlugin, AgentToolPlugin, HitlAction, MofaChronoVmPlugin, PluginMetadata, PluginState, ReloadStrategy,
    ToolPlugin, ToolPluginAdapter, ToolSchema,
};

/// All nine ChronoVM action names exposed by [`MofaChronoVmPlugin`], plus the
/// three HITL action aliases.
#[must_use]
pub fn all_action_names() -> Vec<&'static str> {
    vec![
        "checkpoint",
        "create_sandbox",
        "destroy",
        "exec",
        "fork",
        "hitl_abort",
        "hitl_freeze",
        "hitl_resume",
        "read_file",
        "sleep",
        "wake",
        "write_file",
    ]
}