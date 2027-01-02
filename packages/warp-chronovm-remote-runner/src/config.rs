//! Warp orchestration config and task types.
//!
//! This module re-declares a minimal, self-contained mirror of Warp's core
//! orchestration types — so downstream code can depend on this single crate
//! without pulling in the whole Warp workspace — while implementing the
//! ChronoVM remote agent runner contract.
//!
//! # Types
//!
//! - [`OrchestrationConfig`]: top-level config (model, harness, execution mode).
//! - [`OrchestrationExecutionMode`]: `Local | Remote { environment_id, worker_host, runner_id }`.
//! - [`OrchestrationConfigStatus`]: `None | Approved | Disapproved`.
//! - [`RunAgentTask`]: prompt, command, cwd, env, timeout_ms.
//!
//! # Source
//!
//! Mirrors `warpdotdev/warp` `crates/ai/src/agent/orchestration_config.rs` exactly.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Status of an orchestration config (approval workflow).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum OrchestrationConfigStatus {
    /// No status set yet (default).
    #[default]
    #[serde(rename = "None")]
    None,
    /// Config has been approved for execution.
    #[serde(rename = "Approved")]
    Approved,
    /// Config has been disapproved.
    #[serde(rename = "Disapproved")]
    Disapproved,
}

/// Execution mode: where the agent runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "PascalCase")]
pub enum OrchestrationExecutionMode {
    /// Run locally on the same machine.
    Local,
    /// Run remotely on a ChronoVM microVM.
    Remote {
        /// The VM/sandbox id (e.g. `sbx-...`).
        environment_id: String,
        /// The base URL of the remote worker host.
        worker_host: String,
        /// The runner id (e.g. a unique runner name or UUID).
        runner_id: String,
    },
}

/// Top-level orchestration config (which model, which harness, where to run).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrchestrationConfig {
    /// The model id (e.g. `claude-3-5-sonnet`).
    pub model_id: String,
    /// The harness type (e.g. `warp-agent`, `code-interpreter`).
    pub harness_type: String,
    /// The execution mode (Local or Remote).
    pub execution_mode: OrchestrationExecutionMode,
    /// The approval status (default: None).
    #[serde(default)]
    pub status: OrchestrationConfigStatus,
}

impl OrchestrationConfig {
    /// Create a new config with `Local` execution mode and `None` status.
    #[must_use]
    pub fn new_local(model_id: impl Into<String>, harness_type: impl Into<String>) -> Self {
        Self {
            model_id: model_id.into(),
            harness_type: harness_type.into(),
            execution_mode: OrchestrationExecutionMode::Local,
            status: OrchestrationConfigStatus::None,
        }
    }

    /// Create a new config with `Remote` execution mode and `None` status.
    #[must_use]
    pub fn new_remote(
        model_id: impl Into<String>,
        harness_type: impl Into<String>,
        environment_id: impl Into<String>,
        worker_host: impl Into<String>,
        runner_id: impl Into<String>,
    ) -> Self {
        Self {
            model_id: model_id.into(),
            harness_type: harness_type.into(),
            execution_mode: OrchestrationExecutionMode::Remote {
                environment_id: environment_id.into(),
                worker_host: worker_host.into(),
                runner_id: runner_id.into(),
            },
            status: OrchestrationConfigStatus::None,
        }
    }

    /// Set the status (builder pattern).
    #[must_use]
    pub fn with_status(mut self, status: OrchestrationConfigStatus) -> Self {
        self.status = status;
        self
    }

    /// Check if the config is approved for execution.
    #[must_use]
    pub fn is_approved(&self) -> bool {
        self.status == OrchestrationConfigStatus::Approved
    }
}

/// A single agent task to run (prompt, optional command, optional cwd, env, timeout).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunAgentTask {
    /// The prompt text for the agent.
    pub prompt: String,
    /// Optional shell command to execute.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Optional working directory (cwd).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Environment variables to inject.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// Timeout in milliseconds (optional).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

impl RunAgentTask {
    /// Create a new task with just a prompt.
    #[must_use]
    pub fn new(prompt: impl Into<String>) -> Self {
        Self {
            prompt: prompt.into(),
            command: None,
            cwd: None,
            env: BTreeMap::new(),
            timeout_ms: None,
        }
    }

    /// Builder: set `command`.
    #[must_use]
    pub fn with_command(mut self, command: impl Into<String>) -> Self {
        self.command = Some(command.into());
        self
    }

    /// Builder: set `cwd`.
    #[must_use]
    pub fn with_cwd(mut self, cwd: impl Into<String>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    /// Builder: set `env`.
    #[must_use]
    pub fn with_env(mut self, env: BTreeMap<String, String>) -> Self {
        self.env = env;
        self
    }

    /// Builder: set `timeout_ms`.
    #[must_use]
    pub fn with_timeout_ms(mut self, ms: u64) -> Self {
        self.timeout_ms = Some(ms);
        self
    }
}