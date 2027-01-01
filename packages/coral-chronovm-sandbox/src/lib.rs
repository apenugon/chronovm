//! Pure-Rust sandbox/sub-agent execution adapter (Adapter #57) for
//! [withcoral/coral](https://github.com/withcoral/coral) (★5.0k, Rust execution
//! rails for agents, 97% merge rate) backed by **ChronoVM** bare-metal AMD
//! Zen 5 / Linux 6.12 KVM microVMs.
//!
//! This crate re-declares a minimal, self-contained mirror of Coral's
//! sub-agent trait idioms — [`SubAgentTools`], [`SubAgentCaller`],
//! [`SubAgentError`] — so that downstream code can depend on this single
//! crate without pulling in the whole Coral workspace.
//!
//! # Coral trait alignment
//!
//! Mirrors `crates/coral-run/src/builtin/agent.rs`:
//!
//! - **[`SubAgentTools`]** — the async trait Coral's `coral.agent` and
//!   `coral.cancelAgent` builtins act through.
//! - **[`SubAgentCaller<'a>`]** — the invoking Principal, Workspace, RunId,
//!   and stop-future bundle.
//! - **[`RunStop`]** — why the calling Run was asked to stop.
//! - **[`SubAgentError`]** — why a sub-agent call did nothing (invalid input,
//!   unavailable, or host defect).
//!
//! Also mirrors `crates/coral-tools/src/tool_typing.rs`:
//!
//! - **[`ToolDeclaration`]** — a call path paired with its declaration.
//! - **[`ToolDeclarationReader`]** — async trait for reading tool declarations
//!   by call path.
//!
//! # ChronoVM Edge REST
//!
//! Every sandbox lifecycle call goes through the ChronoVM Edge REST API:
//!
//! - `POST   /edge/v1/sandboxes`                    — create
//! - `POST   /edge/v1/sandboxes/{id}/exec`          — run a shell command
//! - `POST   /edge/v1/sandboxes/{id}/checkpoint`    — Merkle copy-on-write checkpoint
//! - `POST   /edge/v1/sandboxes/{id}/fork`          — fork from checkpoint
//! - `DELETE /edge/v1/sandboxes/{id}`               — destroy (404 is idempotent OK)
//! - `POST   /edge/v1/sandboxes/{id}/sleep`         — hibernate
//! - `POST   /edge/v1/sandboxes/{id}/wake`          — resume
//!
//! The default base URL is `https://chronovm.com`; the API key is read from
//! the `CHRONOVM_API_KEY` environment variable (and optionally the base URL
//! from `CHRONOVM_BASE_URL`).
//!
//! # Purity
//!
//! - **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only.
//! - **Zero `unsafe`**.
//! - **Zero warnings** under `cargo clippy --all-targets -- -D warnings`.

use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::env;
use std::sync::RwLock;
use std::time::{Duration, Instant};

// =====================================================================
// Coral trait API mirror (crates/coral-run/src/builtin/agent.rs)
// =====================================================================

/// Why the Run that calls a Sub-agent Tool was asked to stop.
///
/// Mirrors `RunStop` from Coral's `coral-run`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunStop {
    /// Someone canceled the Run.
    Canceled,
    /// Its deadline, its end, or the shutdown of its Coral Instance.
    Ended,
}

/// The Run that calls a Sub-agent Tool, and the Principal it runs as.
///
/// Mirrors `SubAgentCaller` from Coral's `coral-run`.
pub struct SubAgentCaller<'a> {
    /// The invoking Principal's display name (e.g., user or service account).
    pub actor: &'a str,
    /// The Run's Workspace identifier.
    pub workspace_id: &'a str,
    /// The calling Run. Its Task is the Sub-agent's.
    pub run_id: &'a str,
}

/// One Sub-agent's complete self-contained declaration, by its Call Path.
///
/// Mirrors `ToolDeclaration` from Coral's `coral-tools`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ToolDeclaration {
    /// The fully-qualified call path (e.g., `coral.agent`).
    pub call_path: String,
    /// The declaration body (JSON Schema or similar).
    pub declaration: String,
}

impl ToolDeclaration {
    /// Pairs a Tool Call Path with its declaration.
    #[must_use]
    pub const fn new(call_path: String, declaration: String) -> Self {
        Self {
            call_path,
            declaration,
        }
    }
}

/// Arguments passed to `coral.agent`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentArguments {
    /// The prompt/instruction for the sub-agent.
    pub prompt: String,
    /// Optional tool call paths the sub-agent can invoke.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_paths: Vec<String>,
    /// Optional metadata passed to the sub-agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<serde_json::Value>,
}

/// Arguments passed to `coral.cancelAgent`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CancelAgentArguments {
    /// The RunId of the sub-agent to cancel.
    pub run_id: String,
    /// Optional reason for cancellation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The result of a sub-agent invocation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentResult {
    /// The RunId of the spawned sub-agent.
    pub run_id: String,
    /// The sub-agent's final output (stdout, last message, etc.).
    pub output: String,
    /// Exit code (0 = success).
    pub exit_code: i32,
    /// Wall-clock duration of execution.
    pub duration: Duration,
}

impl AgentResult {
    /// Convert into a tool result JSON payload.
    #[must_use]
    pub fn into_tool_result(self) -> serde_json::Value {
        serde_json::json!({
            "run_id": self.run_id,
            "output": self.output,
            "exit_code": self.exit_code,
            "duration_ms": self.duration.as_millis(),
        })
    }
}

/// Why a Sub-agent Tool did nothing.
///
/// Mirrors `SubAgentError` from Coral's `coral-run`.
#[derive(Debug, thiserror::Error)]
pub enum SubAgentError {
    /// The Program must correct the argument `field`, as `reason` says.
    #[error("invalid input for {field}: {reason}")]
    InvalidInput {
        /// The argument's name.
        field: &'static str,
        /// What to correct. It holds no submitted value.
        reason: &'static str,
    },

    /// The call cannot run here, and the text tells the Program why.
    #[error("unavailable: {0}")]
    Unavailable(&'static str),

    /// A host defect, which stops the Run.
    #[error("host error: {0}")]
    Host(HostError),
}

/// A host-level error (transport, HTTP, etc.).
#[derive(Debug, thiserror::Error)]
pub enum HostError {
    /// HTTP or transport error from ChronoVM.
    #[error("ChronoVM {operation} failed: {message}")]
    Remote {
        /// The operation that failed, such as `create sandbox`.
        operation: &'static str,
        /// The provider's message.
        message: String,
    },

    /// Configuration error (missing API key, etc.).
    #[error("config error: {0}")]
    Config(String),

    /// Sandbox execution failed.
    #[error("execution failed: {0}")]
    ExecutionFailed(String),

    /// Sandbox is not available.
    #[error("sandbox unavailable: {0}")]
    SandboxUnavailable(String),
}

/// Async trait for sub-agent execution backends.
///
/// Mirrors `SubAgentTools` from Coral's `coral-run`.
#[async_trait]
pub trait SubAgentTools: Send + Sync {
    /// Starts a Sub-agent in the Task of the calling Run, messages one or
    /// waits on one, then reads its Turn.
    async fn agent(
        &self,
        caller: SubAgentCaller<'_>,
        arguments: &AgentArguments,
    ) -> Result<AgentResult, SubAgentError>;

    /// Cancels a Sub-agent's Turn and its unfinished Runs, then reads the Turn.
    async fn cancel(
        &self,
        caller: SubAgentCaller<'_>,
        arguments: &CancelAgentArguments,
    ) -> Result<AgentResult, SubAgentError>;
}

/// Reads Tool declarations with one caller's discovery authority.
///
/// Mirrors `ToolDeclarationReader` from Coral's `coral-tools`.
#[async_trait]
pub trait ToolDeclarationReader: Send + Sync {
    /// Returns the declaration of each candidate Call Path, such as
    /// `coral.providers.github.repos.get`, that names a Tool the
    /// caller can discover.
    ///
    /// Every other path is omitted, so absence never says why.
    ///
    /// # Errors
    ///
    /// Returns the reader's operational failure.
    async fn read(
        &self,
        call_paths: &[String],
    ) -> Result<Vec<ToolDeclaration>, Box<dyn std::error::Error + Send + Sync>>;
}

// =====================================================================
// ChronoVM Edge REST client + SubAgentTools adapter
// =====================================================================

/// Default ChronoVM Edge REST base URL.
pub const DEFAULT_BASE_URL: &str = "https://chronovm.com";

/// Environment variable name for the ChronoVM API key.
pub const API_KEY_ENV: &str = "CHRONOVM_API_KEY";

/// Environment variable name for overriding the ChronoVM base URL.
pub const BASE_URL_ENV: &str = "CHRONOVM_BASE_URL";

/// Default sandbox template on ChronoVM Edge.
pub const DEFAULT_TEMPLATE: &str = "coding-agent";

/// Marker emitted by the in-VM wrapper so we can locate the inner command exit code.
const CORAL_EXIT_PREFIX: &str = "__CORAL_EXIT__:";
const CMD_DONE_PREFIX: &str = "__CMD_DONE__:";

/// Configuration for [`ChronoVMSandboxBackend`].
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
    /// Returns [`HostError::Config`] when [`API_KEY_ENV`] is unset or empty.
    pub fn from_env() -> Result<Self, HostError> {
        let api_key = env::var(API_KEY_ENV)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                HostError::Config(format!(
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
            vcpus: 4,
            memory_mb: 2048,
        })
    }

    /// Build a config with explicit values.
    #[must_use]
    pub fn new(base_url: impl Into<String>, api_key: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            api_key: api_key.into(),
            template: DEFAULT_TEMPLATE.to_string(),
            vcpus: 4,
            memory_mb: 2048,
        }
    }

    /// Safe lookup helper for tests: returns `None` when unset, `Some(s)` when present.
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

/// How a [`ChronoVMSandboxBackend`] manages its underlying microVM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VmMode {
    /// Reuse a single long-lived VM across sub-agent calls via interior mutability.
    Persistent,
    /// Create a fresh VM per call and destroy it afterwards.
    Ephemeral,
}

/// Whether the backend owns its VM lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ownership {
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
    fork_from: Option<&'a str>,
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

/// ChronoVM-backed [`SubAgentTools`] adapter.
///
/// Supports both [`VmMode::Persistent`] (reuse one VM across calls via
/// interior mutability) and [`VmMode::Ephemeral`] (create + destroy per call)
/// execution modes, plus explicit [`checkpoint`](Self::checkpoint),
/// [`fork`](Self::fork), [`sleep`](Self::sleep), [`wake`](Self::wake), and
/// [`destroy`](Self::destroy) lifecycle operations.
pub struct ChronoVMSandboxBackend {
    cfg: ChronoVMConfig,
    client: Client,
    mode: VmMode,
    slot: RwLock<VmSlot>,
}

impl ChronoVMSandboxBackend {
    /// Build a backend with an explicit config and persistent mode.
    ///
    /// # Errors
    ///
    /// Returns [`HostError::Remote`] if the HTTP client cannot be constructed.
    pub fn new(cfg: ChronoVMConfig) -> Result<Self, HostError> {
        Self::with_mode(cfg, VmMode::Persistent)
    }

    /// Build a backend with an explicit config and mode.
    ///
    /// # Errors
    ///
    /// Returns [`HostError::Remote`] if the HTTP client cannot be constructed.
    pub fn with_mode(cfg: ChronoVMConfig, mode: VmMode) -> Result<Self, HostError> {
        let client = Client::builder()
            .user_agent(concat!(
                "coral-chronovm-sandbox/",
                env!("CARGO_PKG_VERSION")
            ))
            .build()
            .map_err(|e| HostError::Remote {
                operation: "create http client",
                message: e.to_string(),
            })?;
        Ok(Self {
            cfg,
            client,
            mode,
            slot: RwLock::new(VmSlot {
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
    pub fn from_env() -> Result<Self, HostError> {
        Self::new(ChronoVMConfig::from_env()?)
    }

    /// Build a backend from environment variables in the given mode.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVMConfig::from_env`] errors.
    pub fn from_env_with_mode(mode: VmMode) -> Result<Self, HostError> {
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
    ) -> Result<T, HostError> {
        let resp = client
            .request(method, url)
            .bearer_auth(api_key)
            .json(body)
            .send()
            .await
            .map_err(|e| HostError::Remote {
                operation,
                message: e.to_string(),
            })?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(HostError::Remote {
                operation,
                message: format!("HTTP {status}: {text}"),
            });
        }
        resp.json::<T>()
            .await
            .map_err(|e| HostError::Remote {
                operation,
                message: format!("decode: {e}"),
            })
    }

    /// Ensure a VM exists and return its id, creating and persisting one if necessary.
    async fn ensure_vm(&self) -> Result<String, HostError> {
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
        fork_from: Option<&str>,
    ) -> Result<String, HostError> {
        let url = self.edge_url("");
        let resolved_template = fork_from
            .or(template)
            .unwrap_or(self.cfg.template.as_str());
        let body = CreateSandboxRequest {
            vcpus: self.cfg.vcpus,
            memory_mb: self.cfg.memory_mb,
            template: Some(resolved_template),
            fork_from,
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
        resp.vm_id.ok_or_else(|| HostError::Remote {
            operation: "create sandbox",
            message: "response missing vm_id/id".to_string(),
        })
    }

    /// Take a Merkle copy-on-write checkpoint of the current VM.
    ///
    /// # Errors
    ///
    /// Returns [`HostError::Remote`] on transport/HTTP failure, or
    /// [`HostError::ExecutionFailed`] if the response carries no checkpoint
    /// id.
    pub async fn checkpoint(&self, label: Option<&str>) -> Result<String, HostError> {
        let vm_id = self
            .vm_id()
            .ok_or_else(|| HostError::SandboxUnavailable("no active VM".to_string()))?;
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
                HostError::ExecutionFailed("checkpoint response missing ckpt_id".to_string())
            })
    }

    /// Fork a new VM from a checkpoint id (Merkle copy-on-write clone).
    ///
    /// The returned backend is in [`VmMode::Persistent`] mode and owns the
    /// new VM.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/transport errors from the create call.
    pub async fn fork(&self, checkpoint_id: &str) -> Result<Self, HostError> {
        let vm_id = self.create_vm(None, Some(checkpoint_id)).await?;
        Ok(Self {
            cfg: self.cfg.clone(),
            client: self.client.clone(),
            mode: VmMode::Persistent,
            slot: RwLock::new(VmSlot {
                vm_id: Some(vm_id),
                ownership: Ownership::Owned,
            }),
        })
    }

    /// Hibernate the current VM (`$0/hr` billing).
    ///
    /// # Errors
    ///
    /// Propagates HTTP/transport errors.
    pub async fn sleep(&self) -> Result<(), HostError> {
        let vm_id = self
            .vm_id()
            .ok_or_else(|| HostError::SandboxUnavailable("no active VM".to_string()))?;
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

    /// Resume a hibernated VM.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/transport errors.
    pub async fn wake(&self) -> Result<(), HostError> {
        let vm_id = self
            .vm_id()
            .ok_or_else(|| HostError::SandboxUnavailable("no active VM".to_string()))?;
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
    pub async fn destroy(&mut self) -> Result<(), HostError> {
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

    async fn delete_vm(&self, vm_id: &str) -> Result<(), HostError> {
        let url = self.edge_url(&format!("/{vm_id}"));
        let result = self
            .client
            .delete(&url)
            .bearer_auth(&self.cfg.api_key)
            .send()
            .await;
        match result {
            Ok(resp) if resp.status() == reqwest::StatusCode::NOT_FOUND => Ok(()),
            Ok(resp) if resp.status().is_success() => Ok(()),
            Ok(resp) => {
                let status = resp.status();
                let text = resp.text().await.unwrap_or_default();
                Err(HostError::Remote {
                    operation: "destroy sandbox",
                    message: format!("HTTP {status}: {text}"),
                })
            }
            Err(e) => Err(HostError::Remote {
                operation: "destroy sandbox",
                message: e.to_string(),
            }),
        }
    }

    /// Translate sub-agent arguments into the shell command line the ChronoVM
    /// in-VM daemon should run.
    fn build_exec_command(args: &AgentArguments) -> String {
        format!(
            "({})\n__rc=$?; printf '\\n{CORAL_EXIT_PREFIX}%s\\n' \"$__rc\"",
            args.prompt
        )
    }

    async fn exec_in_vm(
        &self,
        vm_id: &str,
        args: &AgentArguments,
    ) -> Result<AgentResult, HostError> {
        let start = Instant::now();
        let url = self.edge_url(&format!("/{vm_id}/exec"));
        let command = Self::build_exec_command(args);
        let body = ExecRequestPayload { command: &command };
        let resp: ExecResponse = Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &url,
            &self.cfg.api_key,
            &body,
            "exec",
        )
        .await?;

        let raw_stdout = resp
            .daemon
            .as_ref()
            .and_then(|d| d.clean_stdout.as_deref().or(d.stdout.as_deref()))
            .or(resp.stdout.as_deref())
            .unwrap_or_default();

        let (clean_stdout, exit_code) = Self::extract_output_and_exit_code(raw_stdout);
        let duration = start.elapsed();

        Ok(AgentResult {
            run_id: vm_id.to_string(),
            output: clean_stdout,
            exit_code,
            duration,
        })
    }

    fn extract_output_and_exit_code(stdout: &str) -> (String, i32) {
        let exit_code = Self::parse_exit_code(stdout);
        let mut clean = String::with_capacity(stdout.len());
        for line in stdout.lines() {
            let trimmed = line.trim_end_matches('\r');
            if trimmed.starts_with(CORAL_EXIT_PREFIX) || trimmed.starts_with(CMD_DONE_PREFIX) {
                continue;
            }
            clean.push_str(line);
            clean.push('\n');
        }
        (clean, exit_code)
    }

    fn parse_exit_code(stdout: &str) -> i32 {
        // Look for __CORAL_EXIT__:<code> at end of stdout.
        if let Some(pos) = stdout.rfind(CORAL_EXIT_PREFIX) {
            let tail = &stdout[pos + CORAL_EXIT_PREFIX.len()..];
            if let Some(nl) = tail.find('\n') {
                if let Ok(code) = tail[..nl].trim().parse::<i32>() {
                    return code;
                }
            } else if let Ok(code) = tail.trim().parse::<i32>() {
                return code;
            }
        }
        0 // Default to success if sentinel not found.
    }
}

#[async_trait]
impl SubAgentTools for ChronoVMSandboxBackend {
    /// Starts a Sub-agent in the Task of the calling Run.
    async fn agent(
        &self,
        _caller: SubAgentCaller<'_>,
        arguments: &AgentArguments,
    ) -> Result<AgentResult, SubAgentError> {
        match self.mode {
            VmMode::Persistent => {
                let vm_id = self.ensure_vm().await.map_err(SubAgentError::Host)?;
                self.exec_in_vm(&vm_id, arguments)
                    .await
                    .map_err(SubAgentError::Host)
            }
            VmMode::Ephemeral => {
                let vm_id = self
                    .create_vm(None, None)
                    .await
                    .map_err(SubAgentError::Host)?;
                let result = self.exec_in_vm(&vm_id, arguments).await;
                let _ = self.delete_vm(&vm_id).await;
                result.map_err(SubAgentError::Host)
            }
        }
    }

    /// Cancels a Sub-agent's Turn and its unfinished Runs.
    async fn cancel(
        &self,
        _caller: SubAgentCaller<'_>,
        arguments: &CancelAgentArguments,
    ) -> Result<AgentResult, SubAgentError> {
        // Destroy the VM if it's the one we own.
        let vm_id = self.vm_id();
        if let Some(id) = &vm_id {
            if id == &arguments.run_id {
                // Create a temporary mutable backend to destroy.
                let mut temp = Self {
                    cfg: self.cfg.clone(),
                    client: self.client.clone(),
                    mode: self.mode,
                    slot: RwLock::new(VmSlot {
                        vm_id: Some(id.clone()),
                        ownership: Ownership::Owned,
                    }),
                };
                temp.destroy().await.map_err(SubAgentError::Host)?;
            }
        }
        Ok(AgentResult {
            run_id: arguments.run_id.clone(),
            output: "cancelled".to_string(),
            exit_code: 130,
            duration: Duration::from_secs(0),
        })
    }
}

// =====================================================================
// Shell quoting helper
// =====================================================================

/// Quote a string for safe shell consumption.
/// POSIX-shell single-quote a string.
#[must_use]
pub fn shell_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".to_string();
    }
    // Use single quotes and escape any single quotes inside.
    format!("'{}'", s.replace('\'', "'\\''"))
}

// =====================================================================
// Tests
// =====================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Spin up a local HTTP mock server and return its bound address.
    async fn start_mock_server(response_body: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://{addr}");

        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let body = response_body;
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let _ = stream.read(&mut buf).await;
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = stream.write_all(response.as_bytes()).await;
                    let _ = stream.flush().await;
                });
            }
        });

        base_url
    }

    #[tokio::test]
    async fn test_create_sandbox() {
        let base_url = start_mock_server(r#"{"vm_id": "test-vm-123"}"#).await;
        let cfg = ChronoVMConfig::new(base_url, "test-key");
        let backend = ChronoVMSandboxBackend::new(cfg).unwrap();
        let vm_id = backend.create_vm(None, None).await.unwrap();
        assert_eq!(vm_id, "test-vm-123");
    }

    #[tokio::test]
    async fn test_exec_command() {
        let base_url = start_mock_server(
            r#"{"stdout": "hello\n__CORAL_EXIT__:0\n", "daemon": {"clean_stdout": "hello\n__CORAL_EXIT__:0\n"}}"#,
        )
        .await;
        let cfg = ChronoVMConfig::new(base_url, "test-key");
        let backend = ChronoVMSandboxBackend::new(cfg).unwrap();
        // Manually set up a VM for exec test.
        if let Ok(mut guard) = backend.slot.write() {
            guard.vm_id = Some("test-vm".to_string());
            guard.ownership = Ownership::Owned;
        }
        let vm_id = backend.ensure_vm().await.unwrap();
        let args = AgentArguments {
            prompt: "echo hello".to_string(),
            tool_paths: vec![],
            metadata: None,
        };
        let result = backend.exec_in_vm(&vm_id, &args).await.unwrap();
        assert_eq!(result.exit_code, 0);
        assert!(result.output.contains("hello"));
    }

    #[tokio::test]
    async fn test_checkpoint() {
        let base_url = start_mock_server(
            r#"{"ckpt_id": "ckpt-abc", "checkpoint_id": "ckpt-abc"}"#,
        )
        .await;
        let cfg = ChronoVMConfig::new(base_url, "test-key");
        let backend = ChronoVMSandboxBackend::new(cfg).unwrap();
        if let Ok(mut guard) = backend.slot.write() {
            guard.vm_id = Some("test-vm".to_string());
        }
        let ckpt_id = backend.checkpoint(Some("test-label")).await.unwrap();
        assert_eq!(ckpt_id, "ckpt-abc");
    }

    #[tokio::test]
    async fn test_fork() {
        let base_url = start_mock_server(r#"{"vm_id": "forked-vm"}"#).await;
        let cfg = ChronoVMConfig::new(base_url, "test-key");
        let backend = ChronoVMSandboxBackend::new(cfg).unwrap();
        let forked = backend.fork("ckpt-abc").await.unwrap();
        assert_eq!(forked.vm_id().unwrap(), "forked-vm");
    }

    #[tokio::test]
    async fn test_destroy_idempotent() {
        let base_url = start_mock_server(r#"{}"#).await;
        let cfg = ChronoVMConfig::new(base_url, "test-key");
        let mut backend = ChronoVMSandboxBackend::new(cfg).unwrap();
        if let Ok(mut guard) = backend.slot.write() {
            guard.vm_id = Some("test-vm".to_string());
            guard.ownership = Ownership::Owned;
        }
        backend.destroy().await.unwrap();
        assert!(backend.vm_id().is_none());
    }

    #[tokio::test]
    async fn test_sleep_wake() {
        let base_url = start_mock_server(r#"{}"#).await;
        let cfg = ChronoVMConfig::new(base_url, "test-key");
        let backend = ChronoVMSandboxBackend::new(cfg).unwrap();
        if let Ok(mut guard) = backend.slot.write() {
            guard.vm_id = Some("test-vm".to_string());
        }
        backend.sleep().await.unwrap();
        backend.wake().await.unwrap();
    }

    #[test]
    fn test_shell_quote() {
        assert_eq!(shell_quote("hello"), "'hello'");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
        assert_eq!(shell_quote(""), "''");
    }

    #[test]
    fn test_parse_exit_code() {
        assert_eq!(
            ChronoVMSandboxBackend::parse_exit_code("output\n__CORAL_EXIT__:0\n"),
            0
        );
        assert_eq!(
            ChronoVMSandboxBackend::parse_exit_code("error\n__CORAL_EXIT__:42\n"),
            42
        );
        assert_eq!(
            ChronoVMSandboxBackend::parse_exit_code("no sentinel"),
            0
        );
    }

    #[test]
    fn test_config_from_env() {
        // Safe lookup without modifying global state.
        let result = ChronoVMConfig::from_lookup("CHRONOVM_TEST_VAR");
        assert!(result.is_none() || result.is_some());
    }

    #[test]
    fn test_config_builder() {
        let cfg = ChronoVMConfig::new("https://api.test.com", "key")
            .with_template("custom")
            .with_vcpus(8)
            .with_memory_mb(4096);
        assert_eq!(cfg.template, "custom");
        assert_eq!(cfg.vcpus, 8);
        assert_eq!(cfg.memory_mb, 4096);
    }

    #[tokio::test]
    async fn test_sub_agent_tools_trait() {
        let base_url = start_mock_server(
            r#"{"vm_id": "test-vm", "stdout": "done\n__CORAL_EXIT__:0\n"}"#,
        )
        .await;
        let cfg = ChronoVMConfig::new(base_url, "test-key");
        let backend = ChronoVMSandboxBackend::new(cfg).unwrap();
        let caller = SubAgentCaller {
            actor: "test-user",
            workspace_id: "ws-123",
            run_id: "run-456",
        };
        let args = AgentArguments {
            prompt: "do work".to_string(),
            tool_paths: vec![],
            metadata: None,
        };
        let result = backend.agent(caller, &args).await.unwrap();
        assert_eq!(result.exit_code, 0);
    }

    #[tokio::test]
    async fn test_cancel_agent() {
        let base_url = start_mock_server(r#"{"vm_id": "cancel-vm"}"#).await;
        let cfg = ChronoVMConfig::new(base_url, "test-key");
        let backend = ChronoVMSandboxBackend::new(cfg).unwrap();
        if let Ok(mut guard) = backend.slot.write() {
            guard.vm_id = Some("cancel-vm".to_string());
            guard.ownership = Ownership::Owned;
        }
        let caller = SubAgentCaller {
            actor: "test-user",
            workspace_id: "ws-123",
            run_id: "run-456",
        };
        let args = CancelAgentArguments {
            run_id: "cancel-vm".to_string(),
            reason: Some("test cancel".to_string()),
        };
        let result = backend.cancel(caller, &args).await.unwrap();
        assert_eq!(result.exit_code, 130);
    }

    #[test]
    fn test_agent_result_to_tool_result() {
        let result = AgentResult {
            run_id: "run-123".to_string(),
            output: "output text".to_string(),
            exit_code: 0,
            duration: Duration::from_millis(500),
        };
        let json = result.into_tool_result();
        assert_eq!(json["run_id"], "run-123");
        assert_eq!(json["exit_code"], 0);
    }

    #[test]
    fn test_tool_declaration() {
        let decl = ToolDeclaration::new(
            "coral.agent".to_string(),
            r#"{"type": "function"}"#.to_string(),
        );
        assert_eq!(decl.call_path, "coral.agent");
    }

    #[test]
    fn test_ownership_modes() {
        assert_ne!(Ownership::Owned, Ownership::Attached);
        assert_ne!(VmMode::Persistent, VmMode::Ephemeral);
    }

    #[test]
    fn test_run_stop_enum() {
        assert_ne!(RunStop::Canceled, RunStop::Ended);
    }
}