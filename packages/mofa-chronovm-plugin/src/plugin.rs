//! MoFA kernel plugin seam: [`PluginMetadata`], [`PluginState`],
//! [`ReloadStrategy`], [`HitlAction`], [`ToolSchema`], the [`AgentPlugin`]
//! async trait, the [`ToolPlugin`] trait, the [`ToolPluginAdapter`], and the
//! concrete [`MofaChronoVmPlugin`] implementing all nine ChronoVM sandbox
//! actions plus the HITL `$0/hr` freeze/wake lifecycle.
//!
//! This module re-declares a minimal, self-contained mirror of the upstream
//! MoFA contracts from `crates/mofa-kernel/src/plugin` and
//! `crates/mofa-plugins/src/tool`, so downstream code can depend on this
//! single crate without pulling in the whole `mofa` workspace.
//!
//! ```ignore
//! // crates/mofa-kernel/src/plugin
//! pub struct PluginMetadata {
//!     pub id: String,
//!     pub name: String,
//!     pub version: String,
//!     pub description: String,
//!     pub capabilities: Vec<String>,
//! }
//!
//! pub enum PluginState {
//!     Unloaded, Initialized, Running, Paused, Stopped, Error,
//! }
//!
//! pub enum ReloadStrategy {
//!     Immediate, Debounced(Duration), Manual, OnIdle,
//! }
//!
//! pub enum HitlAction {
//!     FreezeForApproval, ResumeAfterApproval, AbortAndDestroy,
//! }
//!
//! #[async_trait]
//! pub trait AgentPlugin: Send + Sync {
//!     fn metadata(&self) -> PluginMetadata;
//!     fn state(&self) -> PluginState;
//!     async fn init(&mut self) -> Result<(), PluginError>;
//!     async fn start(&mut self) -> Result<(), PluginError>;
//!     async fn stop(&mut self) -> Result<(), PluginError>;
//!     async fn execute(&self, action: &str, params: Value) -> Result<Value, PluginError>;
//! }
//! ```

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::RwLock;
use tracing::debug;

use crate::client::{
    decode_base64_lenient, encode_base64, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
};
use crate::engine::ChronoVmEngine;
use crate::error::Error;

/// Declarative descriptor for a MoFA plugin: identity, version, and declared
/// capabilities used for registration, discovery, and conflict checks.
///
/// Mirrors upstream `PluginMetadata` from `crates/mofa-kernel/src/plugin`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PluginMetadata {
    /// Stable unique plugin id (e.g. `mofa-chronovm-plugin`).
    pub id: String,
    /// Human-readable display name.
    pub name: String,
    /// Semver version string.
    pub version: String,
    /// One-paragraph description of what the plugin provides.
    pub description: String,
    /// Declared capabilities (e.g. `sandbox.create`, `hitl.freeze`).
    pub capabilities: Vec<String>,
}

impl PluginMetadata {
    /// Whether this metadata declares `capability`.
    #[must_use]
    pub fn has_capability(&self, capability: &str) -> bool {
        self.capabilities.iter().any(|c| c == capability)
    }
}

/// Lifecycle state of a MoFA plugin, mirroring upstream `PluginState` from
/// `crates/mofa-kernel/src/plugin`.
///
/// The canonical happy path is
/// `Unloaded -> Initialized -> Running -> Stopped`; `Paused` supports the
/// HITL freeze flow and `Error` records a failed transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum PluginState {
    /// Not yet initialized.
    #[default]
    Unloaded,
    /// `init()` completed; resources provisioned, not yet serving.
    Initialized,
    /// `start()` completed; serving tool calls.
    Running,
    /// HITL-paused: awaiting human approval (frozen at `$0/hr`).
    Paused,
    /// `stop()` completed; resources released.
    Stopped,
    /// A transition failed and the plugin needs attention.
    Error,
}

impl PluginState {
    /// Whether the canonical happy-path transition `self -> next` is legal.
    ///
    /// Legal transitions:
    /// - `Unloaded -> Initialized`
    /// - `Initialized -> Running`
    /// - `Running -> Paused` (HITL freeze)
    /// - `Paused -> Running` (HITL resume)
    /// - `Running -> Stopped`
    /// - `Paused -> Stopped`
    /// - `Initialized -> Stopped` (clean shutdown before ever starting)
    /// - anything -> `Error`
    /// - `Error -> Initialized` (retry after remediation)
    #[must_use]
    pub const fn can_transition_to(self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Unloaded, Self::Initialized)
                | (Self::Initialized, Self::Running)
                | (Self::Running, Self::Paused)
                | (Self::Paused, Self::Running)
                | (Self::Running, Self::Stopped)
                | (Self::Paused, Self::Stopped)
                | (Self::Initialized, Self::Stopped)
                | (_, Self::Error)
                | (Self::Error, Self::Initialized)
        )
    }

    /// Whether this state accepts tool execution (`execute`).
    #[must_use]
    pub const fn is_executing(self) -> bool {
        matches!(self, Self::Running)
    }

    /// Coarse phase label for logging / dashboards.
    #[must_use]
    pub const fn phase(self) -> &'static str {
        match self {
            Self::Unloaded => "unloaded",
            Self::Initialized => "initialized",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Stopped => "stopped",
            Self::Error => "error",
        }
    }
}

/// When the MoFA runtime should reload a plugin after a code/config change,
/// mirroring upstream `ReloadStrategy` from `crates/mofa-kernel/src/plugin`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ReloadStrategy {
    /// Reload immediately on change.
    Immediate,
    /// Coalesce changes within a debounce window, then reload once.
    Debounced(Duration),
    /// Never reload automatically; the operator triggers it.
    Manual,
    /// Reload when the runtime goes idle.
    OnIdle,
}

impl ReloadStrategy {
    /// The debounce window, if this strategy debounces.
    #[must_use]
    pub const fn debounce_window(self) -> Option<Duration> {
        match self {
            Self::Debounced(d) => Some(d),
            Self::Immediate | Self::Manual | Self::OnIdle => None,
        }
    }

    /// Whether this strategy reloads automatically at all.
    #[must_use]
    pub const fn is_automatic(self) -> bool {
        !matches!(self, Self::Manual)
    }

    /// A short human-readable label for logging.
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::Immediate => "immediate".to_string(),
            Self::Debounced(d) => format!("debounced({:?})", d),
            Self::Manual => "manual".to_string(),
            Self::OnIdle => "on_idle".to_string(),
        }
    }
}

/// Human-in-the-loop action applied to a running sandbox, mirroring upstream
/// `HitlAction` from `crates/mofa-kernel/src/plugin`.
///
/// Each variant maps directly onto a ChronoVM Edge primitive:
///
/// | `HitlAction` | ChronoVM operation | Billing |
/// |---|---|---|
/// | [`HitlAction::FreezeForApproval`] | `POST .../sleep` | `$0/hr` |
/// | [`HitlAction::ResumeAfterApproval`] | `POST .../wake` | metered |
/// | [`HitlAction::AbortAndDestroy`] | `DELETE ...` (404 idempotent) | stopped |
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HitlAction {
    /// Freeze the sandbox at `$0/hr` while awaiting human approval.
    FreezeForApproval,
    /// Resume the frozen sandbox after approval lands.
    ResumeAfterApproval,
    /// Abort the pending work and destroy the sandbox.
    AbortAndDestroy,
}

impl HitlAction {
    /// The MoFA-facing action name used by [`AgentPlugin::execute`].
    #[must_use]
    pub const fn action_name(self) -> &'static str {
        match self {
            Self::FreezeForApproval => "hitl_freeze",
            Self::ResumeAfterApproval => "hitl_resume",
            Self::AbortAndDestroy => "hitl_abort",
        }
    }

    /// Parse a MoFA-facing action name into a [`HitlAction`].
    #[must_use]
    pub fn parse_action_name(name: &str) -> Option<Self> {
        match name.trim() {
            "hitl_freeze" | "freeze" | "freeze_for_approval" => Some(Self::FreezeForApproval),
            "hitl_resume" | "resume" | "resume_after_approval" => Some(Self::ResumeAfterApproval),
            "hitl_abort" | "abort" | "abort_and_destroy" => Some(Self::AbortAndDestroy),
            _ => None,
        }
    }

    /// The ChronoVM Edge operation this action maps onto.
    #[must_use]
    pub const fn chronovm_operation(self) -> &'static str {
        match self {
            Self::FreezeForApproval => "sleep",
            Self::ResumeAfterApproval => "wake",
            Self::AbortAndDestroy => "destroy",
        }
    }

    /// Whether this action stops the billing clock to `$0/hr`.
    #[must_use]
    pub const fn freezes_to_zero_rate(self) -> bool {
        matches!(self, Self::FreezeForApproval)
    }
}

/// A tool schema entry consumable by MoFA's `ToolPluginAdapter`: the JSON
/// input schema plus HITL hints (does the action mutate state? does it need
/// approval before running?).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSchema {
    /// Tool name (e.g. `create_sandbox`).
    pub name: String,
    /// One-line human-readable description.
    pub description: String,
    /// JSON Schema for the tool's input.
    pub input_schema: Value,
    /// Whether invoking this tool mutates state.
    pub mutating: bool,
    /// Whether MoFA's HITL gate should pause for approval before invoking.
    pub requires_approval: bool,
}

/// MoFA kernel `AgentPlugin` trait, mirroring upstream from
/// `crates/mofa-kernel/src/plugin`.
///
/// Implementors expose plugin metadata and lifecycle (`init` / `start` /
/// `stop`) plus a dynamic `execute(action, params)` entrypoint for tool
/// dispatch.
#[async_trait]
pub trait AgentPlugin: Send + Sync {
    /// Static descriptor for registration and discovery.
    fn metadata(&self) -> PluginMetadata;

    /// Current lifecycle state.
    fn state(&self) -> PluginState;

    /// Provision resources (validate config, build clients). Transitions
    /// `Unloaded -> Initialized`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::State`] on an illegal transition and setup failures
    /// otherwise.
    async fn init(&self) -> Result<(), Error>;

    /// Start serving tool calls. Transitions `Initialized -> Running`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::State`] when called from an illegal state.
    async fn start(&self) -> Result<(), Error>;

    /// Stop serving and release resources. Transitions `Running|Paused|
    /// Initialized -> Stopped`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::State`] on an illegal transition, or cleanup failures.
    async fn stop(&self) -> Result<(), Error>;

    /// Dispatch a named action with JSON params.
    ///
    /// # Errors
    ///
    /// Returns [`Error::State`] when the plugin is not `Running`,
    /// [`Error::Unsupported`] for unknown actions, or action-specific errors.
    async fn execute(&self, action: &str, params: Value) -> Result<Value, Error>;
}

/// MoFA tool-plugin trait, mirroring upstream from
/// `crates/mofa-plugins/src/tool`: the seam through which MoFA registers a
/// plugin's tools with its agent runtime.
#[async_trait]
pub trait ToolPlugin: Send + Sync {
    /// Export every tool schema this plugin provides (sorted by name).
    fn tool_schemas(&self) -> Vec<ToolSchema>;

    /// Look up one tool schema by name.
    fn tool_schema(&self, name: &str) -> Option<ToolSchema>;
}

/// Combined bound object for plugins that expose both the agent lifecycle and
/// tool registration seams (like [`MofaChronoVmPlugin`]).
pub trait AgentToolPlugin: AgentPlugin + ToolPlugin {}

impl<T> AgentToolPlugin for T where T: AgentPlugin + ToolPlugin {}

/// Thin adapter binding a [`ToolPlugin`] to MoFA's `AgentPlugin` dispatch:
/// `dispatch(schema, params)` routes a schema-named tool call into
/// `AgentPlugin::execute`.
///
/// MoFA's `ToolPluginAdapter` registers tools by calling
/// [`ToolPluginAdapter::schemas`] and routes invocations through
/// [`ToolPluginAdapter::dispatch`].
pub struct ToolPluginAdapter {
    plugin: Arc<dyn AgentToolPlugin>,
}

impl ToolPluginAdapter {
    /// Wrap an [`AgentPlugin`] that also implements [`ToolPlugin`].
    #[must_use]
    pub fn new(plugin: Arc<dyn AgentToolPlugin>) -> Self {
        Self { plugin }
    }

    /// Export the tool schemas for registration (sorted by name).
    #[must_use]
    pub fn schemas(&self) -> Vec<ToolSchema> {
        let mut schemas = self.plugin.tool_schemas();
        schemas.sort_by(|a, b| a.name.cmp(&b.name));
        schemas
    }

    /// Route a tool call into `AgentPlugin::execute` using the tool name.
    ///
    /// # Errors
    ///
    /// Propagates [`AgentPlugin::execute`] errors.
    pub async fn dispatch(&self, tool_name: &str, params: Value) -> Result<Value, Error> {
        self.plugin.execute(tool_name, params).await
    }
}
fn non_empty_str(v: Option<&Value>) -> Option<&str> {
    v.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn require_str<'a>(params: &'a Value, field: &str) -> Result<&'a str, Error> {
    non_empty_str(params.get(field))
        .ok_or_else(|| Error::Invalid(format!("missing required field: {field}")))
}

fn optional_u32(params: &Value, field: &str, default: u32) -> Result<u32, Error> {
    match params.get(field) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| Error::Invalid(format!("field {field} must be a positive integer"))),
    }
}

fn optional_u64(params: &Value, field: &str) -> Result<Option<u64>, Error> {
    match params.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .filter(|&n| n > 0)
            .map(Some)
            .ok_or_else(|| Error::Invalid(format!("field {field} must be a positive integer"))),
    }
}

/// The MoFA ChronoVM plugin: a full [`AgentPlugin`] + [`ToolPlugin`]
/// implementation exposing nine sandbox lifecycle actions backed by ChronoVM
/// bare-metal AMD Zen 5 Linux 6.12 KVM microVMs, plus the HITL `$0/hr`
/// freeze/wake lifecycle.
///
/// Actions (dispatched through [`AgentPlugin::execute`] or
/// [`ToolPluginAdapter::dispatch`]):
///
/// 1. `create_sandbox` — provision a microVM under a logical name
/// 2. `exec` — run a shell command (with `cwd` & `timeout_secs`)
/// 3. `write_file` — write a file (base64 round-trip)
/// 4. `read_file` — read a file (base64 round-trip)
/// 5. `checkpoint` — Merkle CoW snapshot (~7.44 ms)
/// 6. `fork` — new VM from a checkpoint (~11.45 ms CoW fork), registered
///    under a new logical name
/// 7. `sleep` — hibernate at `$0/hr`
/// 8. `wake` — resume a hibernated VM
/// 9. `destroy` — destroy a VM (idempotent 404)
///
/// Plus the HITL entrypoint [`MofaChronoVmPlugin::hitl_transition`] and the
/// action aliases `hitl_freeze` / `hitl_resume` / `hitl_abort`.
///
/// [`stop`](AgentPlugin::stop) cleanly destroys all tracked sandboxes.
pub struct MofaChronoVmPlugin {
    engine: Arc<ChronoVmEngine>,
    state: Arc<RwLock<PluginState>>,
}

impl MofaChronoVmPlugin {
    /// The plugin id used in [`PluginMetadata`].
    pub const PLUGIN_ID: &'static str = "mofa-chronovm-plugin";

    /// Build a plugin around an explicit engine. Starts in
    /// [`PluginState::Unloaded`].
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self {
            engine: Arc::new(engine),
            state: Arc::new(RwLock::new(PluginState::Unloaded)),
        }
    }

    /// Build a plugin from an explicit API key and the default base URL.
    ///
    /// # Errors
    ///
    /// Propagates HTTP client construction errors.
    pub fn from_api_key(api_key: impl Into<String>) -> Result<Self, Error> {
        Ok(Self::new(ChronoVmEngine::from_api_key(api_key)?))
    }

    /// Build a plugin from environment variables (`CHRONOVM_API_KEY`,
    /// optional `CHRONOVM_BASE_URL`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::MissingApiKey`] when the key is unset, or propagates
    /// HTTP client construction errors.
    pub fn from_env() -> Result<Self, Error> {
        Ok(Self::new(ChronoVmEngine::from_env()?))
    }

    /// Access the underlying shared engine (for advanced use and tests).
    #[must_use]
    pub fn engine(&self) -> &Arc<ChronoVmEngine> {
        &self.engine
    }

    async fn transition(&self, next: PluginState) -> Result<(), Error> {
        let mut guard = self.state.write().await;
        if !guard.can_transition_to(next) {
            return Err(Error::State(format!(
                "cannot transition plugin from {} to {}",
                guard.phase(),
                next.phase()
            )));
        }
        debug!("plugin state {} -> {}", guard.phase(), next.phase());
        *guard = next;
        Ok(())
    }

    async fn require_running(&self) -> Result<(), Error> {
        let state = *self.state.read().await;
        if !state.is_executing() {
            return Err(Error::State(format!(
                "plugin not running (state: {})",
                state.phase()
            )));
        }
        Ok(())
    }

    /// Apply a HITL transition to a sandbox addressed by logical name (or raw
    /// sandbox id):
    ///
    /// - [`HitlAction::FreezeForApproval`] -> `sleep` (`$0/hr`), plugin state
    ///   `Running -> Paused`
    /// - [`HitlAction::ResumeAfterApproval`] -> `wake`, plugin state
    ///   `Paused -> Running`
    /// - [`HitlAction::AbortAndDestroy`] -> `destroy` (404 idempotent) and
    ///   unregister; plugin state unchanged unless `Paused`, which becomes
    ///   `Stopped` when no sandboxes remain
    ///
    /// # Errors
    ///
    /// Propagates ChronoVM and state-transition errors.
    pub async fn hitl_transition(&self, sandbox_id: &str, action: HitlAction) -> Result<Value, Error> {
        let current_state = *self.state.read().await;
        match action {
            HitlAction::FreezeForApproval => {
                if current_state != PluginState::Running {
                    return Err(Error::State(format!(
                        "plugin not running (state: {current_state:?})"
                    )));
                }
            }
            HitlAction::ResumeAfterApproval | HitlAction::AbortAndDestroy => {
                if !matches!(current_state, PluginState::Running | PluginState::Paused) {
                    return Err(Error::State(format!(
                        "plugin not running or paused (state: {current_state:?})"
                    )));
                }
            }
        }
        let sandbox_id = sandbox_id.trim();
        let resolved = self.engine.resolve_sandbox_id(sandbox_id).await;

        let result = match action {
            HitlAction::FreezeForApproval => {
                self.engine.sleep_sandbox(&resolved).await?;
                self.transition(PluginState::Paused).await?;
                json!({
                    "success": true,
                    "action": action.action_name(),
                    "sandbox_id": resolved,
                    "state": "sleeping",
                    "billing": "$0/hr"
                })
            }
            HitlAction::ResumeAfterApproval => {
                self.engine.wake_sandbox(&resolved).await?;
                if current_state == PluginState::Paused {
                    self.transition(PluginState::Running).await?;
                }
                json!({
                    "success": true,
                    "action": action.action_name(),
                    "sandbox_id": resolved,
                    "state": "running"
                })
            }
            HitlAction::AbortAndDestroy => {
                self.engine.destroy_registered_sandbox(sandbox_id).await?;
                let remaining = self.engine.tracked_sandbox_count().await;
                if remaining == 0 {
                    let current = *self.state.read().await;
                    if current == PluginState::Paused {
                        *self.state.write().await = PluginState::Stopped;
                    }
                }
                json!({
                    "success": true,
                    "action": action.action_name(),
                    "sandbox_id": resolved,
                    "destroyed": true
                })
            }
        };
        Ok(result)
    }
}

#[async_trait]
impl AgentPlugin for MofaChronoVmPlugin {
    fn metadata(&self) -> PluginMetadata {
        PluginMetadata {
            id: Self::PLUGIN_ID.to_string(),
            name: "ChronoVM MicroVM Sandbox".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            description: "Hardware-isolated Linux 6.12 KVM microVM sandboxes on ChronoVM \
                          bare-metal AMD Zen 5: create/exec/file I/O/checkpoint/fork/\
                          sleep/wake/destroy with HITL $0/hr freeze/resume"
                .to_string(),
            capabilities: vec![
                "sandbox.create".to_string(),
                "sandbox.exec".to_string(),
                "sandbox.file_io".to_string(),
                "sandbox.checkpoint".to_string(),
                "sandbox.fork".to_string(),
                "sandbox.sleep".to_string(),
                "sandbox.wake".to_string(),
                "sandbox.destroy".to_string(),
                "hitl.freeze".to_string(),
                "hitl.resume".to_string(),
                "hitl.abort".to_string(),
            ],
        }
    }

    fn state(&self) -> PluginState {
        // Cheap, non-blocking read: the guard is dropped immediately.
        match self.state.try_read() {
            Ok(guard) => *guard,
            Err(_) => PluginState::Unloaded,
        }
    }

    async fn init(&self) -> Result<(), Error> {
        if self.state() == PluginState::Initialized {
            // Idempotent re-init from Initialized is allowed.
            return Ok(());
        }
        self.transition(PluginState::Initialized).await
    }

    async fn start(&self) -> Result<(), Error> {
        self.transition(PluginState::Running).await
    }

    async fn stop(&self) -> Result<(), Error> {
        // Destroy every tracked sandbox FIRST (best effort), then finalize the
        // state transition so a cleanup failure still surfaces.
        let cleanup = self.engine.destroy_all_sandboxes().await;
        self.transition(PluginState::Stopped).await?;
        cleanup
    }

    async fn execute(&self, action: &str, params: Value) -> Result<Value, Error> {
        self.require_running().await?;
        match action.trim() {
            "create_sandbox" => {
                let name = require_str(&params, "name")?;
                let template = non_empty_str(params.get("template"))
                    .unwrap_or(DEFAULT_TEMPLATE)
                    .to_string();
                let vcpus = optional_u32(&params, "vcpus", DEFAULT_VCPUS)?;
                let mem_mib = optional_u32(&params, "mem_mib", DEFAULT_MEM_MIB)?;
                let sandbox_id = self
                    .engine
                    .create_registered_sandbox(name, &template, vcpus, mem_mib)
                    .await?;
                Ok(json!({
                    "success": true,
                    "action": "create_sandbox",
                    "name": name,
                    "sandbox_id": sandbox_id,
                    "template": template,
                    "vcpus": vcpus,
                    "mem_mib": mem_mib
                }))
            }
            "exec" => {
                let sandbox = require_str(&params, "sandbox_id")?;
                let command = require_str(&params, "command")?;
                let cwd = non_empty_str(params.get("cwd"));
                let timeout_secs = optional_u64(&params, "timeout_secs")?;
                let resolved = self.engine.resolve_sandbox_id(sandbox).await;
                let outcome = self
                    .engine
                    .exec_in(&resolved, command, cwd, timeout_secs)
                    .await?;
                Ok(json!({
                    "success": outcome.is_success(),
                    "action": "exec",
                    "sandbox_id": resolved,
                    "exit_code": outcome.exit_code,
                    "stdout": outcome.stdout,
                    "stderr": outcome.stderr
                }))
            }
            "write_file" => {
                let sandbox = require_str(&params, "sandbox_id")?;
                let path = require_str(&params, "path")?;
                let content_b64 = require_str(&params, "content_b64")?;
                let content = decode_base64_lenient(content_b64)
                    .ok_or_else(|| Error::Invalid("invalid base64 payload: content_b64".to_string()))?;
                let resolved = self.engine.resolve_sandbox_id(sandbox).await;
                let bytes_written = content.len();
                self.engine
                    .write_file_bytes(&resolved, path, &content, None)
                    .await?;
                Ok(json!({
                    "success": true,
                    "action": "write_file",
                    "sandbox_id": resolved,
                    "path": path,
                    "bytes_written": bytes_written
                }))
            }
            "read_file" => {
                let sandbox = require_str(&params, "sandbox_id")?;
                let path = require_str(&params, "path")?;
                let resolved = self.engine.resolve_sandbox_id(sandbox).await;
                let content = self.engine.read_file_bytes(&resolved, path, None).await?;
                let bytes_read = content.len();
                Ok(json!({
                    "success": true,
                    "action": "read_file",
                    "sandbox_id": resolved,
                    "path": path,
                    "content_b64": encode_base64(&content),
                    "bytes_read": bytes_read
                }))
            }
            "checkpoint" => {
                let sandbox = require_str(&params, "sandbox_id")?;
                let resolved = self.engine.resolve_sandbox_id(sandbox).await;
                let ckpt_id = self.engine.checkpoint_sandbox(&resolved).await?;
                Ok(json!({
                    "success": true,
                    "action": "checkpoint",
                    "sandbox_id": resolved,
                    "ckpt_id": ckpt_id
                }))
            }
            "fork" => {
                let ckpt_id = require_str(&params, "ckpt_id")?;
                let name = non_empty_str(params.get("name")).unwrap_or(ckpt_id).to_string();
                let vcpus = optional_u32(&params, "vcpus", DEFAULT_VCPUS)?;
                let mem_mib = optional_u32(&params, "mem_mib", DEFAULT_MEM_MIB)?;
                let sandbox_id = self
                    .engine
                    .fork_registered_sandbox(&name, ckpt_id, vcpus, mem_mib)
                    .await?;
                Ok(json!({
                    "success": true,
                    "action": "fork",
                    "ckpt_id": ckpt_id,
                    "name": name,
                    "sandbox_id": sandbox_id,
                    "vcpus": vcpus,
                    "mem_mib": mem_mib
                }))
            }
            "sleep" => {
                let sandbox = require_str(&params, "sandbox_id")?;
                let resolved = self.engine.resolve_sandbox_id(sandbox).await;
                self.engine.sleep_sandbox(&resolved).await?;
                Ok(json!({
                    "success": true,
                    "action": "sleep",
                    "sandbox_id": resolved,
                    "state": "sleeping",
                    "billing": "$0/hr"
                }))
            }
            "wake" => {
                let sandbox = require_str(&params, "sandbox_id")?;
                let resolved = self.engine.resolve_sandbox_id(sandbox).await;
                self.engine.wake_sandbox(&resolved).await?;
                Ok(json!({
                    "success": true,
                    "action": "wake",
                    "sandbox_id": resolved,
                    "state": "running"
                }))
            }
            "destroy" => {
                let sandbox = require_str(&params, "sandbox_id")?;
                let resolved = self.engine.resolve_sandbox_id(sandbox).await;
                self.engine.destroy_registered_sandbox(sandbox).await?;
                Ok(json!({
                    "success": true,
                    "action": "destroy",
                    "sandbox_id": resolved,
                    "destroyed": true
                }))
            }
            other => {
                if let Some(hitl) = HitlAction::parse_action_name(other) {
                    let sandbox = require_str(&params, "sandbox_id")?;
                    return self.hitl_transition(sandbox, hitl).await;
                }
                Err(Error::Unsupported(format!(
                    "unknown action: {other} (expected one of: create_sandbox, exec, \
                     write_file, read_file, checkpoint, fork, sleep, wake, destroy, \
                     hitl_freeze, hitl_resume, hitl_abort)"
                )))
            }
        }
    }
}

#[async_trait]
impl ToolPlugin for MofaChronoVmPlugin {
    fn tool_schemas(&self) -> Vec<ToolSchema> {
        let mut schemas = vec![
            ToolSchema {
                name: "create_sandbox".to_string(),
                description: "Provision a new ChronoVM bare-metal AMD Zen 5 Linux 6.12 KVM \
                              microVM registered under the provided logical name. A \
                              /workspace directory is created and verified."
                    .to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "name": { "type": "string", "description": "Logical name to register the VM under (required)" },
                        "template": { "type": "string", "description": "Sandbox template id (default: coding-agent)" },
                        "vcpus": { "type": "integer", "description": "vCPU count (default: 2)" },
                        "mem_mib": { "type": "integer", "description": "Memory in MiB (default: 2048)" }
                    },
                    "required": ["name"]
                }),
                mutating: true,
                requires_approval: true,
            },
            ToolSchema {
                name: "exec".to_string(),
                description: "Run a shell command inside a ChronoVM microVM with optional cwd \
                              and wall-clock timeout. Accepts logical names from \
                              create_sandbox or fork."
                    .to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "sandbox_id": { "type": "string", "description": "Sandbox name or id (required)" },
                        "command": { "type": "string", "description": "Shell command to run (required)" },
                        "cwd": { "type": "string", "description": "Working directory" },
                        "timeout_secs": { "type": "integer", "description": "Wall-clock timeout in seconds" }
                    },
                    "required": ["sandbox_id", "command"]
                }),
                mutating: true,
                requires_approval: true,
            },
            ToolSchema {
                name: "write_file".to_string(),
                description: "Write a file inside a ChronoVM microVM from a base64 payload. \
                              Parent directories are created automatically."
                    .to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "sandbox_id": { "type": "string", "description": "Sandbox name or id (required)" },
                        "path": { "type": "string", "description": "Absolute file path inside the VM (required)" },
                        "content_b64": { "type": "string", "description": "Base64-encoded file content (required)" }
                    },
                    "required": ["sandbox_id", "path", "content_b64"]
                }),
                mutating: true,
                requires_approval: true,
            },
            ToolSchema {
                name: "read_file".to_string(),
                description: "Read a file from a ChronoVM microVM and return its content as base64."
                    .to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "sandbox_id": { "type": "string", "description": "Sandbox name or id (required)" },
                        "path": { "type": "string", "description": "Absolute file path inside the VM (required)" }
                    },
                    "required": ["sandbox_id", "path"]
                }),
                mutating: false,
                requires_approval: false,
            },
            ToolSchema {
                name: "checkpoint".to_string(),
                description: "Take a Merkle CoW checkpoint of a ChronoVM microVM (~7.44 ms). \
                              Pass the checkpoint id to fork."
                    .to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "sandbox_id": { "type": "string", "description": "Sandbox name or id to checkpoint (required)" }
                    },
                    "required": ["sandbox_id"]
                }),
                mutating: false,
                requires_approval: false,
            },
            ToolSchema {
                name: "fork".to_string(),
                description: "Fork a new ChronoVM microVM from a checkpoint (~11.45 ms CoW \
                              fork). The forked VM is registered under a new logical name."
                    .to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "ckpt_id": { "type": "string", "description": "Checkpoint id to fork from (required)" },
                        "name": { "type": "string", "description": "Logical name for the forked VM (default: ckpt_id)" },
                        "vcpus": { "type": "integer", "description": "vCPU count (default: 2)" },
                        "mem_mib": { "type": "integer", "description": "Memory in MiB (default: 2048)" }
                    },
                    "required": ["ckpt_id"]
                }),
                mutating: true,
                requires_approval: true,
            },
            ToolSchema {
                name: "sleep".to_string(),
                description: "Hibernate a ChronoVM microVM at $0/hr. Memory and disk state are \
                              preserved; resume with wake."
                    .to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "sandbox_id": { "type": "string", "description": "Sandbox name or id to sleep (required)" }
                    },
                    "required": ["sandbox_id"]
                }),
                mutating: true,
                requires_approval: true,
            },
            ToolSchema {
                name: "wake".to_string(),
                description: "Wake a hibernated ChronoVM microVM, restoring all prior memory \
                              and disk state."
                    .to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "sandbox_id": { "type": "string", "description": "Sandbox name or id to wake (required)" }
                    },
                    "required": ["sandbox_id"]
                }),
                mutating: true,
                requires_approval: true,
            },
            ToolSchema {
                name: "destroy".to_string(),
                description: "Destroy a ChronoVM microVM. Idempotent: destroying an \
                              already-destroyed sandbox (404) is treated as success."
                    .to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "sandbox_id": { "type": "string", "description": "Sandbox name or id to destroy (required)" }
                    },
                    "required": ["sandbox_id"]
                }),
                mutating: true,
                requires_approval: true,
            },
        ];
        schemas.sort_by(|a, b| a.name.cmp(&b.name));
        schemas
    }

    fn tool_schema(&self, name: &str) -> Option<ToolSchema> {
        self.tool_schemas().into_iter().find(|s| s.name == name)
    }
}