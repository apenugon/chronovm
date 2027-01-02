//! thClaws `Tool` trait + `ToolRegistry` contract types and the
//! [`ChronoVmToolset`] builder.
//!
//! This module re-declares a minimal, self-contained mirror of the upstream
//! thClaws tool seam from `crates/core/src/tools/mod.rs`, so downstream code
//! can depend on this single crate without pulling in the whole `thClaws`
//! workspace.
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

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::engine::ChronoVmEngine;
use crate::error::Error;
use crate::tools;

/// Audit summary metadata attached to a tool invocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditSummary {
    /// Targets affected by this tool call (sandbox ids, file paths, etc.).
    pub targets: Vec<String>,
    /// Human-readable summary of the operation.
    pub summary: Option<String>,
}

/// Classification of a tool kind for audit and policy purposes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AuditToolKind {
    /// Built-in tool shipped with thClaws core.
    Builtin,
    /// Model Context Protocol tool.
    Mcp,
    /// Workflow step tool.
    Workflow,
    /// Sandbox / microVM tool.
    Sandbox,
}

/// Execution locus: where does this tool run?
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OffBox {
    /// Runs on the local machine.
    Local,
    /// Runs on remote cloud compute (e.g. ChronoVM KVM microVMs).
    CloudCompute,
    /// Runs on a network peer.
    Network,
}

/// Asynchronous tool trait, mirroring upstream `Tool` from
/// `crates/core/src/tools/mod.rs`.
///
/// Implementors provide tool metadata (name, description, schema) and an
/// async `call` entrypoint that takes JSON input and returns JSON output as
/// a string. The remaining methods provide approval gating, audit metadata,
/// parallelism hints, and execution-locus hints.
#[async_trait]
pub trait Tool: Send + Sync {
    /// Stable tool name (e.g. `chronovm_create_sandbox`).
    fn name(&self) -> &'static str;

    /// One-line human-readable description.
    fn description(&self) -> &'static str;

    /// JSON Schema for the tool's input.
    fn input_schema(&self) -> serde_json::Value;

    /// Execute the tool with the given JSON input.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] for validation, HTTP, decode, and process failures.
    async fn call(&self, input: serde_json::Value) -> Result<String, Error>;

    /// Does this tool mutate state and require user approval before running?
    ///
    /// Default: `true` for create/exec/write/checkpoint/fork/sleep/wake/destroy;
    /// `false` for read_file.
    fn requires_approval(&self, _input: &serde_json::Value) -> bool {
        true
    }

    /// Human-readable summary shown to the user in the approval prompt.
    ///
    /// Default: `None`.
    fn approval_summary(&self, _input: &serde_json::Value) -> Option<String> {
        None
    }

    /// Audit classification for policy/audit trails.
    ///
    /// Default: [`AuditToolKind::Sandbox`].
    fn audit_kind(&self) -> AuditToolKind {
        AuditToolKind::Sandbox
    }

    /// Structured audit metadata (targets, summary) for the call.
    ///
    /// Default: `None`.
    fn audit_summary(&self, _input: &serde_json::Value) -> Option<AuditSummary> {
        None
    }

    /// Can multiple calls to this tool run in parallel without contention?
    ///
    /// Default: `false` for mutating tools; `true` for read-only tools like
    /// read_file and checkpoint.
    fn parallelizable(&self) -> bool {
        false
    }

    /// Where does this tool execute?
    ///
    /// Default: [`OffBox::CloudCompute`] (ChronoVM KVM microVMs).
    fn off_box(&self, _input: &serde_json::Value) -> OffBox {
        OffBox::CloudCompute
    }
}

/// Tool definition exported by [`ChronoVmToolset::tool_defs`].
#[derive(Debug, Clone, Serialize)]
pub struct ToolDefinition {
    /// Tool name.
    pub name: String,
    /// Tool description.
    pub description: String,
    /// JSON Schema for the input.
    pub input_schema: serde_json::Value,
}

/// [`ChronoVmToolset`] builds and registers all 9 ChronoVM tools sharing one
/// [`Arc<ChronoVmEngine>`], and exposes lookup + export APIs.
///
/// Use [`ChronoVmToolset::get`] to retrieve an `Arc<dyn Tool>` by name, or
/// [`ChronoVmToolset::tool_defs`] to export JSON tool definitions for
/// dynamic agent registration.
pub struct ChronoVmToolset {
    engine: Arc<ChronoVmEngine>,
    registry: HashMap<&'static str, Arc<dyn Tool>>,
}

impl ChronoVmToolset {
    /// Build a toolset with an explicit engine.
    ///
    /// Registers all 9 tools:
    /// - `chronovm_create_sandbox`
    /// - `chronovm_exec`
    /// - `chronovm_write_file`
    /// - `chronovm_read_file`
    /// - `chronovm_checkpoint`
    /// - `chronovm_fork`
    /// - `chronovm_sleep`
    /// - `chronovm_wake`
    /// - `chronovm_destroy`
    #[must_use]
    pub fn new(engine: Arc<ChronoVmEngine>) -> Self {
        let mut registry: HashMap<&'static str, Arc<dyn Tool>> = HashMap::new();
        let create: Arc<dyn Tool> = Arc::new(tools::CreateSandboxTool::new(Arc::clone(&engine)));
        registry.insert(create.name(), create);
        let exec: Arc<dyn Tool> = Arc::new(tools::ExecTool::new(Arc::clone(&engine)));
        registry.insert(exec.name(), exec);
        let write_file: Arc<dyn Tool> = Arc::new(tools::WriteFileTool::new(Arc::clone(&engine)));
        registry.insert(write_file.name(), write_file);
        let read_file: Arc<dyn Tool> = Arc::new(tools::ReadFileTool::new(Arc::clone(&engine)));
        registry.insert(read_file.name(), read_file);
        let checkpoint: Arc<dyn Tool> = Arc::new(tools::CheckpointTool::new(Arc::clone(&engine)));
        registry.insert(checkpoint.name(), checkpoint);
        let fork: Arc<dyn Tool> = Arc::new(tools::ForkTool::new(Arc::clone(&engine)));
        registry.insert(fork.name(), fork);
        let sleep: Arc<dyn Tool> = Arc::new(tools::SleepTool::new(Arc::clone(&engine)));
        registry.insert(sleep.name(), sleep);
        let wake: Arc<dyn Tool> = Arc::new(tools::WakeTool::new(Arc::clone(&engine)));
        registry.insert(wake.name(), wake);
        let destroy: Arc<dyn Tool> = Arc::new(tools::DestroyTool::new(Arc::clone(&engine)));
        registry.insert(destroy.name(), destroy);
        Self { engine, registry }
    }

    /// Build a toolset from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmEngine::from_env`] and HTTP client errors.
    pub fn from_env() -> Result<Self, Error> {
        Ok(Self::new(Arc::new(ChronoVmEngine::from_env()?)))
    }

    /// Build a toolset with an explicit API key and the default base URL.
    ///
    /// # Errors
    ///
    /// Propagates HTTP client construction errors.
    pub fn from_api_key(api_key: impl Into<String>) -> Result<Self, Error> {
        Ok(Self::new(Arc::new(ChronoVmEngine::from_api_key(api_key)?)))
    }

    /// Accessor for the underlying shared engine.
    #[must_use]
    pub fn engine(&self) -> &Arc<ChronoVmEngine> {
        &self.engine
    }

    /// Look up a tool by name.
    ///
    /// Returns `None` if the name is not registered.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.registry.get(name).cloned()
    }

    /// Export JSON tool definitions for all 9 tools.
    ///
    /// Useful for dynamic agent registration or documentation generation.
    #[must_use]
    pub fn tool_defs(&self) -> Vec<ToolDefinition> {
        let mut names: Vec<&str> = self.registry.keys().copied().collect();
        names.sort();
        names
            .into_iter()
            .filter_map(|name| self.registry.get(name).map(|tool| ToolDefinition {
                name: tool.name().to_string(),
                description: tool.description().to_string(),
                input_schema: tool.input_schema(),
            }))
            .collect()
    }
}