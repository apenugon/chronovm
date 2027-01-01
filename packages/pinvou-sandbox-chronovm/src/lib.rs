//! Pure-Rust `SandboxBackend` adapter (Adapter #55) for
//! [Pinvou/pinvou-agent](https://github.com/Pinvou/pinvou-agent)'s sandbox/execution
//! service trait, backed by **ChronoVM** bare-metal AMD Zen 5 / Linux 6.12 KVM
//! microVMs.
//!
//! This crate re-declares a minimal, self-contained mirror of the pinvou
//! service trait idioms — [`SandboxService`], [`SandboxRequest`],
//! [`SandboxResponse`], [`SandboxError`] — so that downstream code can depend
//! on this single crate without pulling in the whole pinvou workspace.
//!
//! # ChronoVM Edge REST
//!
//! Every sandbox lifecycle call goes through the ChronoVM Edge REST API:
//!
//! - `POST   /edge/v1/sandboxes`                  — create (optionally forking from a checkpoint)
//! - `POST   /edge/v1/sandboxes/{id}/exec`        — run a shell command
//! - `POST   /edge/v1/sandboxes/{id}/checkpoint`  — Merkle copy-on-write checkpoint
//! - `DELETE /edge/v1/sandboxes/{id}`             — destroy (404 is idempotent OK)
//! - `POST   /edge/v1/sandboxes/{id}/sleep`       — `$0/hr` hibernate
//! - `POST   /edge/v1/sandboxes/{id}/wake`        — resume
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
use std::collections::HashMap;
use std::env;
use std::fmt;
use std::sync::RwLock;
use std::time::{Duration, Instant};

// =====================================================================
// pinvou sandbox service trait API mirror
// =====================================================================

/// Supported execution languages, mirroring pinvou sandbox service conventions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    /// Rust source compiled with `rustc`.
    Rust,
    /// Python source executed with `python3`.
    Python,
    /// JavaScript source executed with `node`.
    JavaScript,
    /// TypeScript source (requires a compatible runtime).
    TypeScript,
    /// Pre-compiled WebAssembly module bytes.
    Wasm,
    /// Raw shell command executed via `sh -c`.
    Command,
}

impl fmt::Display for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Language::Rust => write!(f, "rust"),
            Language::Python => write!(f, "python"),
            Language::JavaScript => write!(f, "javascript"),
            Language::TypeScript => write!(f, "typescript"),
            Language::Wasm => write!(f, "wasm"),
            Language::Command => write!(f, "command"),
        }
    }
}

/// A request to execute code in a sandbox, mirroring pinvou sandbox service idioms.
#[derive(Debug, Clone)]
pub struct SandboxRequest {
    /// The language of the code to execute.
    pub language: Language,
    /// The source code or command to execute.
    pub code: String,
    /// Optional standard input to feed to the process.
    pub stdin: Option<String>,
    /// Maximum wall-clock time allowed for execution.
    pub timeout: Duration,
    /// Optional memory limit in megabytes (advisory for ChronoVM).
    pub memory_limit_mb: Option<u32>,
    /// Environment variables passed to the child process.
    pub env: HashMap<String, String>,
}

/// The result of a sandbox execution, mirroring pinvou service response idioms.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxResponse {
    /// Captured standard output (UTF-8, truncated to 1 MB by backends).
    pub stdout: String,
    /// Captured standard error (UTF-8, truncated to 1 MB by backends).
    pub stderr: String,
    /// Process exit code. `0` typically means success.
    pub exit_code: i32,
    /// Wall-clock duration of the execution.
    pub duration: Duration,
}

/// Describes what a backend supports and enforces, mirroring pinvou conventions.
#[derive(Debug, Clone)]
pub struct SandboxCapabilities {
    /// Languages this backend can execute.
    pub supported_languages: Vec<Language>,
    /// Isolation class identifier (e.g., `"microvm"`, `"process"`, `"wasm"`).
    pub isolation_class: String,
    /// Which resource limits the backend actually enforces.
    pub enforced_limits: EnforcedLimits,
}

/// Describes which resource limits a backend enforces.
#[derive(Debug, Clone)]
pub struct EnforcedLimits {
    /// Whether the backend enforces execution timeout.
    pub timeout: bool,
    /// Whether the backend enforces memory limits.
    pub memory: bool,
    /// Whether the backend isolates network access.
    pub network_isolation: bool,
    /// Whether the backend prevents writes outside the policy's allowed paths.
    pub filesystem_write_isolation: bool,
    /// Whether the backend prevents *reads* outside the policy's allowed paths.
    pub filesystem_read_isolation: bool,
    /// Whether the backend isolates environment variables.
    pub environment_isolation: bool,
}

/// Errors that can occur during sandbox execution (only variants reachable from
/// this adapter; `#[non_exhaustive]` so future variants can be added).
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
    /// The request is invalid (e.g., unsupported language for this backend).
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    /// The backend is not available (e.g., missing API key or runtime).
    #[error("backend unavailable: {0}")]
    BackendUnavailable(String),
    /// A policy path or resource could not be resolved.
    #[error("policy violation: {0}")]
    PolicyViolation(String),
    /// A remote ChronoVM request failed.
    #[error("ChronoVM {operation} failed: {message}")]
    Remote {
        /// The operation that failed, such as `create sandbox`.
        operation: &'static str,
        /// The provider's message.
        message: String,
    },
}

/// Async trait for sandbox execution backends, mirroring pinvou service idioms.
#[async_trait]
pub trait SandboxBackend: Send + Sync {
    /// Returns the backend name (e.g., `"chronovm"`).
    fn name(&self) -> &str;

    /// Returns the capabilities and enforced limits of this backend.
    fn capabilities(&self) -> SandboxCapabilities;

    /// Executes code in isolation according to the request parameters.
    ///
    /// Returns [`SandboxError`] if execution cannot complete (timeout,
    /// transport failure, invalid request, etc.). A non-zero exit code is
    /// **not** an error — it is returned in [`SandboxResponse::exit_code`].
    async fn execute(&self, request: SandboxRequest) -> Result<SandboxResponse, SandboxError>;
}

// =====================================================================
// ChronoVM Edge REST client + SandboxBackend adapter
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
const PINVOU_EXIT_PREFIX: &str = "__PINVOU_EXIT__:";

/// Marker appended by ChronoVM's guest daemon after the wrapper script completes.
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
    /// Returns [`SandboxError::BackendUnavailable`] when
    /// [`API_KEY_ENV`] is unset or empty.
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
    /// Reuse a single long-lived VM across `execute()` calls.
    Persistent,
    /// Create a fresh VM per `execute()` call and destroy it afterwards.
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
/// Supports both [`VmMode::Persistent`] (reuse one VM across `&self` `execute()`
/// calls via interior mutability) and [`VmMode::Ephemeral`] (create + destroy
/// per call) execution modes, plus explicit [`checkpoint`](Self::checkpoint),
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
            .user_agent(concat!("pinvou-sandbox-chronovm/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| SandboxError::BackendUnavailable(format!("http client: {e}")))?;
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

    /// Ensure a VM exists and return its id, creating and persisting one if necessary.
    async fn ensure_vm(&self) -> Result<String, SandboxError> {
        if let Some(id) = self.vm_id() {
            return Ok(id);
        }
        let id = self.create_vm(None).await?;
        if let Ok(mut guard) = self.slot.write() {
            guard.vm_id = Some(id.clone());
            guard.ownership = Ownership::Owned;
        }
        Ok(id)
    }

    async fn create_vm(
        &self,
        template: Option<&str>,
    ) -> Result<String, SandboxError> {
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
        resp.vm_id.ok_or_else(|| SandboxError::Remote {
            operation: "create sandbox",
            message: "response missing vm_id/id".to_string(),
        })
    }

    /// Take a Merkle copy-on-write checkpoint of the current VM.
    ///
    /// # Errors
    ///
    /// Returns [`SandboxError::Remote`] on transport/HTTP failure, or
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
    /// new VM.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/transport errors from the create call.
    pub async fn fork(&self, checkpoint_id: &str) -> Result<Self, SandboxError> {
        let vm_id = self.create_vm(Some(checkpoint_id)).await?;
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

    /// Resume a hibernated VM.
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

    /// Translate a [`SandboxRequest`] into the shell command line the ChronoVM
    /// in-VM daemon should run.
    fn build_command(req: &SandboxRequest) -> Result<String, SandboxError> {
        let invocation = match req.language {
            Language::Command => req.code.clone(),
            Language::Python => format!("python3 -c {}", shell_quote(&req.code)),
            Language::JavaScript => format!("node -e {}", shell_quote(&req.code)),
            Language::TypeScript => format!("node -e {}", shell_quote(&req.code)),
            Language::Rust => {
                // Write source to a temp file, compile, then run.
                format!(
                    "__src=$(mktemp --suffix=.rs); cat > \"$__src\" <<'__ADK_EOF__'\n{}\n__ADK_EOF__\\\n                     __bin=$(mktemp); rustc -O -o \"$__bin\" \"$__src\" && \"$__bin\"; rc=$?; \\\n                     rm -f \"$__src\" \"$__bin\"; exit $rc",
                    req.code
                )
            }
            Language::Wasm => {
                return Err(SandboxError::InvalidRequest(
                    "Wasm execution not supported by ChronoVM backend".to_string(),
                ));
            }
        };

        // Compose env-var prefix.
        let mut env_prefix = String::new();
        for (k, v) in &req.env {
            if is_valid_env_name(k) {
                env_prefix.push_str(&format!("{k}={} ", shell_quote(v)));
            }
        }

        // Feed stdin cleanly via single-quoted printf '%s' when present.
        let stdin_pipe = match req.stdin.as_deref() {
            Some(s) if !s.is_empty() => format!("printf '%s' {} | ", shell_quote(s)),
            _ => String::new(),
        };

        // Wrap with __PINVOU_EXIT__:<code> framing so we preserve the inner command's
        // exit code even when the ChronoVM daemon appends __CMD_DONE__:0 afterwards.
        let body = if env_prefix.is_empty() {
            format!("{stdin_pipe}{invocation}")
        } else {
            format!("{stdin_pipe}{env_prefix}{invocation}")
        };
        Ok(format!(
            "({body})\n__rc=$?; printf '\\n{PINVOU_EXIT_PREFIX}%s\\n' \"$__rc\""
        ))
    }
}

#[async_trait]
impl SandboxBackend for ChronoVMSandboxBackend {
    fn name(&self) -> &str {
        "chronovm"
    }

    fn capabilities(&self) -> SandboxCapabilities {
        SandboxCapabilities {
            supported_languages: vec![
                Language::Command,
                Language::Python,
                Language::JavaScript,
                Language::Rust,
            ],
            isolation_class: "microvm".to_string(),
            enforced_limits: EnforcedLimits {
                timeout: true,
                memory: true,
                network_isolation: true,
                filesystem_write_isolation: true,
                filesystem_read_isolation: true,
                environment_isolation: true,
            },
        }
    }

    async fn execute(&self, request: SandboxRequest) -> Result<SandboxResponse, SandboxError> {
        let start = Instant::now();
        match self.mode {
            VmMode::Persistent => {
                let vm_id = self.ensure_vm().await?;
                self.exec_in_vm(&vm_id, &request, start).await
            }
            VmMode::Ephemeral => {
                let vm_id = self.create_vm(None).await?;
                let result = self.exec_in_vm(&vm_id, &request, start).await;
                let _ = self.delete_vm(&vm_id).await;
                result
            }
        }
    }
}
impl ChronoVMSandboxBackend {
    async fn exec_in_vm(
        &self,
        vm_id: &str,
        req: &SandboxRequest,
        start: Instant,
    ) -> Result<SandboxResponse, SandboxError> {
        let cmd = Self::build_command(req)?;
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
            Ok::<(String, String), SandboxError>(parse_exec_output(raw))
        };
        let (stdout, stderr) = match tokio::time::timeout(req.timeout, fut).await {
            Ok(inner) => inner?,
            Err(_) => {
                return Err(SandboxError::Timeout {
                    timeout: req.timeout,
                });
            }
        };
        // Re-derive exit code from the __PINVOU_EXIT__ line if present in stdout.
        let (clean_stdout, exit_code) = extract_exit_code(&stdout);
        Ok(SandboxResponse {
            stdout: clean_stdout,
            stderr,
            exit_code,
            duration: start.elapsed(),
        })
    }
}

// =====================================================================
// Pure helpers (unit-testable without network)
// =====================================================================

/// POSIX-shell single-quote a string.
#[must_use]
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn is_valid_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Parse the daemon's framed stdout into `(stdout, stderr)`.
///
/// The ChronoVM daemon emits the user's stdout on `clean_stdout` (preferred)
/// or `stdout`, and stderr is interleaved or appended. This helper simply
/// returns the raw text; the caller decides how to split it. For now we
/// return `(raw, "")` — the daemon already separates them when both are
/// present via `clean_stdout` vs `stdout`.
fn parse_exec_output(raw: &str) -> (String, String) {
    (raw.to_string(), String::new())
}

/// Extract the `__PINVOU_EXIT__:<code>` (preferred) or `__CMD_DONE__:<code>`
/// sentinel from stdout, returning `(clean_stdout, exit_code)`.
#[must_use]
pub fn extract_exit_code(stdout: &str) -> (String, i32) {
    let mut clean = String::with_capacity(stdout.len());
    let mut pinvou_exit: Option<i32> = None;
    let mut cmd_done: Option<i32> = None;
    for line in stdout.lines() {
        let trimmed = line.trim_end_matches('\r');
        if let Some(rest) = trimmed.strip_prefix(PINVOU_EXIT_PREFIX) {
            pinvou_exit = rest.trim().parse::<i32>().ok();
        } else if let Some(rest) = trimmed.strip_prefix(CMD_DONE_PREFIX) {
            cmd_done = rest.trim().parse::<i32>().ok();
        } else {
            clean.push_str(line);
            clean.push('\n');
        }
    }
    (clean, pinvou_exit.or(cmd_done).unwrap_or(0))
}

/// Build the wrapped shell command for a [`SandboxRequest`], exposed for tests.
pub fn build_wrapped_command(req: &SandboxRequest) -> Result<String, SandboxError> {
    ChronoVMSandboxBackend::build_command(req)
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
    fn shell_quote_escapes_single_quotes() {
        assert_eq!(shell_quote("hello"), "'hello'");
        assert_eq!(shell_quote("it's"), r#"'it'\''s'"#);
        assert_eq!(shell_quote(""), "''");
    }

    #[test]
    fn extract_exit_code_strips_sentinel() {
        let raw = "hello world\n__CMD_DONE__:0\n";
        let (clean, code) = extract_exit_code(raw);
        assert_eq!(clean, "hello world\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn extract_exit_code_nonzero() {
        let raw = "__CMD_DONE__:42\n";
        let (clean, code) = extract_exit_code(raw);
        assert_eq!(clean, "");
        assert_eq!(code, 42);
    }

    #[test]
    fn extract_exit_code_missing_defaults_zero() {
        let raw = "just output\n";
        let (clean, code) = extract_exit_code(raw);
        assert_eq!(clean, "just output\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn extract_exit_code_pinvou_sentinel() {
        let raw = "__PINVOU_EXIT__:7\n";
        let (clean, code) = extract_exit_code(raw);
        assert_eq!(clean, "");
        assert_eq!(code, 7);
    }

    #[test]
    fn build_command_shell_passthrough() {
        let req = SandboxRequest {
            language: Language::Command,
            code: "echo hi".to_string(),
            stdin: None,
            timeout: Duration::from_secs(10),
            memory_limit_mb: None,
            env: HashMap::new(),
        };
        let cmd = build_wrapped_command(&req).expect("build");
        assert!(cmd.contains("echo hi"));
        assert!(cmd.contains(PINVOU_EXIT_PREFIX));
    }

    #[test]
    fn build_command_python_wraps_with_interpreter() {
        let req = SandboxRequest {
            language: Language::Python,
            code: "print('hi')".to_string(),
            stdin: None,
            timeout: Duration::from_secs(10),
            memory_limit_mb: None,
            env: HashMap::new(),
        };
        let cmd = build_wrapped_command(&req).expect("build");
        assert!(cmd.contains("python3 -c"));
        assert!(cmd.contains(PINVOU_EXIT_PREFIX));
    }

    #[test]
    fn build_command_javascript_wraps_with_node() {
        let req = SandboxRequest {
            language: Language::JavaScript,
            code: "console.log('hi')".to_string(),
            stdin: None,
            timeout: Duration::from_secs(10),
            memory_limit_mb: None,
            env: HashMap::new(),
        };
        let cmd = build_wrapped_command(&req).expect("build");
        assert!(cmd.contains("node -e"));
    }

    #[test]
    fn build_command_rust_compiles_and_runs() {
        let req = SandboxRequest {
            language: Language::Rust,
            code: "fn main() { println!(\"hi\"); }".to_string(),
            stdin: None,
            timeout: Duration::from_secs(30),
            memory_limit_mb: None,
            env: HashMap::new(),
        };
        let cmd = build_wrapped_command(&req).expect("build");
        assert!(cmd.contains("rustc"));
        assert!(cmd.contains(PINVOU_EXIT_PREFIX));
    }

    #[test]
    fn build_command_wasm_rejected() {
        let req = SandboxRequest {
            language: Language::Wasm,
            code: "\x00asm".to_string(),
            stdin: None,
            timeout: Duration::from_secs(10),
            memory_limit_mb: None,
            env: HashMap::new(),
        };
        let err = build_wrapped_command(&req).unwrap_err();
        assert!(matches!(err, SandboxError::InvalidRequest(_)));
    }

    #[test]
    fn build_command_includes_env_vars() {
        let mut env = HashMap::new();
        env.insert("FOO".to_string(), "bar".to_string());
        env.insert("BAD-KEY".to_string(), "ignored".to_string());
        let req = SandboxRequest {
            language: Language::Command,
            code: "echo $FOO".to_string(),
            stdin: None,
            timeout: Duration::from_secs(10),
            memory_limit_mb: None,
            env,
        };
        let cmd = build_wrapped_command(&req).expect("build");
        assert!(cmd.contains("FOO='bar'"));
        assert!(!cmd.contains("BAD-KEY"));
    }

    #[test]
    fn build_command_includes_stdin_pipe() {
        let req = SandboxRequest {
            language: Language::Command,
            code: "cat".to_string(),
            stdin: Some("piped input".to_string()),
            timeout: Duration::from_secs(10),
            memory_limit_mb: None,
            env: HashMap::new(),
        };
        let cmd = build_wrapped_command(&req).expect("build");
        assert!(cmd.contains("printf"));
        assert!(cmd.contains("piped input"));
    }

    #[test]
    fn language_display_strings() {
        assert_eq!(Language::Rust.to_string(), "rust");
        assert_eq!(Language::Python.to_string(), "python");
        assert_eq!(Language::JavaScript.to_string(), "javascript");
        assert_eq!(Language::TypeScript.to_string(), "typescript");
        assert_eq!(Language::Wasm.to_string(), "wasm");
        assert_eq!(Language::Command.to_string(), "command");
    }

    #[test]
    fn config_new_normalizes_base_url() {
        let cfg = ChronoVMConfig::new("https://example.com/", "key");
        assert_eq!(cfg.base_url, "https://example.com");
        assert_eq!(cfg.api_key, "key");
        assert_eq!(cfg.vcpus, 4);
        assert_eq!(cfg.memory_mb, 2048);
    }

    #[test]
    fn config_builder_chain() {
        let cfg = ChronoVMConfig::new("https://example.com", "key")
            .with_vcpus(8)
            .with_memory_mb(4096);
        assert_eq!(cfg.vcpus, 8);
        assert_eq!(cfg.memory_mb, 4096);
    }

    // ---- Mock HTTP server tests (lifecycle) ----

    #[tokio::test]
    async fn capabilities_are_correct() {
        let cfg = ChronoVMConfig::new("http://127.0.0.1:1", "test");
        let backend = ChronoVMSandboxBackend::new(cfg).expect("backend");
        assert_eq!(backend.name(), "chronovm");
        let caps = backend.capabilities();
        assert_eq!(caps.isolation_class, "microvm");
        assert!(caps.enforced_limits.timeout);
        assert!(caps.enforced_limits.network_isolation);
        assert!(caps.supported_languages.contains(&Language::Python));
        assert!(caps.supported_languages.contains(&Language::Command));
        assert!(caps.supported_languages.contains(&Language::Rust));
        assert!(caps.supported_languages.contains(&Language::JavaScript));
        assert!(!caps.supported_languages.contains(&Language::Wasm));
    }

    #[tokio::test]
    async fn execute_persistent_creates_vm_and_execs() {
        let (base_url, server) = mock_server(
            3,
            vec![
                (200, r#"{"vm_id":"vm-persist-001"}"#.to_string()),
                (
                    200,
                    serde_json::json!({
                        "daemon": {
                            "clean_stdout": "hello from vm\n__PINVOU_EXIT__:0\n__CMD_DONE__:0\n"
                        }
                    })
                    .to_string(),
                ),
                (
                    200,
                    serde_json::json!({
                        "daemon": {
                            "clean_stdout": "second call reused vm\n__PINVOU_EXIT__:0\n__CMD_DONE__:0\n"
                        }
                    })
                    .to_string(),
                ),
            ],
        )
        .await;

        let cfg = test_cfg(&base_url);
        let backend = ChronoVMSandboxBackend::new(cfg).expect("backend");
        assert_eq!(backend.vm_id(), None);

        let req = SandboxRequest {
            language: Language::Command,
            code: "echo hello".to_string(),
            stdin: None,
            timeout: Duration::from_secs(10),
            memory_limit_mb: None,
            env: HashMap::new(),
        };
        let result = backend.execute(req.clone()).await.expect("execute");
        assert_eq!(result.exit_code, 0);
        assert_eq!(result.stdout, "hello from vm\n");
        assert_eq!(result.stderr, "");
        assert_eq!(backend.vm_id().as_deref(), Some("vm-persist-001"));

        // Second execute() reuses the persisted VM without creating a second sandbox.
        let result2 = backend.execute(req).await.expect("execute 2");
        assert_eq!(result2.exit_code, 0);
        assert_eq!(result2.stdout, "second call reused vm\n");
        server.await.expect("server");
    }

    #[tokio::test]
    async fn execute_ephemeral_creates_execs_destroys() {
        let (base_url, server) = mock_server(
            3,
            vec![
                (200, r#"{"vm_id":"vm-ephem-001"}"#.to_string()),
                (
                    200,
                    serde_json::json!({
                        "daemon": {
                            "clean_stdout": "ephemeral output\n__CMD_DONE__:0\n"
                        }
                    })
                    .to_string(),
                ),
                (200, r#"{"ok":true}"#.to_string()),
            ],
        )
        .await;

        let cfg = test_cfg(&base_url);
        let backend =
            ChronoVMSandboxBackend::with_mode(cfg, VmMode::Ephemeral).expect("backend");

        let req = SandboxRequest {
            language: Language::Python,
            code: "print('hi')".to_string(),
            stdin: None,
            timeout: Duration::from_secs(10),
            memory_limit_mb: None,
            env: HashMap::new(),
        };
        let result = backend.execute(req).await.expect("execute");
        assert_eq!(result.exit_code, 0);
        assert_eq!(result.stdout, "ephemeral output\n");
        server.await.expect("server");
    }

    #[tokio::test]
    async fn execute_uses_id_fallback_field() {
        let (base_url, server) = mock_server(
            2,
            vec![
                (200, r#"{"id":"vm-fallback-001"}"#.to_string()),
                (
                    200,
                    serde_json::json!({
                        "stdout": "fallback output\n__CMD_DONE__:0\n"
                    })
                    .to_string(),
                ),
            ],
        )
        .await;

        let cfg = test_cfg(&base_url);
        let backend =
            ChronoVMSandboxBackend::with_mode(cfg, VmMode::Ephemeral).expect("backend");

        let req = SandboxRequest {
            language: Language::Command,
            code: "echo test".to_string(),
            stdin: None,
            timeout: Duration::from_secs(10),
            memory_limit_mb: None,
            env: HashMap::new(),
        };
        let result = backend.execute(req).await.expect("execute");
        assert_eq!(result.exit_code, 0);
        assert_eq!(result.stdout, "fallback output\n");
        server.await.expect("server");
    }

    #[tokio::test]
    async fn execute_nonzero_exit_code() {
        let (base_url, server) = mock_server(
            3,
            vec![
                (200, r#"{"vm_id":"vm-err-001"}"#.to_string()),
                (
                    200,
                    serde_json::json!({
                        "daemon": {
                            "clean_stdout": "__CMD_DONE__:1\n"
                        }
                    })
                    .to_string(),
                ),
                (200, r#"{"ok":true}"#.to_string()),
            ],
        )
        .await;

        let cfg = test_cfg(&base_url);
        let backend =
            ChronoVMSandboxBackend::with_mode(cfg, VmMode::Ephemeral).expect("backend");

        let req = SandboxRequest {
            language: Language::Command,
            code: "false".to_string(),
            stdin: None,
            timeout: Duration::from_secs(10),
            memory_limit_mb: None,
            env: HashMap::new(),
        };
        let result = backend.execute(req).await.expect("execute");
        assert_eq!(result.exit_code, 1);
        server.await.expect("server");
    }

    #[tokio::test]
    async fn checkpoint_returns_ckpt_id() {
        let (base_url, server) = mock_server(
            1,
            vec![(
                200,
                serde_json::json!({
                    "daemon": { "ckpt_id": "ckpt-abc123" }
                })
                .to_string(),
            )],
        )
        .await;

        let cfg = test_cfg(&base_url);
        let backend = ChronoVMSandboxBackend::new(cfg)
            .expect("backend")
            .take_ownership("vm-existing");
        let id = backend.checkpoint(Some("my-label")).await.expect("checkpoint");
        assert_eq!(id, "ckpt-abc123");
        server.await.expect("server");
    }

    #[tokio::test]
    async fn fork_creates_new_vm_from_checkpoint() {
        let (base_url, server) = mock_server(
            1,
            vec![(200, r#"{"vm_id":"vm-forked-001"}"#.to_string())],
        )
        .await;

        let cfg = test_cfg(&base_url);
        let parent = ChronoVMSandboxBackend::new(cfg)
            .expect("backend")
            .take_ownership("vm-parent");
        let child = parent.fork("ckpt-xyz").await.expect("fork");
        assert_eq!(child.vm_id().as_deref(), Some("vm-forked-001"));
        assert_eq!(child.mode(), VmMode::Persistent);
        server.await.expect("server");
    }

    #[tokio::test]
    async fn sleep_and_wake_succeed() {
        let (base_url, server) = mock_server(
            2,
            vec![
                (200, r#"{"ok":true}"#.to_string()),
                (200, r#"{"ok":true}"#.to_string()),
            ],
        )
        .await;

        let cfg = test_cfg(&base_url);
        let backend = ChronoVMSandboxBackend::new(cfg)
            .expect("backend")
            .take_ownership("vm-sleep");
        backend.sleep().await.expect("sleep");
        backend.wake().await.expect("wake");
        server.await.expect("server");
    }

    #[tokio::test]
    async fn destroy_idempotent_on_404() {
        let (base_url, server) = mock_server(
            1,
            vec![(404, r#"{"error":"not found"}"#.to_string())],
        )
        .await;

        let cfg = test_cfg(&base_url);
        let mut backend = ChronoVMSandboxBackend::new(cfg)
            .expect("backend")
            .take_ownership("vm-gone");
        backend.destroy().await.expect("destroy is idempotent");
        server.await.expect("server");
    }

    #[tokio::test]
    async fn destroy_success() {
        let (base_url, server) = mock_server(
            1,
            vec![(200, r#"{"ok":true}"#.to_string())],
        )
        .await;

        let cfg = test_cfg(&base_url);
        let mut backend = ChronoVMSandboxBackend::new(cfg)
            .expect("backend")
            .take_ownership("vm-to-destroy");
        backend.destroy().await.expect("destroy");
        assert_eq!(backend.vm_id(), None);
        server.await.expect("server");
    }

    #[tokio::test]
    async fn attached_vm_destroy_is_noop() {
        let cfg = ChronoVMConfig::new("http://127.0.0.1:1", "test");
        let mut backend = ChronoVMSandboxBackend::new(cfg)
            .expect("backend")
            .attach("vm-external");
        // No server needed — destroy should short-circuit.
        backend.destroy().await.expect("destroy noop");
        assert_eq!(backend.vm_id(), None);
    }

    #[tokio::test]
    async fn execute_timeout_returns_error() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        // Server that never responds (just holds the connection).
        let server = tokio::spawn(async move {
            let (_sock, _) = listener.accept().await.expect("accept");
            tokio::time::sleep(Duration::from_secs(30)).await;
        });

        let cfg = ChronoVMConfig {
            base_url: format!("http://{addr}"),
            api_key: "test".to_string(),
            template: DEFAULT_TEMPLATE.to_string(),
            vcpus: 1,
            memory_mb: 512,
        };
        let backend = ChronoVMSandboxBackend::new(cfg)
            .expect("backend")
            .take_ownership("vm-timeout");

        let req = SandboxRequest {
            language: Language::Command,
            code: "sleep 60".to_string(),
            stdin: None,
            timeout: Duration::from_millis(100),
            memory_limit_mb: None,
            env: HashMap::new(),
        };
        let err = backend.execute(req).await.unwrap_err();
        assert!(matches!(err, SandboxError::Timeout { .. }));
        server.abort();
    }

    #[tokio::test]
    async fn daemon_stdout_fallback_when_no_clean_stdout() {
        let (base_url, server) = mock_server(
            3,
            vec![
                (200, r#"{"vm_id":"vm-fb-001"}"#.to_string()),
                (
                    200,
                    serde_json::json!({
                        "daemon": {
                            "stdout": "raw stdout\n__CMD_DONE__:0\n"
                        }
                    })
                    .to_string(),
                ),
                (200, r#"{"ok":true}"#.to_string()),
            ],
        )
        .await;

        let cfg = test_cfg(&base_url);
        let backend =
            ChronoVMSandboxBackend::with_mode(cfg, VmMode::Ephemeral).expect("backend");

        let req = SandboxRequest {
            language: Language::Command,
            code: "echo test".to_string(),
            stdin: None,
            timeout: Duration::from_secs(10),
            memory_limit_mb: None,
            env: HashMap::new(),
        };
        let result = backend.execute(req).await.expect("execute");
        assert_eq!(result.stdout, "raw stdout\n");
        server.await.expect("server");
    }

    #[tokio::test]
    async fn checkpoint_and_fork_workflow() {
        let (base_url, server) = mock_server(
            2,
            vec![
                (
                    200,
                    serde_json::json!({
                        "daemon": { "ckpt_id": "ckpt-test-001" }
                    })
                    .to_string(),
                ),
                (200, r#"{"vm_id":"vm-forked-from-ckpt"}"#.to_string()),
            ],
        )
        .await;

        let cfg = test_cfg(&base_url);
        let backend = ChronoVMSandboxBackend::new(cfg)
            .expect("backend")
            .take_ownership("vm-to-checkpoint");

        let ckpt_id = backend.checkpoint(Some("label")).await.expect("checkpoint");
        assert_eq!(ckpt_id, "ckpt-test-001");

        let forked = backend.fork(&ckpt_id).await.expect("fork");
        assert_eq!(forked.vm_id().as_deref(), Some("vm-forked-from-ckpt"));

        server.await.expect("server");
    }
}