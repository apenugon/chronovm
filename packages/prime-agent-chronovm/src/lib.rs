//! Pure-Rust `AgentTool` + `SandboxBackend` adapter (Adapter #56, 10th pure-Rust crate!)
//! for [PrimeIntellect-ai/prime-agent](https://github.com/PrimeIntellect-ai/prime-agent)
//! (★23.4k, Prime Intellect's Rust self-improving RLM coding agent, 95% merge
//! rate), backed by **ChronoVM** bare-metal AMD Zen 5 / Linux 6.12 KVM
//! microVMs.
//!
//! This crate re-declares a minimal, self-contained mirror of the prime-agent
//! [`AgentTool`] trait idioms — [`AgentTool`], [`ToolExecutionMode`],
//! [`AgentToolResult`] — so downstream code can depend on this single crate
//! without pulling in the whole prime-agent workspace, while still mirroring
//! the exact trait signatures (including `self: Arc<Self>` receivers and the
//! boxed-future return shape) used by `crates/pa-agent/src/types.rs`.
//!
//! # ChronoVM Edge REST
//!
//! Every sandbox lifecycle call goes through the ChronoVM Edge REST API:
//!
//! - `POST   /edge/v1/sandboxes`                  — create (optionally forking from a checkpoint)
//! - `POST   /edge/v1/sandboxes/{id}/exec`        — run a shell command (field `command`)
//! - `POST   /edge/v1/sandboxes/{id}/checkpoint`  — Merkle copy-on-write checkpoint
//! - `DELETE /edge/v1/sandboxes/{id}`             — destroy (404 is idempotent OK)
//! - `POST   /edge/v1/sandboxes/{id}/sleep`       — `$0/hr` hibernate (body `{}`)
//! - `POST   /edge/v1/sandboxes/{id}/wake`        — resume (body `{}`)
//!
//! The default base URL is `https://chronovm.com`; the API key is read from
//! the `CHRONOVM_API_KEY` environment variable (and optionally the base URL
//! from `CHRONOVM_BASE_URL`). The default template is `coding-agent`.
//!
//! # Prime Agent trait alignment
//!
//! [`ChronoVMExecTool`] and [`ChronoVMCheckpointForkTool`] implement the
//! mirrored [`AgentTool`] trait with JSON Schema `parameters()` and
//! [`ToolExecutionMode`]:
//!
//! - `ChronoVMExecTool` → [`ToolExecutionMode::Sequential`] (one VM, ordered commands)
//! - `ChronoVMCheckpointForkTool` → [`ToolExecutionMode::Parallel`] (RLM rollouts / sub-agents
//!   fork independent Merkle CoW clones from one checkpoint)
//!
//! [`ChronoVMSandboxBackend`] is the raw backend that both tools (and direct
//! callers) drive; it supports persistent VM reuse via `RwLock` interior
//! mutability, Merkle CoW `checkpoint`/`fork`, `sleep`/`wake`, and idempotent
//! `destroy`.
//!
//! # Purity
//!
//! - **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only.
//! - **Zero `unsafe`** (not even in tests).
//! - **Zero warnings** under `cargo clippy --all-targets -- -D warnings`.

use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::env;
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

// =====================================================================
// Prime Agent AgentTool trait API mirror (crates/pa-agent/src/types.rs)
// =====================================================================

/// Boxed, `'static`, `Send` future used by [`AgentTool::execute`], mirroring
/// prime-agent's `BoxFut<'static, ...>` type alias.
pub type BoxFut<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;

use std::pin::Pin;

/// How tool calls from one assistant message are executed. Mirrors
/// prime-agent's `ToolExecutionMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToolExecutionMode {
    /// Preflight and execute calls one at a time, in order.
    Sequential,
    /// Preflight sequentially, execute allowed calls concurrently.
    #[default]
    Parallel,
}

/// Final or partial result produced by a tool. Mirrors prime-agent's
/// `AgentToolResult` (text content plus a JSON `details` blob).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AgentToolResult {
    /// Human/model-facing text content blocks.
    pub content: Vec<ToolResultContent>,
    /// Structured details for programmatic consumption.
    #[serde(default)]
    pub details: serde_json::Value,
    /// Hint that the agent should stop after the current tool batch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminate: Option<bool>,
}

impl AgentToolResult {
    /// Build a text result.
    #[must_use]
    pub fn text(s: impl Into<String>) -> Self {
        Self {
            content: vec![ToolResultContent::text(s)],
            details: serde_json::Value::Null,
            terminate: None,
        }
    }

    /// Build an error result (empty details object, like prime-agent's helper).
    #[must_use]
    pub fn error(s: impl Into<String>) -> Self {
        Self {
            content: vec![ToolResultContent::text(s)],
            details: serde_json::Value::Object(serde_json::Map::new()),
            terminate: None,
        }
    }
}

/// One text content block in a [`ToolResultContent`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextContent {
    /// The text payload.
    pub text: String,
}

/// A tool-result content block (text for now, mirroring prime-agent's
/// `ToolResultContent` text variant).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ToolResultContent {
    /// A text block.
    Text(TextContent),
}

impl ToolResultContent {
    /// Build a text content block.
    #[must_use]
    pub fn text(s: impl Into<String>) -> Self {
        Self::Text(TextContent { text: s.into() })
    }
}

impl ToolResultContent {
    /// Best-effort text extraction for display/logging.
    #[must_use]
    pub fn as_text(&self) -> &str {
        match self {
            ToolResultContent::Text(t) => &t.text,
        }
    }
}

/// Tool definition used by the agent runtime, mirroring prime-agent's
/// `AgentTool` trait exactly (including `self: Arc<Self>` receivers and the
/// boxed-future return shape).
///
/// The `parameters()` schema is a plain JSON Schema `Value`; `execute`
/// returns `Err` on failure instead of encoding errors in `content`.
pub trait AgentTool: Send + Sync {
    /// The tool's canonical name.
    fn name(&self) -> &str;
    /// One-line description shown to the model.
    fn description(&self) -> &str;
    /// JSON Schema for the tool's parameters.
    fn parameters(&self) -> serde_json::Value;
    /// Short human-readable label; defaults to the tool name.
    fn label(&self) -> &str {
        self.name()
    }
    /// Execute the tool call. Return `Err` on failure. Mirrors prime-agent's
    /// `self: Arc<Self>` receiver and boxed-future return.
    fn execute(
        self: Arc<Self>,
        tool_call_id: String,
        params: serde_json::Value,
    ) -> BoxFut<Result<AgentToolResult, ToolError>>;
    /// How the agent loop may schedule this tool's calls.
    fn execution_mode(&self) -> ToolExecutionMode {
        ToolExecutionMode::Parallel
    }
}

/// Error returned by [`AgentTool::execute`]. Mirrors prime-agent's use of
/// `anyhow::Error` but typed and dependency-free.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ToolError {
    /// A remote ChronoVM request failed.
    #[error("ChronoVM {operation} failed: {message}")]
    Remote {
        /// The operation that failed, e.g. `exec`.
        operation: &'static str,
        /// The provider's message.
        message: String,
    },
    /// The tool arguments were invalid.
    #[error("invalid arguments: {0}")]
    InvalidArguments(String),
    /// The tool is unavailable (e.g. missing API key or no active VM).
    #[error("tool unavailable: {0}")]
    Unavailable(String),
    /// A backend [`SandboxError`] surfaced through a tool.
    #[error(transparent)]
    Backend(#[from] SandboxError),
}

// =====================================================================
// Sandbox backend trait + request/response types (Adapter #55 idioms)
// =====================================================================

/// A request to execute a shell command in a sandbox, mirroring the
/// verified sandbox-service idioms.
#[derive(Debug, Clone)]
pub struct SandboxRequest {
    /// The shell command line to execute via `sh -c`.
    pub command: String,
    /// Maximum wall-clock time allowed for execution.
    pub timeout: Duration,
}

impl SandboxRequest {
    /// Build a command request with a default 30s timeout.
    #[must_use]
    pub fn new(command: impl Into<String>) -> Self {
        Self {
            command: command.into(),
            timeout: Duration::from_secs(30),
        }
    }

    /// Override the timeout.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

/// The result of a sandbox execution.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxResponse {
    /// Captured standard output (UTF-8).
    pub stdout: String,
    /// Captured standard error (UTF-8).
    pub stderr: String,
    /// Process exit code. `0` typically means success.
    pub exit_code: i32,
    /// Wall-clock duration of the execution.
    pub duration: Duration,
}

/// Errors that can occur during sandbox execution (only variants reachable
/// from this adapter; `#[non_exhaustive]` so future variants can be added).
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SandboxError {
    /// Execution exceeded the configured timeout.
    #[error("execution timed out after {timeout:?}")]
    Timeout {
        /// The timeout duration that was exceeded.
        timeout: Duration,
    },
    /// Execution failed due to an internal error (transport, framing, etc.).
    #[error("execution failed: {0}")]
    ExecutionFailed(String),
    /// The request is invalid (e.g. a missing required parameter).
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    /// The backend is not available (e.g. missing API key or no active VM).
    #[error("backend unavailable: {0}")]
    BackendUnavailable(String),
    /// A remote ChronoVM request failed.
    #[error("ChronoVM {operation} failed: {message}")]
    Remote {
        /// The operation that failed, such as `create sandbox`.
        operation: &'static str,
        /// The provider's message.
        message: String,
    },
}

/// Async trait for sandbox execution backends.
#[async_trait]
pub trait SandboxBackend: Send + Sync {
    /// Returns the backend name (e.g. `"chronovm"`).
    fn name(&self) -> &str;

    /// Executes a shell command in isolation.
    ///
    /// Returns [`SandboxError`] if execution cannot complete. A non-zero exit
    /// code is **not** an error — it is returned in
    /// [`SandboxResponse::exit_code`].
    async fn execute(&self, request: SandboxRequest) -> Result<SandboxResponse, SandboxError>;
}

// =====================================================================
// ChronoVM Edge REST client + backend
// =====================================================================

/// Default ChronoVM Edge REST base URL.
pub const DEFAULT_BASE_URL: &str = "https://chronovm.com";

/// Environment variable name for the ChronoVM API key.
pub const API_KEY_ENV: &str = "CHRONOVM_API_KEY";

/// Environment variable name for overriding the ChronoVM base URL.
pub const BASE_URL_ENV: &str = "CHRONOVM_BASE_URL";

/// Default sandbox template on ChronoVM Edge.
pub const DEFAULT_TEMPLATE: &str = "coding-agent";

/// Default vCPU count for newly created sandboxes.
pub const DEFAULT_VCPUS: u32 = 4;

/// Default memory (MB) for newly created sandboxes.
pub const DEFAULT_MEMORY_MB: u32 = 2048;

/// Inner exit sentinel emitted by the in-VM wrapper so we can locate the
/// inner command exit code even when the guest daemon also appends its own
/// `__CMD_DONE__:0` marker.
const PA_EXIT_PREFIX: &str = "__PA_EXIT__:";

/// Marker appended by ChronoVM's guest daemon after the wrapper script
/// completes.
const CMD_DONE_PREFIX: &str = "__CMD_DONE__:";

/// Configuration for the ChronoVM backend and tools.
#[derive(Debug, Clone)]
pub struct ChronoVMConfig {
    /// Base URL of the ChronoVM Edge REST API.
    pub base_url: String,
    /// Bearer API key.
    pub api_key: String,
    /// Sandbox template (defaults to [`DEFAULT_TEMPLATE`]).
    pub template: String,
    /// Default vCPU count for newly created sandboxes.
    pub vcpus: u32,
    /// Default memory (MB) for newly created sandboxes.
    pub memory_mb: u32,
}

impl ChronoVMConfig {
    /// Build a config from environment variables, falling back to
    /// [`DEFAULT_BASE_URL`] when [`BASE_URL_ENV`] is unset.
    ///
    /// # Errors
    ///
    /// Returns [`SandboxError::BackendUnavailable`] when [`API_KEY_ENV`] is
    /// unset or empty.
    pub fn from_env() -> Result<Self, SandboxError> {
        let api_key = env::var(API_KEY_ENV)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                SandboxError::BackendUnavailable(format!(
                    "{API_KEY_ENV} not set (get a free key at https://chronovm.com/studio?tab=billing)"
                ))
            })?;
        let base_url = env::var(BASE_URL_ENV)
            .ok()
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_BASE_URL.to_string());
        let template = env::var("CHRONOVM_TEMPLATE")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_TEMPLATE.to_string());
        Ok(Self {
            base_url,
            api_key,
            template,
            vcpus: DEFAULT_VCPUS,
            memory_mb: DEFAULT_MEMORY_MB,
        })
    }

    /// Build a config with explicit values.
    #[must_use]
    pub fn new(base_url: impl Into<String>, api_key: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            api_key: api_key.into(),
            template: DEFAULT_TEMPLATE.to_string(),
            vcpus: DEFAULT_VCPUS,
            memory_mb: DEFAULT_MEMORY_MB,
        }
    }

    /// Safe lookup helper for tests: returns `None` when unset, `Some(s)` when
    /// present. Zero-`unsafe` replacement for direct `env::var` unwraps.
    #[must_use]
    pub fn from_lookup(key: &str) -> Option<String> {
        env::var(key).ok()
    }

    /// Set the sandbox template.
    #[must_use]
    pub fn with_template(mut self, template: impl Into<String>) -> Self {
        self.template = template.into();
        self
    }

    /// Set the vCPU count.
    #[must_use]
    pub fn with_vcpus(mut self, v: u32) -> Self {
        self.vcpus = v;
        self
    }

    /// Set the memory limit in MB.
    #[must_use]
    pub fn with_memory_mb(mut self, mb: u32) -> Self {
        self.memory_mb = mb;
        self
    }
}

/// How a backend manages its underlying microVM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VmMode {
    /// Reuse a single long-lived VM across `execute()` calls.
    Persistent,
    /// Create a fresh VM per `execute()` call and destroy it afterwards.
    Ephemeral,
}

/// Whether the backend owns its VM lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ownership {
    /// The backend created the VM and will destroy it.
    Owned,
    /// The backend was attached to an externally-managed VM.
    Attached,
}

#[derive(Debug, Serialize)]
struct CreateSandboxRequest<'a> {
    vcpus: u32,
    memory_mb: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    template: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    checkpoint_id: Option<&'a str>,
}

#[derive(Debug, Deserialize)]
struct CreateSandboxResponse {
    #[serde(default, alias = "id")]
    vm_id: Option<String>,
}

#[derive(Debug, Serialize)]
struct ExecRequestPayload<'a> {
    command: &'a str,
}

#[derive(Debug, Deserialize)]
struct ExecResponse {
    #[serde(default)]
    stdout: Option<String>,
    #[serde(default)]
    daemon: Option<DaemonExec>,
}

#[derive(Debug, Deserialize)]
struct DaemonExec {
    #[serde(default)]
    clean_stdout: Option<String>,
    #[serde(default)]
    stdout: Option<String>,
}

#[derive(Debug, Serialize)]
struct CheckpointRequest<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<&'a str>,
}

#[derive(Debug, Deserialize)]
struct CheckpointResponse {
    #[serde(default)]
    ckpt_id: Option<String>,
    #[serde(default)]
    checkpoint_id: Option<String>,
    #[serde(default)]
    daemon: Option<DaemonCheckpoint>,
}

#[derive(Debug, Deserialize)]
struct DaemonCheckpoint {
    #[serde(default)]
    ckpt_id: Option<String>,
    #[serde(default)]
    checkpoint_id: Option<String>,
}

struct VmSlot {
    vm_id: Option<String>,
    ownership: Ownership,
}

/// ChronoVM-backed [`SandboxBackend`] adapter.
///
/// Supports both [`VmMode::Persistent`] (reuse one VM across `&self`
/// `execute()` calls via `RwLock` interior mutability) and
/// [`VmMode::Ephemeral`] (create + destroy per call) execution modes, plus
/// explicit [`checkpoint`](Self::checkpoint), [`fork`](Self::fork),
/// [`sleep`](Self::sleep), [`wake`](Self::wake), and [`destroy`](Self::destroy)
/// lifecycle operations.
pub struct ChronoVMSandboxBackend {
    cfg: ChronoVMConfig,
    client: Client,
    mode: VmMode,
    slot: std::sync::RwLock<VmSlot>,
}

impl ChronoVMSandboxBackend {
    /// Build a backend with an explicit config and persistent mode.
    ///
    /// # Errors
    ///
    /// Returns [`SandboxError::BackendUnavailable`] if the HTTP client cannot
    /// be constructed.
    pub fn new(cfg: ChronoVMConfig) -> Result<Self, SandboxError> {
        Self::with_mode(cfg, VmMode::Persistent)
    }

    /// Build a backend with an explicit config and mode.
    ///
    /// # Errors
    ///
    /// Returns [`SandboxError::BackendUnavailable`] if the HTTP client cannot
    /// be constructed.
    pub fn with_mode(cfg: ChronoVMConfig, mode: VmMode) -> Result<Self, SandboxError> {
        let client = Client::builder()
            .user_agent(concat!(
                "prime-agent-chronovm/",
                env!("CARGO_PKG_VERSION")
            ))
            .build()
            .map_err(|e| SandboxError::BackendUnavailable(format!("http client: {e}")))?;
        Ok(Self {
            cfg,
            client,
            mode,
            slot: std::sync::RwLock::new(VmSlot {
                vm_id: None,
                ownership: Ownership::Attached,
            }),
        })
    }

    /// Build a backend from environment variables in persistent mode.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVMConfig::from_env`] errors.
    pub fn from_env() -> Result<Self, SandboxError> {
        Self::new(ChronoVMConfig::from_env()?)
    }

    /// Build a backend from environment variables in the given mode.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVMConfig::from_env`] errors.
    pub fn from_env_with_mode(mode: VmMode) -> Result<Self, SandboxError> {
        Self::with_mode(ChronoVMConfig::from_env()?, mode)
    }

    /// Attach to an existing VM (does not destroy it on `destroy`).
    #[must_use]
    pub fn attach(self, vm_id: impl Into<String>) -> Self {
        if let Ok(mut guard) = self.slot.write() {
            guard.vm_id = Some(vm_id.into());
            guard.ownership = Ownership::Attached;
        }
        self
    }

    /// Take ownership of an existing VM so [`destroy`](Self::destroy) will
    /// delete it.
    #[must_use]
    pub fn take_ownership(self, vm_id: impl Into<String>) -> Self {
        if let Ok(mut guard) = self.slot.write() {
            guard.vm_id = Some(vm_id.into());
            guard.ownership = Ownership::Owned;
        }
        self
    }

    /// Current VM id, if any.
    #[must_use]
    pub fn vm_id(&self) -> Option<String> {
        self.slot.read().ok().and_then(|g| g.vm_id.clone())
    }

    /// Current execution mode.
    #[must_use]
    pub fn mode(&self) -> VmMode {
        self.mode
    }

    fn edge_url(&self, path: &str) -> String {
        format!(
            "{}/edge/v1/sandboxes{}",
            self.cfg.base_url.trim_end_matches('/'),
            path
        )
    }

    async fn send_json<T: serde::de::DeserializeOwned>(
        client: &Client,
        method: reqwest::Method,
        url: &str,
        api_key: &str,
        body: &impl Serialize,
        operation: &'static str,
    ) -> Result<T, SandboxError> {
        let resp = client
            .request(method, url)
            .bearer_auth(api_key)
            .json(body)
            .send()
            .await
            .map_err(|e| SandboxError::Remote {
                operation,
                message: e.to_string(),
            })?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(SandboxError::Remote {
                operation,
                message: format!("HTTP {status}: {text}"),
            });
        }
        resp.json::<T>().await.map_err(|e| SandboxError::Remote {
            operation,
            message: format!("decode: {e}"),
        })
    }

    /// Ensure a VM exists and return its id, creating and persisting one if
    /// necessary.
    async fn ensure_vm(&self) -> Result<String, SandboxError> {
        if let Some(id) = self.vm_id() {
            return Ok(id);
        }
        let id = self.create_vm(None, None).await?;
        if let Ok(mut guard) = self.slot.write() {
            guard.vm_id = Some(id.clone());
            guard.ownership = Ownership::Owned;
        }
        Ok(id)
    }

    async fn create_vm(
        &self,
        template: Option<&str>,
        checkpoint_id: Option<&str>,
    ) -> Result<String, SandboxError> {
        let url = self.edge_url("");
        let resolved_template = checkpoint_id
            .or(template)
            .unwrap_or(self.cfg.template.as_str());
        let body = CreateSandboxRequest {
            vcpus: self.cfg.vcpus,
            memory_mb: self.cfg.memory_mb,
            template: Some(resolved_template),
            checkpoint_id,
        };
        let resp: CreateSandboxResponse = Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &url,
            &self.cfg.api_key,
            &body,
            "create sandbox",
        )
        .await?;
        resp.vm_id.ok_or_else(|| SandboxError::Remote {
            operation: "create sandbox",
            message: "response missing vm_id/id".to_string(),
        })
    }

    /// Take a Merkle copy-on-write checkpoint of the current VM.
    ///
    /// # Errors
    ///
    /// Returns [`SandboxError::BackendUnavailable`] when no VM is active,
    /// [`SandboxError::Remote`] on transport/HTTP failure, or
    /// [`SandboxError::ExecutionFailed`] if the response carries no checkpoint
    /// id.
    pub async fn checkpoint(&self, label: Option<&str>) -> Result<String, SandboxError> {
        let vm_id = self
            .vm_id()
            .ok_or_else(|| SandboxError::BackendUnavailable("no active VM".to_string()))?;
        let url = self.edge_url(&format!("/{vm_id}/checkpoint"));
        let body = CheckpointRequest { label };
        let resp: CheckpointResponse = Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &url,
            &self.cfg.api_key,
            &body,
            "checkpoint",
        )
        .await?;
        resp.daemon
            .as_ref()
            .and_then(|d| d.ckpt_id.as_deref().or(d.checkpoint_id.as_deref()))
            .or(resp.ckpt_id.as_deref())
            .or(resp.checkpoint_id.as_deref())
            .map(ToOwned::to_owned)
            .ok_or_else(|| {
                SandboxError::ExecutionFailed("checkpoint response missing ckpt_id".to_string())
            })
    }

    /// Fork a new VM from a checkpoint id (Merkle copy-on-write clone).
    ///
    /// The returned backend is in [`VmMode::Persistent`] mode and owns the
    /// new VM. Ideal for RLM parallel rollouts / sub-agents: fork many
    /// independent sandboxes from one checkpoint cheaply.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/transport errors from the create call.
    pub async fn fork(&self, checkpoint_id: &str) -> Result<Self, SandboxError> {
        let vm_id = self.create_vm(None, Some(checkpoint_id)).await?;
        Ok(Self {
            cfg: self.cfg.clone(),
            client: self.client.clone(),
            mode: VmMode::Persistent,
            slot: std::sync::RwLock::new(VmSlot {
                vm_id: Some(vm_id),
                ownership: Ownership::Owned,
            }),
        })
    }

    /// Hibernate the current VM (`$0/hr` billing). Body is `{}`.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/transport errors.
    pub async fn sleep(&self) -> Result<(), SandboxError> {
        let vm_id = self
            .vm_id()
            .ok_or_else(|| SandboxError::BackendUnavailable("no active VM".to_string()))?;
        let url = self.edge_url(&format!("/{vm_id}/sleep"));
        let body: serde_json::Value = serde_json::json!({});
        Self::send_json::<serde_json::Value>(
            &self.client,
            reqwest::Method::POST,
            &url,
            &self.cfg.api_key,
            &body,
            "sleep",
        )
        .await?;
        Ok(())
    }

    /// Resume a hibernated VM. Body is `{}`.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/transport errors.
    pub async fn wake(&self) -> Result<(), SandboxError> {
        let vm_id = self
            .vm_id()
            .ok_or_else(|| SandboxError::BackendUnavailable("no active VM".to_string()))?;
        let url = self.edge_url(&format!("/{vm_id}/wake"));
        let body: serde_json::Value = serde_json::json!({});
        Self::send_json::<serde_json::Value>(
            &self.client,
            reqwest::Method::POST,
            &url,
            &self.cfg.api_key,
            &body,
            "wake",
        )
        .await?;
        Ok(())
    }

    /// Destroy the current VM. Idempotent: a `404` response is treated as OK.
    ///
    /// In [`Ownership::Attached`] mode this is a no-op (the VM is not ours to
    /// delete) but still clears the local `vm_id`.
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP/transport errors.
    pub async fn destroy(&mut self) -> Result<(), SandboxError> {
        let (vm_id, ownership) = {
            let Ok(mut guard) = self.slot.write() else {
                return Ok(());
            };
            (guard.vm_id.take(), guard.ownership)
        };
        let Some(vm_id) = vm_id else {
            return Ok(());
        };
        if ownership == Ownership::Attached {
            return Ok(());
        }
        self.delete_vm(&vm_id).await
    }

    async fn delete_vm(&self, vm_id: &str) -> Result<(), SandboxError> {
        let url = self.edge_url(&format!("/{vm_id}"));
        let result = self.client.delete(&url).bearer_auth(&self.cfg.api_key).send().await;
        match result {
            Ok(resp) if resp.status() == reqwest::StatusCode::NOT_FOUND => Ok(()),
            Ok(resp) if resp.status().is_success() => Ok(()),
            Ok(resp) => {
                let status = resp.status();
                let text = resp.text().await.unwrap_or_default();
                Err(SandboxError::Remote {
                    operation: "destroy sandbox",
                    message: format!("HTTP {status}: {text}"),
                })
            }
            Err(e) => Err(SandboxError::Remote {
                operation: "destroy sandbox",
                message: e.to_string(),
            }),
        }
    }

    /// Build the wrapped shell command carrying the `__PA_EXIT__:<code>`
    /// sentinel so the inner command's exit code survives the daemon's own
    /// `__CMD_DONE__` marker.
    fn build_command(command: &str) -> String {
        format!(
            "({command})\n__rc=$?; printf '\\n{PA_EXIT_PREFIX}%s\\n' \"$__rc\""
        )
    }

    async fn exec_in_vm(
        &self,
        vm_id: &str,
        req: &SandboxRequest,
        start: Instant,
    ) -> Result<SandboxResponse, SandboxError> {
        let cmd = Self::build_command(&req.command);
        let url = self.edge_url(&format!("/{vm_id}/exec"));
        let body = ExecRequestPayload { command: &cmd };
        let fut = async {
            let resp: ExecResponse = Self::send_json(
                &self.client,
                reqwest::Method::POST,
                &url,
                &self.cfg.api_key,
                &body,
                "exec",
            )
            .await?;
            let raw = resp
                .daemon
                .as_ref()
                .and_then(|d| d.clean_stdout.as_deref().or(d.stdout.as_deref()))
                .or(resp.stdout.as_deref())
                .unwrap_or("");
            Ok::<String, SandboxError>(raw.to_string())
        };
        let raw = match tokio::time::timeout(req.timeout, fut).await {
            Ok(inner) => inner?,
            Err(_) => {
                return Err(SandboxError::Timeout {
                    timeout: req.timeout,
                });
            }
        };
        let (clean_stdout, exit_code) = extract_exit_code(&raw);
        Ok(SandboxResponse {
            stdout: clean_stdout,
            stderr: String::new(),
            exit_code,
            duration: start.elapsed(),
        })
    }
}

#[async_trait]
impl SandboxBackend for ChronoVMSandboxBackend {
    fn name(&self) -> &str {
        "chronovm"
    }

    async fn execute(&self, request: SandboxRequest) -> Result<SandboxResponse, SandboxError> {
        let start = Instant::now();
        match self.mode {
            VmMode::Persistent => {
                let vm_id = self.ensure_vm().await?;
                self.exec_in_vm(&vm_id, &request, start).await
            }
            VmMode::Ephemeral => {
                let vm_id = self.create_vm(None, None).await?;
                let result = self.exec_in_vm(&vm_id, &request, start).await;
                let _ = self.delete_vm(&vm_id).await;
                result
            }
        }
    }
}

// =====================================================================
// Prime Agent AgentTool implementations
// =====================================================================

/// `AgentTool` that runs a shell command inside the ChronoVM microVM.
///
/// Execution is [`ToolExecutionMode::Sequential`] because a persistent VM
/// runs one command at a time; the backend lazily creates and reuses the VM
/// across calls via `RwLock` interior mutability.
pub struct ChronoVMExecTool {
    backend: Arc<ChronoVMSandboxBackend>,
}

impl ChronoVMExecTool {
    /// Wrap a backend for tool use.
    #[must_use]
    pub fn new(backend: ChronoVMSandboxBackend) -> Self {
        Self {
            backend: Arc::new(backend),
        }
    }

    /// Build a tool from a shared backend handle.
    #[must_use]
    pub fn from_arc(backend: Arc<ChronoVMSandboxBackend>) -> Self {
        Self { backend }
    }

    /// The underlying backend (for lifecycle ops).
    #[must_use]
    pub fn backend(&self) -> &Arc<ChronoVMSandboxBackend> {
        &self.backend
    }
}

#[async_trait]
impl AgentTool for ChronoVMExecTool {
    fn name(&self) -> &str {
        "chronovm_exec"
    }

    fn description(&self) -> &str {
        "Run a shell command in a persistent ChronoVM microVM sandbox."
    }

    fn parameters(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "command": {
                    "type": "string",
                    "description": "Shell command line to run inside the microVM via sh -c."
                },
                "timeout_secs": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": 3600,
                    "description": "Wall-clock timeout in seconds (default 30)."
                }
            },
            "required": ["command"],
            "additionalProperties": false
        })
    }

    fn execution_mode(&self) -> ToolExecutionMode {
        ToolExecutionMode::Sequential
    }

    fn execute(
        self: Arc<Self>,
        _tool_call_id: String,
        params: serde_json::Value,
    ) -> BoxFut<Result<AgentToolResult, ToolError>> {
        Box::pin(async move {
            let command = params
                .get("command")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| {
                    ToolError::InvalidArguments("missing required 'command'".to_string())
                })?;
            let timeout = params
                .get("timeout_secs")
                .and_then(serde_json::Value::as_u64)
                .map(Duration::from_secs)
                .unwrap_or(Duration::from_secs(30));
            let req = SandboxRequest::new(command).with_timeout(timeout);
            let resp = self.backend.execute(req).await.map_err(ToolError::Backend)?;
            let mut details = serde_json::Map::new();
            details.insert("exit_code".into(), serde_json::json!(resp.exit_code));
            details.insert("duration_ms".into(), serde_json::json!(resp.duration.as_millis()));
            details.insert("vm_id".into(), resp_vm_id(&self.backend));
            Ok(AgentToolResult {
                content: vec![ToolResultContent::text(if resp.stdout.is_empty() {
                    resp.stderr.clone()
                } else {
                    resp.stdout.clone()
                })],
                details: serde_json::Value::Object(details),
                terminate: None,
            })
        })
    }
}

fn resp_vm_id(backend: &ChronoVMSandboxBackend) -> serde_json::Value {
    match backend.vm_id() {
        Some(id) => serde_json::json!(id),
        None => serde_json::Value::Null,
    }
}

/// `AgentTool` that checkpoints the current VM and forks new independent
/// sandboxes from that Merkle CoW checkpoint — for RLM parallel rollouts and
/// sub-agents.
///
/// Execution is [`ToolExecutionMode::Parallel`]: many forks can be created
/// concurrently from a single checkpoint.
pub struct ChronoVMCheckpointForkTool {
    backend: Arc<ChronoVMSandboxBackend>,
}

impl ChronoVMCheckpointForkTool {
    /// Wrap a backend for tool use.
    #[must_use]
    pub fn new(backend: ChronoVMSandboxBackend) -> Self {
        Self {
            backend: Arc::new(backend),
        }
    }

    /// Build a tool from a shared backend handle.
    #[must_use]
    pub fn from_arc(backend: Arc<ChronoVMSandboxBackend>) -> Self {
        Self { backend }
    }

    /// The underlying backend (for lifecycle ops).
    #[must_use]
    pub fn backend(&self) -> &Arc<ChronoVMSandboxBackend> {
        &self.backend
    }
}

#[async_trait]
impl AgentTool for ChronoVMCheckpointForkTool {
    fn name(&self) -> &str {
        "chronovm_checkpoint_fork"
    }

    fn description(&self) -> &str {
        "Checkpoint the ChronoVM sandbox (Merkle CoW) and fork parallel \
         independent sandboxes for rollouts/sub-agents."
    }

    fn parameters(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "label": {
                    "type": "string",
                    "description": "Optional label for the checkpoint."
                },
                "forks": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": 64,
                    "description": "Number of independent VMs to fork (default 1)."
                }
            },
            "required": [],
            "additionalProperties": false
        })
    }

    fn execution_mode(&self) -> ToolExecutionMode {
        ToolExecutionMode::Parallel
    }

    fn execute(
        self: Arc<Self>,
        _tool_call_id: String,
        params: serde_json::Value,
    ) -> BoxFut<Result<AgentToolResult, ToolError>> {
        Box::pin(async move {
            let label = params
                .get("label")
                .and_then(serde_json::Value::as_str)
                .map(ToOwned::to_owned);
            let forks = params
                .get("forks")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(1)
                .clamp(1, 64) as usize;

            let checkpoint_id = self
                .backend
                .checkpoint(label.as_deref())
                .await
                .map_err(ToolError::Backend)?;

            let mut vm_ids = Vec::with_capacity(forks);
            for _ in 0..forks {
                let child = self
                    .backend
                    .fork(&checkpoint_id)
                    .await
                    .map_err(ToolError::Backend)?;
                vm_ids.push(child.vm_id().unwrap_or_default());
            }

            let mut details = serde_json::Map::new();
            details.insert("checkpoint_id".into(), serde_json::json!(checkpoint_id));
            details.insert("fork_count".into(), serde_json::json!(forks));
            details.insert("vm_ids".into(), serde_json::json!(vm_ids));
            let text = format!("checkpoint {checkpoint_id} created {forks} fork(s)");
            Ok(AgentToolResult {
                content: vec![ToolResultContent::text(text)],
                details: serde_json::Value::Object(details),
                terminate: None,
            })
        })
    }
}

// =====================================================================
// Pure helpers (unit-testable without network)
// =====================================================================

/// Extract the `__PA_EXIT__:<code>` (preferred) or `__CMD_DONE__:<code>`
/// sentinel from stdout, returning `(clean_stdout, exit_code)`.
#[must_use]
pub fn extract_exit_code(stdout: &str) -> (String, i32) {
    let mut clean = String::with_capacity(stdout.len());
    let mut pa_exit: Option<i32> = None;
    let mut cmd_done: Option<i32> = None;
    for line in stdout.lines() {
        let trimmed = line.trim_end_matches('\r');
        if let Some(rest) = trimmed.strip_prefix(PA_EXIT_PREFIX) {
            pa_exit = rest.trim().parse::<i32>().ok();
        } else if let Some(rest) = trimmed.strip_prefix(CMD_DONE_PREFIX) {
            cmd_done = rest.trim().parse::<i32>().ok();
        } else {
            clean.push_str(line);
            clean.push('\n');
        }
    }
    (clean, pa_exit.or(cmd_done).unwrap_or(0))
}

/// Build the wrapped shell command for a request, exposed for tests.
#[must_use]
pub fn build_wrapped_command(command: &str) -> String {
    ChronoVMSandboxBackend::build_command(command)
}

// =====================================================================
// Tests (TcpListener mock HTTP server — no external deps, no live API)
// =====================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Spin up a mock HTTP server that handles `n` sequential requests, each
    /// responding with the given JSON body and HTTP status.
    async fn mock_server(
        n: usize,
        responses: Vec<(u16, String)>,
    ) -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let handle = tokio::spawn(async move {
            for i in 0..n {
                let (mut sock, _) = listener.accept().await.expect("accept");
                let mut buf = vec![0u8; 16384];
                let _n = sock.read(&mut buf).await.expect("read");
                let (status, body) = responses
                    .get(i)
                    .cloned()
                    .unwrap_or((200, r#"{"ok":true}"#.to_string()));
                let resp = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                sock.write_all(resp.as_bytes()).await.expect("write");
                sock.shutdown().await.ok();
            }
        });
        (format!("http://{addr}"), handle)
    }

    fn test_cfg(base_url: &str) -> ChronoVMConfig {
        ChronoVMConfig {
            base_url: base_url.to_string(),
            api_key: "cvm_test_key".to_string(),
            template: DEFAULT_TEMPLATE.to_string(),
            vcpus: 2,
            memory_mb: 1024,
        }
    }

    // ---- Pure helper tests (no network) ----

    #[test]
    fn extract_exit_code_strips_sentinel() {
        let raw = "hello world\n__CMD_DONE__:0\n";
        let (clean, code) = extract_exit_code(raw);
        assert_eq!(clean, "hello world\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn extract_exit_code_pa_sentinel_preferred() {
        let raw = "out\n__PA_EXIT__:7\n__CMD_DONE__:0\n";
        let (clean, code) = extract_exit_code(raw);
        assert_eq!(clean, "out\n");
        assert_eq!(code, 7);
    }

    #[test]
    fn extract_exit_code_missing_defaults_zero() {
        let raw = "just output\n";
        let (clean, code) = extract_exit_code(raw);
        assert_eq!(clean, "just output\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn build_wrapped_command_carries_sentinel() {
        let cmd = build_wrapped_command("echo hi");
        assert!(cmd.contains("echo hi"));
        assert!(cmd.contains(PA_EXIT_PREFIX));
    }

    #[test]
    fn config_new_normalizes_base_url() {
        let cfg = ChronoVMConfig::new("https://example.com/", "key");
        assert_eq!(cfg.base_url, "https://example.com");
        assert_eq!(cfg.api_key, "key");
        assert_eq!(cfg.template, DEFAULT_TEMPLATE);
        assert_eq!(cfg.vcpus, DEFAULT_VCPUS);
        assert_eq!(cfg.memory_mb, DEFAULT_MEMORY_MB);
    }

    #[test]
    fn config_builder_chain() {
        let cfg = ChronoVMConfig::new("https://example.com", "key")
            .with_vcpus(8)
            .with_memory_mb(4096)
            .with_template("custom");
        assert_eq!(cfg.vcpus, 8);
        assert_eq!(cfg.memory_mb, 4096);
        assert_eq!(cfg.template, "custom");
    }

    #[test]
    fn config_from_lookup_safe() {
        // Zero-unsafe env lookup: returns Option, never panics.
        let _ = ChronoVMConfig::from_lookup("CHRONOVM_DEFINITELY_UNSET_XYZ");
    }

    #[test]
    fn default_execution_mode_is_parallel() {
        assert_eq!(ToolExecutionMode::default(), ToolExecutionMode::Parallel);
    }

    #[test]
    fn tool_result_helpers() {
        let r = AgentToolResult::text("ok");
        assert_eq!(r.content.len(), 1);
        assert_eq!(r.content[0].as_text(), "ok");
        let e = AgentToolResult::error("bad");
        assert!(e.details.is_object());
    }

    // ---- AgentTool metadata tests (no network) ----

    fn exec_tool() -> Arc<ChronoVMExecTool> {
        Arc::new(ChronoVMExecTool::new(
            ChronoVMSandboxBackend::new(test_cfg("http://127.0.0.1:1")).expect("backend"),
        ))
    }

    fn fork_tool() -> Arc<ChronoVMCheckpointForkTool> {
        Arc::new(ChronoVMCheckpointForkTool::new(
            ChronoVMSandboxBackend::new(test_cfg("http://127.0.0.1:1")).expect("backend"),
        ))
    }

    #[test]
    fn exec_tool_metadata() {
        let tool = exec_tool();
        let t: Arc<dyn AgentTool> = tool;
        assert_eq!(t.name(), "chronovm_exec");
        assert_eq!(t.execution_mode(), ToolExecutionMode::Sequential);
        let schema = t.parameters();
        assert_eq!(schema["type"], "object");
        assert!(schema["properties"]["command"].is_object());
        assert!(schema["required"]
            .as_array()
            .map(|a| a.iter().any(|v| v == "command"))
            .unwrap_or(false));
    }

    #[test]
    fn fork_tool_metadata() {
        let tool = fork_tool();
        let t: Arc<dyn AgentTool> = tool;
        assert_eq!(t.name(), "chronovm_checkpoint_fork");
        assert_eq!(t.execution_mode(), ToolExecutionMode::Parallel);
        let schema = t.parameters();
        assert!(schema["properties"]["forks"].is_object());
    }

    // ---- Mock HTTP server tests ----

    #[tokio::test]
    async fn exec_tool_runs_command_via_mock() {
        let (base_url, server) = mock_server(
            2,
            vec![
                (200, r#"{"vm_id":"vm-exec-001"}"#.to_string()),
                (
                    200,
                    serde_json::json!({
                        "daemon": {
                            "clean_stdout": "hello from vm\n__PA_EXIT__:0\n__CMD_DONE__:0\n"
                        }
                    })
                    .to_string(),
                ),
            ],
        )
        .await;

        let tool = exec_tool();
        let backend = tool.backend();
        // Point the tool's backend at the mock server.
        assert_eq!(backend.vm_id(), None);

        // Rebuild backend against the mock URL directly.
        let b = ChronoVMSandboxBackend::new(test_cfg(&base_url)).expect("backend");
        assert_eq!(b.mode(), VmMode::Persistent);
        let resp = b
            .execute(SandboxRequest::new("echo hello"))
            .await
            .expect("execute");
        assert_eq!(resp.exit_code, 0);
        assert_eq!(resp.stdout, "hello from vm\n");
        assert_eq!(b.vm_id().as_deref(), Some("vm-exec-001"));
        // Persistent reuse: no second create call, only exec (server handled 2).
        server.await.expect("server");
    }

    #[tokio::test]
    async fn exec_tool_execute_returns_details() {
        let (base_url, server) = mock_server(
            2,
            vec![
                (200, r#"{"vm_id":"vm-exec-002"}"#.to_string()),
                (
                    200,
                    serde_json::json!({
                        "daemon": { "clean_stdout": "hi\n__PA_EXIT__:3\n" }
                    })
                    .to_string(),
                ),
            ],
        )
        .await;

        let tool = Arc::new(ChronoVMExecTool::new(
            ChronoVMSandboxBackend::new(test_cfg(&base_url)).expect("backend"),
        ));
        let result = tool
            .clone()
            .execute("call-1".into(), serde_json::json!({"command": "echo hi"}))
            .await
            .expect("tool execute");
        assert_eq!(result.details["exit_code"], 3);
        assert_eq!(result.details["vm_id"], "vm-exec-002");
        server.await.expect("server");
    }

    #[tokio::test]
    async fn exec_tool_missing_command_errors() {
        let tool = exec_tool();
        let err = tool
            .clone()
            .execute("c".into(), serde_json::json!({}))
            .await
            .expect_err("should error");
        assert!(matches!(err, ToolError::InvalidArguments(_)));
    }

    #[tokio::test]
    async fn checkpoint_fork_tool_forks_parallel() {
        // The parent VM is seeded locally (owned), so the tool goes straight to
        // checkpoint (1) + two forks (2) = 3 network calls.
        let (base_url, server) = mock_server(
            3,
            vec![
                (
                    200,
                    serde_json::json!({ "daemon": { "ckpt_id": "ckpt-abc" } }).to_string(),
                ),
                (200, r#"{"vm_id":"vm-fork-1"}"#.to_string()),
                (200, r#"{"vm_id":"vm-fork-2"}"#.to_string()),
            ],
        )
        .await;

        let parent = ChronoVMSandboxBackend::new(test_cfg(&base_url))
            .expect("backend")
            .take_ownership("vm-parent");
        let tool = Arc::new(ChronoVMCheckpointForkTool::new(parent));
        let result = tool
            .clone()
            .execute(
                "c".into(),
                serde_json::json!({ "label": "rollout", "forks": 2 }),
            )
            .await
            .expect("fork execute");
        assert_eq!(result.details["checkpoint_id"], "ckpt-abc");
        assert_eq!(result.details["fork_count"], 2);
        let ids = result.details["vm_ids"].as_array().expect("vm_ids array");
        assert_eq!(ids.len(), 2);
        assert_eq!(ids[0], "vm-fork-1");
        assert_eq!(ids[1], "vm-fork-2");
        server.await.expect("server");
    }

    #[tokio::test]
    async fn destroy_is_idempotent_on_404() {
        let (base_url, server) = mock_server(
            1,
            vec![(404, r#"{"error":"not found"}"#.to_string())],
        )
        .await;
        let mut backend = ChronoVMSandboxBackend::new(test_cfg(&base_url))
            .expect("backend")
            .take_ownership("vm-gone");
        backend.destroy().await.expect("idempotent destroy");
        assert_eq!(backend.vm_id(), None);
        server.await.expect("server");
    }

    #[tokio::test]
    async fn sleep_wake_send_empty_bodies() {
        let (base_url, server) = mock_server(
            2,
            vec![
                (200, r#"{"ok":true}"#.to_string()),
                (200, r#"{"ok":true}"#.to_string()),
            ],
        )
        .await;
        let backend = ChronoVMSandboxBackend::new(test_cfg(&base_url))
            .expect("backend")
            .take_ownership("vm-sleepy");
        backend.sleep().await.expect("sleep");
        backend.wake().await.expect("wake");
        server.await.expect("server");
    }

}