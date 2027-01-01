//! Pure-Rust `ToolT` / `ToolRuntime` adapter (Adapter #52) for
//! [liquidos-ai/AutoAgents](https://github.com/liquidos-ai/AutoAgents)'s
//! `autoagents-core` crate, backed by **ChronoVM** bare-metal AMD Zen 5 /
//! Linux 6.12 KVM microVMs.
//!
//! This crate re-declares a minimal, self-contained mirror of the
//! `autoagents-core` public API — [`ToolCallError`], [`ToolT`], [`ToolRuntime`]
//! — so that downstream code can depend on this single crate without pulling
//! in the whole `autoagents-core` workspace. The shapes are compatible with
//! `autoagents-core` as of the current `main` branch.
//!
//! # ChronoVM Edge REST
//!
//! Every sandbox lifecycle call goes through the ChronoVM Edge REST API:
//!
//! - `POST   /edge/v1/sandboxes`                — create (optionally forking from a checkpoint)
//! - `POST   /edge/v1/sandboxes/{id}/exec`      — run a shell command
//! - `POST   /edge/v1/sandboxes/{id}/checkpoint`— Merkle copy-on-write checkpoint
//! - `DELETE /edge/v1/sandboxes/{id}`           — destroy (404 is idempotent OK)
//! - `POST   /edge/v1/sandboxes/{id}/sleep`     — `$0/hr` hibernate
//! - `POST   /edge/v1/sandboxes/{id}/wake`      — resume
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
use std::fmt;
use std::sync::RwLock;

#[cfg(test)]
mod test_tools;

// =====================================================================
// autoagents-core API mirror (kept in sync with autoagents-core/src/tool/{mod,runtime/mod}.rs)
// =====================================================================

/// Errors that can occur during tool execution, mirroring `autoagents_core::ToolCallError`.
#[derive(Debug, thiserror::Error)]
pub enum ToolCallError {
    /// Runtime error.
    #[error("Runtime Error {0}")]
    RuntimeError(#[from] Box<dyn std::error::Error + Sync + Send>),

    /// Serde error.
    #[error("Serde Error {0}")]
    SerdeError(#[from] serde_json::Error),
}

/// Tool metadata and execution trait, mirroring `autoagents_core::ToolT`.
pub trait ToolT: Send + Sync + fmt::Debug + ToolRuntime {
    /// The name of the tool.
    fn name(&self) -> &str;
    /// A description explaining the tool's purpose.
    fn description(&self) -> &str;
    /// Return a description of the expected arguments as JSON schema.
    fn args_schema(&self) -> serde_json::Value;
    /// Return a description of the tool output when available.
    fn output_schema(&self) -> Option<serde_json::Value> {
        None
    }
}

/// Runtime behavior for tools, mirroring `autoagents_core::ToolRuntime`.
#[async_trait]
pub trait ToolRuntime: Send + Sync + fmt::Debug {
    /// Execute the tool with the provided JSON arguments, returning a JSON
    /// value on success or a `ToolCallError` on failure.
    async fn execute(&self, args: serde_json::Value) -> Result<serde_json::Value, ToolCallError>;
}

// =====================================================================
// ChronoVM Edge REST client + Tool adapters
// =====================================================================

/// Default ChronoVM Edge REST base URL.
pub const DEFAULT_BASE_URL: &str = "https://chronovm.com";

/// Environment variable name for the ChronoVM API key.
pub const API_KEY_ENV: &str = "CHRONOVM_API_KEY";

/// Environment variable name for overriding the ChronoVM base URL.
pub const BASE_URL_ENV: &str = "CHRONOVM_BASE_URL";

/// Default sandbox template on ChronoVM Edge.
pub const DEFAULT_TEMPLATE: &str = "coding-agent";

/// Marker emitted by the in-VM wrapper so we can locate the inner command exit code
/// even when the guest daemon also appends `__CMD_DONE__:0`.
const AA_EXIT_PREFIX: &str = "__AA_EXIT__:";

/// Marker appended by ChronoVM's guest daemon after the wrapper script completes.
const CMD_DONE_PREFIX: &str = "__CMD_DONE__:";

/// Configuration for ChronoVM tools.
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
    /// Returns [`ToolCallError::RuntimeError`] when [`API_KEY_ENV`] is unset or empty.
    pub fn from_env() -> Result<Self, ToolCallError> {
        Self::from_lookup(|k| env::var(k).ok())
    }

    /// Build a config from a custom key-lookup function (useful for tests without
    /// mutating global process environment).
    ///
    /// # Errors
    ///
    /// Returns [`ToolCallError::RuntimeError`] when [`API_KEY_ENV`] is unset or empty.
    pub fn from_lookup<F>(lookup: F) -> Result<Self, ToolCallError>
    where
        F: Fn(&str) -> Option<String>,
    {
        let api_key = lookup(API_KEY_ENV)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                ToolCallError::RuntimeError(
                    format!("{API_KEY_ENV} not set (get a free key at https://chronovm.com/studio?tab=billing)")
                        .into(),
                )
            })?;
        let base_url = lookup(BASE_URL_ENV)
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_BASE_URL.to_string());
        let template = lookup("CHRONOVM_TEMPLATE")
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

struct VmSlot {
    vm_id: Option<String>,
}

#[derive(Debug, Serialize)]
struct CreateSandboxRequest<'a> {
    vcpus: u32,
    memory_mb: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    template: Option<&'a str>,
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

/// Shared ChronoVM Edge REST client for managing sandboxes.
pub struct ChronoVMSandboxClient {
    cfg: ChronoVMConfig,
    client: Client,
    slot: RwLock<VmSlot>,
}

impl ChronoVMSandboxClient {
    /// Build a client with an explicit config.
    ///
    /// # Errors
    ///
    /// Returns [`ToolCallError::RuntimeError`] if the HTTP client cannot
    /// be constructed.
    pub fn new(cfg: ChronoVMConfig) -> Result<Self, ToolCallError> {
        let client = Client::builder()
            .user_agent(concat!("autoagents-chronovm-tool/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| {
                ToolCallError::RuntimeError(format!("http client: {e}").into())
            })?;
        Ok(Self {
            cfg,
            client,
            slot: RwLock::new(VmSlot { vm_id: None }),
        })
    }

    /// Build a client from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVMConfig::from_env`] errors.
    pub fn from_env() -> Result<Self, ToolCallError> {
        Self::new(ChronoVMConfig::from_env()?)
    }

    /// Current VM id, if any.
    #[must_use]
    pub fn vm_id(&self) -> Option<String> {
        self.slot.read().ok().and_then(|g| g.vm_id.clone())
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
    ) -> Result<T, ToolCallError> {
        let resp = client
            .request(method, url)
            .bearer_auth(api_key)
            .json(body)
            .send()
            .await
            .map_err(|e| {
                ToolCallError::RuntimeError(
                    format!("ChronoVM {operation} failed: {e}").into(),
                )
            })?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(ToolCallError::RuntimeError(
                format!("ChronoVM {operation} failed: HTTP {status}: {text}").into(),
            ));
        }
        resp.json::<T>().await.map_err(|e| {
            ToolCallError::RuntimeError(format!("ChronoVM {operation} decode error: {e}").into())
        })
    }

    /// Ensure a VM exists and return its id, creating one if necessary.
    async fn ensure_vm(&self) -> Result<String, ToolCallError> {
        if let Some(id) = self.vm_id() {
            return Ok(id);
        }
        let id = self.create_vm(None).await?;
        if let Ok(mut guard) = self.slot.write() {
            guard.vm_id = Some(id.clone());
        }
        Ok(id)
    }

    async fn create_vm(
        &self,
        template: Option<&str>,
    ) -> Result<String, ToolCallError> {
        let url = self.edge_url("");
        let resolved_template = template.unwrap_or(self.cfg.template.as_str());
        let body = CreateSandboxRequest {
            vcpus: self.cfg.vcpus,
            memory_mb: self.cfg.memory_mb,
            template: Some(resolved_template),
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
        resp.vm_id.ok_or_else(|| {
            ToolCallError::RuntimeError(
                "ChronoVM create sandbox failed: response missing vm_id/id".into(),
            )
        })
    }

    /// Take a Merkle copy-on-write checkpoint of the current VM.
    ///
    /// # Errors
    ///
    /// Returns [`ToolCallError::RuntimeError`] on transport/HTTP failure, or
    /// if the response carries no checkpoint id.
    pub async fn checkpoint(&self, label: Option<&str>) -> Result<String, ToolCallError> {
        let vm_id = self
            .vm_id()
            .ok_or_else(|| {
                ToolCallError::RuntimeError("no active VM".into())
            })?;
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
                ToolCallError::RuntimeError(
                    "checkpoint response missing ckpt_id".into(),
                )
            })
    }

    /// Fork a new VM from a checkpoint id.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/transport errors from the create call.
    pub async fn fork(&self, checkpoint_id: &str) -> Result<Self, ToolCallError> {
        let vm_id = self.create_vm(Some(checkpoint_id)).await?;
        Ok(Self {
            cfg: self.cfg.clone(),
            client: self.client.clone(),
            slot: RwLock::new(VmSlot {
                vm_id: Some(vm_id),
            }),
        })
    }

    /// Hibernate the current VM.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/transport errors.
    pub async fn sleep(&self) -> Result<(), ToolCallError> {
        let vm_id = self
            .vm_id()
            .ok_or_else(|| {
                ToolCallError::RuntimeError("no active VM".into())
            })?;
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
    pub async fn wake(&self) -> Result<(), ToolCallError> {
        let vm_id = self
            .vm_id()
            .ok_or_else(|| {
                ToolCallError::RuntimeError("no active VM".into())
            })?;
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
    /// # Errors
    ///
    /// Propagates non-404 HTTP/transport errors.
    pub async fn destroy(&self) -> Result<(), ToolCallError> {
        let vm_id = {
            let Ok(mut guard) = self.slot.write() else {
                return Ok(());
            };
            guard.vm_id.take()
        };
        let Some(vm_id) = vm_id else {
            return Ok(());
        };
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
                Err(ToolCallError::RuntimeError(
                    format!("ChronoVM destroy sandbox failed: HTTP {status}: {text}").into(),
                ))
            }
            Err(e) => Err(ToolCallError::RuntimeError(
                format!("ChronoVM destroy sandbox failed: {e}").into(),
            )),
        }
    }

    /// Execute a command in the active VM, returning stdout/stderr and exit code.
    async fn exec_in_vm(
        &self,
        vm_id: &str,
        command: &str,
    ) -> Result<(String, String, i32), ToolCallError> {
        let url = self.edge_url(&format!("/{vm_id}/exec"));
        let body = ExecRequestPayload { command };
        let resp: ExecResponse = Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &url,
            &self.cfg.api_key,
            &body,
            "exec",
        )
        .await?;

        let stdout = resp
            .daemon
            .as_ref()
            .and_then(|d| d.clean_stdout.as_deref().or(d.stdout.as_deref()))
            .or(resp.stdout.as_deref())
            .unwrap_or("")
            .to_string();

        // Parse exit code from __AA_EXIT__:<code> sentinel.
        let mut exit_code = 0;
        let mut clean_stdout = String::new();
        for line in stdout.lines() {
            if let Some(code_str) = line.strip_prefix(AA_EXIT_PREFIX) {
                if let Ok(code) = code_str.parse::<i32>() {
                    exit_code = code;
                }
            } else if !line.starts_with(CMD_DONE_PREFIX) {
                clean_stdout.push_str(line);
                clean_stdout.push('\n');
            }
        }

        Ok((stdout, clean_stdout.trim().to_string(), exit_code))
    }
}

/// Build a shell-quoted string for safe interpolation.
fn shell_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".to_string();
    }
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Tool that runs arbitrary shell commands in a ChronoVM sandbox.
pub struct ChronoVMExecTool {
    client: ChronoVMSandboxClient,
}

impl ChronoVMExecTool {
    /// Build an exec tool with an explicit client.
    #[must_use]
    pub fn new(client: ChronoVMSandboxClient) -> Self {
        Self { client }
    }

    /// Build an exec tool from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates client construction errors.
    pub fn from_env() -> Result<Self, ToolCallError> {
        Ok(Self::new(ChronoVMSandboxClient::from_env()?))
    }
    /// Access the underlying [`ChronoVMSandboxClient`].
    #[must_use]
    pub fn client(&self) -> &ChronoVMSandboxClient {
        &self.client
    }
}

impl fmt::Debug for ChronoVMExecTool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChronoVMExecTool")
            .field("vm_id", &self.client.vm_id())
            .finish()
    }
}

impl ToolT for ChronoVMExecTool {
    fn name(&self) -> &str {
        "chronovm_exec"
    }

    fn description(&self) -> &str {
        "Execute a shell command in a ChronoVM bare-metal microVM"
    }

    fn args_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "command": {
                    "type": "string",
                    "description": "Shell command to execute"
                }
            },
            "required": ["command"]
        })
    }
}

#[async_trait]
impl ToolRuntime for ChronoVMExecTool {
    async fn execute(&self, args: serde_json::Value) -> Result<serde_json::Value, ToolCallError> {
        let command = args
            .get("command")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                ToolCallError::RuntimeError("missing 'command' argument".into())
            })?;

        let wrapped = format!(
            "({command})\n__rc=$?; printf '\\n{AA_EXIT_PREFIX}%s\\n' \"$__rc\""
        );
        let vm_id = self.client.ensure_vm().await?;
        let (_, stdout, exit_code) = self.client.exec_in_vm(&vm_id, &wrapped).await?;

        Ok(serde_json::json!({
            "stdout": stdout,
            "exit_code": exit_code
        }))
    }
}

/// Tool that executes Python/Rust/JavaScript code in a ChronoVM sandbox.
pub struct ChronoVMRunCodeTool {
    client: ChronoVMSandboxClient,
}

impl ChronoVMRunCodeTool {
    /// Build a run-code tool with an explicit client.
    #[must_use]
    pub fn new(client: ChronoVMSandboxClient) -> Self {
        Self { client }
    }

    /// Build a run-code tool from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates client construction errors.
    pub fn from_env() -> Result<Self, ToolCallError> {
        Ok(Self::new(ChronoVMSandboxClient::from_env()?))
    }
    /// Access the underlying [`ChronoVMSandboxClient`].
    #[must_use]
    pub fn client(&self) -> &ChronoVMSandboxClient {
        &self.client
    }
}

impl fmt::Debug for ChronoVMRunCodeTool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChronoVMRunCodeTool")
            .field("vm_id", &self.client.vm_id())
            .finish()
    }
}

impl ToolT for ChronoVMRunCodeTool {
    fn name(&self) -> &str {
        "chronovm_run_code"
    }

    fn description(&self) -> &str {
        "Execute Python, Rust, or JavaScript code in a ChronoVM microVM"
    }

    fn args_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "language": {
                    "type": "string",
                    "enum": ["python", "rust", "javascript", "typescript"],
                    "description": "Programming language"
                },
                "code": {
                    "type": "string",
                    "description": "Source code to execute"
                }
            },
            "required": ["language", "code"]
        })
    }
}

#[async_trait]
impl ToolRuntime for ChronoVMRunCodeTool {
    async fn execute(&self, args: serde_json::Value) -> Result<serde_json::Value, ToolCallError> {
        let language = args
            .get("language")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                ToolCallError::RuntimeError("missing 'language' argument".into())
            })?;
        let code = args
            .get("code")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                ToolCallError::RuntimeError("missing 'code' argument".into())
            })?;

        let invocation = match language {
            "python" => format!("python3 -c {}", shell_quote(code)),
            "javascript" | "typescript" => format!("node -e {}", shell_quote(code)),
            "rust" => {
                format!(
                    "__src=$(mktemp --suffix=.rs); cat > \"$__src\" <<'__AA_EOF__'\n{}\n__AA_EOF__\n\
                     __bin=$(mktemp); rustc -O -o \"$__bin\" \"$__src\" && \"$__bin\"; rc=$?; \
                     rm -f \"$__src\" \"$__bin\"; exit $rc",
                    code
                )
            }
            _ => {
                return Err(ToolCallError::RuntimeError(
                    format!("unsupported language: {language}").into(),
                ));
            }
        };

        let command = format!(
            "({invocation})\n__rc=$?; printf '\\n{AA_EXIT_PREFIX}%s\\n' \"$__rc\""
        );

        let vm_id = self.client.ensure_vm().await?;
        let (_, stdout, exit_code) = self.client.exec_in_vm(&vm_id, &command).await?;

        Ok(serde_json::json!({
            "stdout": stdout,
            "exit_code": exit_code
        }))
    }
}

/// Tool that checkpoints and forks ChronoVM sandboxes.
pub struct ChronoVMCheckpointForkTool {
    client: ChronoVMSandboxClient,
}

impl ChronoVMCheckpointForkTool {
    /// Build a checkpoint-fork tool with an explicit client.
    #[must_use]
    pub fn new(client: ChronoVMSandboxClient) -> Self {
        Self { client }
    }

    /// Build a checkpoint-fork tool from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates client construction errors.
    pub fn from_env() -> Result<Self, ToolCallError> {
        Ok(Self::new(ChronoVMSandboxClient::from_env()?))
    }
    /// Access the underlying [`ChronoVMSandboxClient`].
    #[must_use]
    pub fn client(&self) -> &ChronoVMSandboxClient {
        &self.client
    }
}

impl fmt::Debug for ChronoVMCheckpointForkTool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChronoVMCheckpointForkTool")
            .field("vm_id", &self.client.vm_id())
            .finish()
    }
}

impl ToolT for ChronoVMCheckpointForkTool {
    fn name(&self) -> &str {
        "chronovm_checkpoint_fork"
    }

    fn description(&self) -> &str {
        "Take a checkpoint of a ChronoVM sandbox or fork from a checkpoint"
    }

    fn args_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["checkpoint", "fork"],
                    "description": "Action to perform"
                },
                "checkpoint_id": {
                    "type": "string",
                    "description": "Checkpoint ID (required for fork action)"
                },
                "label": {
                    "type": "string",
                    "description": "Optional label for checkpoint"
                }
            },
            "required": ["action"]
        })
    }
}

#[async_trait]
impl ToolRuntime for ChronoVMCheckpointForkTool {
    async fn execute(&self, args: serde_json::Value) -> Result<serde_json::Value, ToolCallError> {
        let action = args
            .get("action")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                ToolCallError::RuntimeError("missing 'action' argument".into())
            })?;

        match action {
            "checkpoint" => {
                let label = args.get("label").and_then(|v| v.as_str());
                let ckpt_id = self.client.checkpoint(label).await?;
                Ok(serde_json::json!({
                    "checkpoint_id": ckpt_id
                }))
            }
            "fork" => {
                let checkpoint_id = args
                    .get("checkpoint_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        ToolCallError::RuntimeError(
                            "missing 'checkpoint_id' argument for fork action".into(),
                        )
                    })?;
                let forked = self.client.fork(checkpoint_id).await?;
                Ok(serde_json::json!({
                    "status": "forked",
                    "checkpoint_id": checkpoint_id,
                    "vm_id": forked.vm_id()
                }))
            }
            _ => Err(ToolCallError::RuntimeError(
                format!("unsupported action: {action}").into(),
            )),
        }
    }
}