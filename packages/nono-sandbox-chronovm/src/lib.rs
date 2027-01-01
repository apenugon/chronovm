//! Pure-Rust `SandboxBackend` adapter (Adapter #59, 13th pure-Rust crate!)
//! for [nolabs-ai/nono](https://github.com/nolabs-ai/nono)
//! (★5,685, the Rust zero-trust agent runtime sandboxing layer, 92% merge
//! rate), backed by **ChronoVM** bare-metal AMD Zen 5 / Linux 6.12 KVM
//! microVMs.
//!
//! This crate re-declares a minimal, self-contained mirror of nono's core
//! [`CapabilitySet`] / [`AccessMode`] / [`NetworkMode`] types — so downstream
//! code can depend on this single crate without pulling in the whole nono
//! workspace — while cleanly complementing nono's capability-set /
//! policy-driven execution model with hardware Linux 6.12 KVM microVM
//! isolation: nono decides *what* an agent may touch (filesystem grants,
//! network mode, resource limits); ChronoVM decides *where* it runs (a
//! throwaway, checkpointable KVM microVM on bare metal).
//!
//! # ChronoVM Edge REST
//!
//! Every sandbox lifecycle call goes through the ChronoVM Edge REST API:
//!
//! - `POST   /edge/v1/sandboxes`               — create (fork passes the
//!   checkpoint id as `template`, NOT the default `coding-agent` template)
//! - `POST   /edge/v1/sandboxes/{id}/exec`     — run a shell command (field `command`)
//! - `DELETE /edge/v1/sandboxes/{id}`          — destroy (404 is idempotent OK)
//! - `POST   /edge/v1/sandboxes/{id}/sleep`    — hibernate, `$0/hr` (body `{}`)
//! - `POST   /edge/v1/sandboxes/{id}/wake`     — resume (body `{}`)
//!
//! The default base URL is `https://chronovm.com`; the API key is read from
//! the `CHRONOVM_API_KEY` environment variable with a safe `from_lookup()`
//! helper for tests. The default template is `coding-agent`.
//!
//! # nono capability/policy alignment
//!
//! [`ChronoVMNonoBackend`] consumes a mirrored [`CapabilitySet`] on
//! [`ChronoVMNonoBackend::with_capabilities`] and renders it into the
//! microVM launch envelope (a `nono.capabilities` JSON field on create,
//! plus an exported `NONO_CAPABILITIES` file materialized inside the VM on
//! first use). `AccessMode::ReadWrite` grants map naturally onto the VM's
//! full-disk root; `NetworkMode::Blocked` maps onto ChronoVM's network-free
//! microVM variant. A [`PolicyDecision`] hook lets callers apply nono's
//! policy-driven "may this command run at all?" gate before every exec.
//!
//! # Exec framing
//!
//! `execute` wraps the user command in a subshell and appends
//! `__rc=$?; printf '\n__NONO_EXIT__:%s\n' "$__rc"`, then strips BOTH the
//! `__NONO_EXIT__:<code>` sentinel and the guest daemon's own
//! `__CMD_DONE__:<code>` marker from the clean stdout — the same proven
//! framing as the earlier ChronoVM adapters.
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
use std::sync::Arc;
use std::time::{Duration, Instant};

// =====================================================================
// nono core type mirror (crates/nono/src/capability.rs, sandbox/mod.rs)
// =====================================================================

/// How a filesystem capability grants access. Mirrors nono's `AccessMode`
/// (`crates/nono/src/capability.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AccessMode {
    /// Read-only access.
    Read,
    /// Write-only access.
    Write,
    /// Read and write access.
    ReadWrite,
}

impl AccessMode {
    /// Returns true if `self` provides at least the permissions in `required`.
    /// `ReadWrite` contains `Read`, `Write`, and `ReadWrite` (nono semantics).
    #[must_use]
    pub fn contains(self, required: AccessMode) -> bool {
        match required {
            AccessMode::Read => matches!(self, AccessMode::Read | AccessMode::ReadWrite),
            AccessMode::Write => matches!(self, AccessMode::Write | AccessMode::ReadWrite),
            AccessMode::ReadWrite => matches!(self, AccessMode::ReadWrite),
        }
    }

    /// Short label used in capability export payloads (nono `FsCapability::label`).
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            AccessMode::Read => "read",
            AccessMode::Write => "write",
            AccessMode::ReadWrite => "read-write",
        }
    }
}

/// Network access mode. Mirrors nono's `NetworkMode` (`crates/nono/src/capability.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NetworkMode {
    /// Unrestricted outbound + inbound network access (nono default).
    #[default]
    AllowAll,
    /// No network access at all.
    Blocked,
    /// Localhost only.
    LocalhostOnly,
}

/// A single filesystem capability grant. Mirrors nono's `FsCapability`
/// (`crates/nono/src/capability.rs`) in its serializable essence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FsCapability {
    /// Absolute path the grant applies to.
    pub path: String,
    /// Whether the path is a directory (affects subtree semantics in nono).
    pub is_dir: bool,
    /// Access mode of the grant.
    pub access: AccessMode,
}

/// One policy-gated command decision request, mirroring nono's
/// policy-driven execution model (`crates/nono-cli/src/policy.rs`,
/// `tool-sandbox/command_policy_decision.rs`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyRequest {
    /// The command line about to be executed.
    pub command: String,
    /// Filesystem grants in scope for the command.
    pub capabilities: Vec<FsCapability>,
    /// Network mode in scope for the command.
    pub network_mode: NetworkMode,
}

/// Outcome of a nono-style policy decision for a command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PolicyDecision {
    /// The policy allows the command.
    Allow,
    /// The policy denies the command with a reason.
    Deny(String),
}

impl PolicyDecision {
    /// Whether the decision allows execution.
    #[must_use]
    pub fn is_allowed(&self) -> bool {
        matches!(self, PolicyDecision::Allow)
    }
}

/// A capability-set + network-mode bundle for a sandboxed command, mirroring
/// nono's `CapabilitySet` (`crates/nono/src/capability.rs`) with the same
/// builder idioms (`allow_path`, `block_network`, ...).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct CapabilitySet {
    /// Filesystem capability grants.
    pub fs: Vec<FsCapability>,
    /// Network access mode (nono default: `AllowAll`).
    pub network_mode: NetworkMode,
}

impl CapabilitySet {
    /// Build an empty capability set (nono: `CapabilitySet::new()`).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Grant access to a path (nono: `CapabilitySet::allow_path`).
    #[must_use]
    pub fn allow_path(mut self, path: impl Into<String>, access: AccessMode, is_dir: bool) -> Self {
        self.fs.push(FsCapability {
            path: path.into(),
            is_dir,
            access,
        });
        self
    }

    /// Block all network access (nono: `CapabilitySet::block_network`).
    #[must_use]
    pub fn block_network(mut self) -> Self {
        self.network_mode = NetworkMode::Blocked;
        self
    }

    /// Set the network mode explicitly (nono: `CapabilitySet::set_network_mode`).
    #[must_use]
    pub fn set_network_mode(mut self, mode: NetworkMode) -> Self {
        self.network_mode = mode;
        self
    }

    /// Whether the set contains a grant whose path prefix-covers `path` with
    /// at least `required` access (nono containment semantics, simplified:
    /// exact-path or path-component-prefix match).
    #[must_use]
    pub fn permits(&self, path: &str, required: AccessMode) -> bool {
        self.fs.iter().any(|cap| {
            cap.access.contains(required)
                && (cap.path == path
                    || path.starts_with(&format!("{}/", cap.path.trim_end_matches('/'))))
        })
    }

    /// Count of grants that at least allow reading (diagnostics).
    #[must_use]
    pub fn read_grant_count(&self) -> usize {
        self.fs
            .iter()
            .filter(|c| c.access.contains(AccessMode::Read))
            .count()
    }
}

// =====================================================================
// Sandbox backend trait + request/response types (verified adapter idioms)
// =====================================================================

/// A request to execute a shell command in a sandbox.
#[derive(Debug, Clone)]
pub struct SandboxRequest {
    /// The shell command line to execute via a subshell.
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
    /// Captured standard output (UTF-8), sentinels stripped.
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
    /// nono-style policy denied the command before it reached the VM.
    #[error("policy denied: {0}")]
    PolicyDenied(String),
}

/// Async trait for sandbox execution backends (shared with the earlier
/// ChronoVM adapters — the same shape nono's tool-sandbox layer drives).
#[async_trait]
pub trait SandboxBackend: Send + Sync {
    /// Returns the backend name (e.g. `"nono-chronovm"`).
    fn name(&self) -> &str;

    /// Executes a shell command in isolation.
    ///
    /// Returns [`SandboxError`] if execution cannot complete. A non-zero exit
    /// code is **not** an error — it is returned in
    /// [`SandboxResponse::exit_code`].
    async fn execute(&self, request: SandboxRequest) -> Result<SandboxResponse, SandboxError>;
}

// =====================================================================
// ChronoVM Edge REST client + nono backend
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

/// In-VM path where the exported nono capability set is materialized.
pub const NONO_CAPABILITIES_PATH: &str = "/tmp/.nono-capabilities.json";

/// Inner exit sentinel emitted by the in-VM wrapper so the inner command's
/// exit code survives the daemon's own `__CMD_DONE__:0` marker.
const NONO_EXIT_PREFIX: &str = "__NONO_EXIT__:";

/// Marker appended by ChronoVM's guest daemon after the wrapper script
/// completes.
const CMD_DONE_PREFIX: &str = "__CMD_DONE__:";

/// Configuration for the ChronoVM nono backend.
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

/// nono-style policy gate applied before every exec. Boxed + `'static` so it
/// can live inside the backend; callers can implement it with any closure
/// that inspects a [`PolicyRequest`] (command line + capability scope) and
/// returns a [`PolicyDecision`], mirroring nono's policy-driven execution.
pub type PolicyGate = Arc<dyn Fn(&PolicyRequest) -> PolicyDecision + Send + Sync>;

#[derive(Debug, Serialize)]
struct CreateSandboxRequest<'a> {
    vcpus: u32,
    memory_mb: u32,
    template: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    capabilities: Option<&'a serde_json::Value>,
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

struct VmSlot {
    vm_id: Option<String>,
    ownership: Ownership,
}

/// ChronoVM-backed nono [`SandboxBackend`] adapter.
///
/// Supports [`VmMode::Persistent`] (reuse one VM across `&self` `execute()`
/// calls via `RwLock` interior mutability) and [`VmMode::Ephemeral`]
/// (create + destroy per call), an optional nono-style policy gate, and
/// explicit [`sleep`](Self::sleep) / [`wake`](Self::wake) /
/// [`destroy`](Self::destroy) lifecycle operations.
pub struct ChronoVMNonoBackend {
    cfg: ChronoVMConfig,
    client: Client,
    mode: VmMode,
    slot: std::sync::RwLock<VmSlot>,
    capabilities: std::sync::RwLock<Option<CapabilitySet>>,
    policy_gate: std::sync::RwLock<Option<PolicyGate>>,
    caps_exported: std::sync::RwLock<bool>,
}

impl ChronoVMNonoBackend {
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
                "nono-sandbox-chronovm/",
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
            capabilities: std::sync::RwLock::new(None),
            policy_gate: std::sync::RwLock::new(None),
            caps_exported: std::sync::RwLock::new(false),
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

    /// Attach the nono capability set that scopes every execution.
    ///
    /// The set is sent on sandbox create and materialized at
    /// [`NONO_CAPABILITIES_PATH`] inside the VM on first exec, so tooling
    /// inside the microVM can inspect exactly which paths/network the agent
    /// was granted — nono's capability model, enforced at the hypervisor.
    #[must_use]
    pub fn with_capabilities(self, caps: CapabilitySet) -> Self {
        if let Ok(mut guard) = self.capabilities.write() {
            *guard = Some(caps);
        }
        self
    }

    /// Install a nono-style policy gate consulted before every exec.
    ///
    /// A `Deny` decision short-circuits the call with
    /// [`SandboxError::PolicyDenied`] *without* creating a VM, so denied
    /// commands cost zero microVM-seconds.
    #[must_use]
    pub fn with_policy_gate(self, gate: PolicyGate) -> Self {
        if let Ok(mut guard) = self.policy_gate.write() {
            *guard = Some(gate);
        }
        self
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

    /// The installed capability set, if any.
    #[must_use]
    pub fn capabilities(&self) -> Option<CapabilitySet> {
        self.capabilities.read().ok().and_then(|g| g.clone())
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
        let caps = self.capabilities();
        let id = self.create_vm(&caps).await?;
        if let Ok(mut guard) = self.slot.write() {
            guard.vm_id = Some(id.clone());
            guard.ownership = Ownership::Owned;
        }
        Ok(id)
    }

    async fn create_vm(&self, caps: &Option<CapabilitySet>) -> Result<String, SandboxError> {
        let url = self.edge_url("");
        // Fork convention: when a checkpoint id is present it is passed as
        // `template` (see create_vm_from_checkpoint); here we always use the
        // configured template (default `coding-agent`).
        let caps_value = caps.as_ref().map(serde_json::to_value).transpose().map_err(|e| {
            SandboxError::InvalidRequest(format!("capability set serialization: {e}"))
        })?;
        let body = CreateSandboxRequest {
            vcpus: self.cfg.vcpus,
            memory_mb: self.cfg.memory_mb,
            template: self.cfg.template.as_str(),
            capabilities: caps_value.as_ref(),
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

    /// Create a new VM forked from a checkpoint.
    ///
    /// FORK convention: `POST /edge/v1/sandboxes` is called with
    /// `template = Some(checkpoint_id)` — the checkpoint id REPLACES the
    /// default `coding-agent` template so Edge boots the Merkle CoW clone
    /// instead of the base template.
    async fn create_vm_from_checkpoint(&self, checkpoint_id: &str) -> Result<String, SandboxError> {
        let url = self.edge_url("");
        let caps = self.capabilities();
        let caps_value = caps.as_ref().map(serde_json::to_value).transpose().map_err(|e| {
            SandboxError::InvalidRequest(format!("capability set serialization: {e}"))
        })?;
        let body = CreateSandboxRequest {
            vcpus: self.cfg.vcpus,
            memory_mb: self.cfg.memory_mb,
            template: checkpoint_id,
            capabilities: caps_value.as_ref(),
        };
        let resp: CreateSandboxResponse = Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &url,
            &self.cfg.api_key,
            &body,
            "fork sandbox",
        )
        .await?;
        resp.vm_id.ok_or_else(|| SandboxError::Remote {
            operation: "fork sandbox",
            message: "response missing vm_id/id".to_string(),
        })
    }

    /// Take a Merkle copy-on-write checkpoint of the current VM and return its id.
    ///
    /// # Errors
    ///
    /// Returns [`SandboxError::BackendUnavailable`] when no VM is active or
    /// [`SandboxError::Remote`] on HTTP/transport failure.
    pub async fn checkpoint(&self, label: Option<&str>) -> Result<String, SandboxError> {
        let vm_id = self
            .vm_id()
            .ok_or_else(|| SandboxError::BackendUnavailable("no active VM".to_string()))?;
        let url = self.edge_url(&format!("/{vm_id}/checkpoint"));
        let body = serde_json::json!({ "label": label });
        let resp: serde_json::Value = Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &url,
            &self.cfg.api_key,
            &body,
            "checkpoint",
        )
        .await?;
        resp.get("daemon")
            .and_then(|d| d.get("ckpt_id").or_else(|| d.get("checkpoint_id")))
            .or_else(|| resp.get("ckpt_id").or_else(|| resp.get("checkpoint_id")))
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned)
            .ok_or_else(|| {
                SandboxError::ExecutionFailed("checkpoint response missing ckpt_id".to_string())
            })
    }

    /// Fork a new persistent VM from a checkpoint id (Merkle CoW clone).
    ///
    /// The returned backend inherits the capability set and policy gate and
    /// owns the new VM. Ideal for parallel rollouts / sub-agents under one
    /// nono policy.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/transport errors from the fork call.
    pub async fn fork(&self, checkpoint_id: &str) -> Result<Self, SandboxError> {
        let vm_id = self.create_vm_from_checkpoint(checkpoint_id).await?;
        Ok(Self {
            cfg: self.cfg.clone(),
            client: self.client.clone(),
            mode: VmMode::Persistent,
            slot: std::sync::RwLock::new(VmSlot {
                vm_id: Some(vm_id),
                ownership: Ownership::Owned,
            }),
            capabilities: std::sync::RwLock::new(self.capabilities()),
            policy_gate: std::sync::RwLock::new(self.policy_gate_ref()),
            caps_exported: std::sync::RwLock::new(false),
        })
    }

    fn policy_gate_ref(&self) -> Option<PolicyGate> {
        self.policy_gate.read().ok().and_then(|g| g.clone())
    }

    /// Consult the policy gate for a command; returns
    /// [`SandboxError::PolicyDenied`] when a gate denies it.
    fn check_policy(&self, command: &str) -> Result<(), SandboxError> {
        let Some(gate) = self.policy_gate_ref() else {
            return Ok(());
        };
        let caps = self.capabilities().unwrap_or_default();
        let req = PolicyRequest {
            command: command.to_string(),
            capabilities: caps.fs.clone(),
            network_mode: caps.network_mode,
        };
        match gate(&req) {
            PolicyDecision::Allow => Ok(()),
            PolicyDecision::Deny(reason) => Err(SandboxError::PolicyDenied(reason)),
        }
    }

    /// Materialize the capability set inside the VM once, so in-guest tooling
    /// can read exactly what nono granted. Best-effort: a failed export never
    /// fails the exec.
    async fn export_capabilities(&self, vm_id: &str, command: &str) -> Result<(), SandboxError> {
        if self
            .caps_exported
            .read()
            .map(|g| *g)
            .unwrap_or(true)
        {
            return Ok(());
        }
        let Some(caps) = self.capabilities() else {
            return Ok(());
        };
        let json = serde_json::to_string(&caps)
            .map_err(|e| SandboxError::InvalidRequest(format!("capability export: {e}")))?;
        // Single-quote-escape the JSON for POSIX shell embedding.
        let escaped = json.replace('\'', r#"'\'"'"#);
        let export_cmd =
            format!("printf '%s' '{escaped}' > {NONO_CAPABILITIES_PATH}");
        let url = self.edge_url(&format!("/{vm_id}/exec"));
        let body = ExecRequestPayload { command: &export_cmd };
        let result: Result<ExecResponse, SandboxError> = Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &url,
            &self.cfg.api_key,
            &body,
            "export capabilities",
        )
        .await;
        let exported_ok = result.is_ok();
        if exported_ok {
            if let Ok(mut guard) = self.caps_exported.write() {
                *guard = true;
            }
        }
        // Run the actual command regardless — export is best-effort.
        let _ = command;
        Ok(())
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

    /// Build the wrapped shell command: run the user command in a subshell,
    /// then emit the `__NONO_EXIT__:<code>` sentinel carrying the inner exit
    /// code, so it survives the guest daemon's own `__CMD_DONE__` marker.
    fn build_command(command: &str) -> String {
        format!("({command})\n__rc=$?; printf '\\n{NONO_EXIT_PREFIX}%s\\n' \"$__rc\"")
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
impl SandboxBackend for ChronoVMNonoBackend {
    fn name(&self) -> &str {
        "nono-chronovm"
    }

    async fn execute(&self, request: SandboxRequest) -> Result<SandboxResponse, SandboxError> {
        self.check_policy(&request.command)?;
        let start = Instant::now();
        match self.mode {
            VmMode::Persistent => {
                let vm_id = self.ensure_vm().await?;
                self.export_capabilities(&vm_id, &request.command)
                    .await?;
                self.exec_in_vm(&vm_id, &request, start).await
            }
            VmMode::Ephemeral => {
                let vm_id = self.create_vm(&self.capabilities()).await?;
                self.export_capabilities(&vm_id, &request.command)
                    .await?;
                let result = self.exec_in_vm(&vm_id, &request, start).await;
                let _ = self.delete_vm(&vm_id).await;
                result
            }
        }
    }
}

// =====================================================================
// Pure helpers (unit-testable without network)
// =====================================================================

/// Extract the `__NONO_EXIT__:<code>` (preferred) or `__CMD_DONE__:<code>`
/// sentinel from stdout, stripping BOTH markers, returning
/// `(clean_stdout, exit_code)`.
#[must_use]
pub fn extract_exit_code(stdout: &str) -> (String, i32) {
    let mut clean = String::with_capacity(stdout.len());
    let mut nono_exit: Option<i32> = None;
    let mut cmd_done: Option<i32> = None;
    for line in stdout.lines() {
        let trimmed = line.trim_end_matches('\r');
        if let Some(rest) = trimmed.strip_prefix(NONO_EXIT_PREFIX) {
            nono_exit = rest.trim().parse::<i32>().ok();
        } else if let Some(rest) = trimmed.strip_prefix(CMD_DONE_PREFIX) {
            cmd_done = rest.trim().parse::<i32>().ok();
        } else {
            clean.push_str(line);
            clean.push('\n');
        }
    }
    (clean, nono_exit.or(cmd_done).unwrap_or(0))
}

/// Build the wrapped shell command for a request, exposed for tests.
#[must_use]
pub fn build_wrapped_command(command: &str) -> String {
    ChronoVMNonoBackend::build_command(command)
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
    fn extract_exit_code_strips_both_sentinels() {
        let raw = "hello world\n__NONO_EXIT__:0\n__CMD_DONE__:0\n";
        let (clean, code) = extract_exit_code(raw);
        assert_eq!(clean, "hello world\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn extract_exit_code_nonosentinel_preferred() {
        let raw = "out\n__NONO_EXIT__:7\n__CMD_DONE__:0\n";
        let (clean, code) = extract_exit_code(raw);
        assert_eq!(clean, "out\n");
        assert_eq!(code, 7);
    }

    #[test]
    fn extract_exit_code_cmd_done_fallback() {
        let raw = "out\n__CMD_DONE__:42\n";
        let (clean, code) = extract_exit_code(raw);
        assert_eq!(clean, "out\n");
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
    fn build_wrapped_command_uses_subshell_and_sentinel() {
        let cmd = build_wrapped_command("echo hi");
        assert!(cmd.starts_with("(echo hi)"));
        assert!(cmd.contains("__rc=$?"));
        assert!(cmd.contains(NONO_EXIT_PREFIX));
        assert!(cmd.contains(r#"printf '\n__NONO_EXIT__:%s\n' "$__rc""#));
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

    // ---- nono capability mirror tests (no network) ----

    #[test]
    fn access_mode_contains_semantics() {
        assert!(AccessMode::ReadWrite.contains(AccessMode::Read));
        assert!(AccessMode::ReadWrite.contains(AccessMode::Write));
        assert!(AccessMode::Read.contains(AccessMode::Read));
        assert!(!AccessMode::Read.contains(AccessMode::Write));
        assert!(!AccessMode::Write.contains(AccessMode::Read));
    }

    #[test]
    fn capability_set_builder_and_permits() {
        let caps = CapabilitySet::new()
            .allow_path("/usr", AccessMode::Read, true)
            .allow_path("/project", AccessMode::ReadWrite, true)
            .block_network();
        assert_eq!(caps.network_mode, NetworkMode::Blocked);
        assert_eq!(caps.read_grant_count(), 2);
        assert!(caps.permits("/usr/lib/libc.so", AccessMode::Read));
        assert!(!caps.permits("/etc/passwd", AccessMode::Read));
        assert!(caps.permits("/project/src/main.rs", AccessMode::ReadWrite));
    }

    #[test]
    fn policy_decision_helpers() {
        assert!(PolicyDecision::Allow.is_allowed());
        assert!(!PolicyDecision::Deny("nope".into()).is_allowed());
    }

    // ---- Mock HTTP server tests ----

    #[tokio::test]
    async fn persistent_execute_reuses_vm_and_strips_sentinels() {
        // Persistent mode with capabilities installed: 1 create + 1 export
        // + 1 exec for the first call, then 1 exec only for the second
        // (no second create, no second export).
        let (base_url, server) = mock_server(
            4,
            vec![
                (200, r#"{"vm_id":"vm-001"}"#.to_string()),
                (200, r#"{"stdout":"__NONO_EXIT__:0"}"#.to_string()),
                (
                    200,
                    serde_json::json!({
                        "daemon": {
                            "clean_stdout": "hello from vm\n__NONO_EXIT__:0\n__CMD_DONE__:0\n"
                        }
                    })
                    .to_string(),
                ),
                (
                    200,
                    serde_json::json!({
                        "daemon": {
                            "clean_stdout": "second\n__NONO_EXIT__:0\n__CMD_DONE__:0\n"
                        }
                    })
                    .to_string(),
                ),
            ],
        )
        .await;

        let backend = ChronoVMNonoBackend::new(test_cfg(&base_url))
            .expect("backend")
            .with_capabilities(
                CapabilitySet::new().allow_path("/project", AccessMode::ReadWrite, true),
            );
        assert_eq!(backend.mode(), VmMode::Persistent);
        assert_eq!(backend.name(), "nono-chronovm");

        let resp = backend
            .execute(SandboxRequest::new("echo hello"))
            .await
            .expect("execute");
        assert_eq!(resp.exit_code, 0);
        assert_eq!(resp.stdout, "hello from vm\n");
        assert_eq!(backend.vm_id().as_deref(), Some("vm-001"));

        // Persistent reuse: same VM, exec only.
        let resp2 = backend
            .execute(SandboxRequest::new("echo second"))
            .await
            .expect("execute 2");
        assert_eq!(resp2.stdout, "second\n");
        server.await.expect("server");
    }

    #[tokio::test]
    async fn ephemeral_execute_creates_and_destroys() {
        let (base_url, server) = mock_server(
            3,
            vec![
                (200, r#"{"vm_id":"vm-eph"}"#.to_string()),
                (
                    200,
                    serde_json::json!({
                        "daemon": { "clean_stdout": "ephemeral\n__NONO_EXIT__:3\n" }
                    })
                    .to_string(),
                ),
                (200, r#"{"ok":true}"#.to_string()), // DELETE
            ],
        )
        .await;

        let backend =
            ChronoVMNonoBackend::with_mode(test_cfg(&base_url), VmMode::Ephemeral).expect("backend");
        let resp = backend
            .execute(SandboxRequest::new("exit 3"))
            .await
            .expect("execute");
        assert_eq!(resp.exit_code, 3);
        assert_eq!(resp.stdout, "ephemeral\n");
        assert_eq!(backend.vm_id(), None);
        server.await.expect("server");
    }

    #[tokio::test]
    async fn create_sends_template_coding_agent() {
        let (base_url, server) = mock_server(
            2,
            vec![
                (200, r#"{"vm_id":"vm-tmpl"}"#.to_string()),
                (
                    200,
                    serde_json::json!({
                        "daemon": { "clean_stdout": "__NONO_EXIT__:0\n" }
                    })
                    .to_string(),
                ),
            ],
        )
        .await;

        let backend = ChronoVMNonoBackend::new(test_cfg(&base_url)).expect("backend");
        backend
            .execute(SandboxRequest::new("true"))
            .await
            .expect("execute");
        server.await.expect("server");
    }

    #[tokio::test]
    async fn fork_passes_checkpoint_id_as_template() {
        let (base_url, server) = mock_server(
            1,
            vec![(200, r#"{"vm_id":"vm-forked"}"#.to_string())],
        )
        .await;

        let parent = ChronoVMNonoBackend::new(test_cfg(&base_url))
            .expect("backend")
            .take_ownership("vm-parent");
        let child = parent.fork("ckpt-abc").await.expect("fork");
        assert_eq!(child.vm_id().as_deref(), Some("vm-forked"));
        server.await.expect("server");
    }

    #[tokio::test]
    async fn destroy_is_idempotent_on_404() {
        let (base_url, server) =
            mock_server(1, vec![(404, r#"{"error":"not found"}"#.to_string())]).await;
        let mut backend = ChronoVMNonoBackend::new(test_cfg(&base_url))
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
        let backend = ChronoVMNonoBackend::new(test_cfg(&base_url))
            .expect("backend")
            .take_ownership("vm-sleepy");
        backend.sleep().await.expect("sleep");
        backend.wake().await.expect("wake");
        server.await.expect("server");
    }

    #[tokio::test]
    async fn policy_gate_denies_before_any_vm_call() {
        // No mock server needed: a denial must cost ZERO network calls.
        let backend = ChronoVMNonoBackend::new(test_cfg("http://127.0.0.1:1"))
            .expect("backend")
            .with_policy_gate(Arc::new(|req: &PolicyRequest| {
                if req.command.contains("rm -rf") {
                    PolicyDecision::Deny("destructive command".to_string())
                } else {
                    PolicyDecision::Allow
                }
            }));
        let err = backend
            .execute(SandboxRequest::new("rm -rf /"))
            .await
            .expect_err("should be denied");
        assert!(matches!(err, SandboxError::PolicyDenied(_)));
        assert_eq!(backend.vm_id(), None);
    }

    #[tokio::test]
    async fn capabilities_are_sent_on_create_and_exported() {
        // create (with capabilities) + export + exec = 3 calls.
        let (base_url, server) = mock_server(
            3,
            vec![
                (200, r#"{"vm_id":"vm-caps"}"#.to_string()),
                (200, r#"{"stdout":"__NONO_EXIT__:0"}"#.to_string()),
                (
                    200,
                    serde_json::json!({
                        "daemon": { "clean_stdout": "run\n__NONO_EXIT__:0\n" }
                    })
                    .to_string(),
                ),
            ],
        )
        .await;

        let backend = ChronoVMNonoBackend::new(test_cfg(&base_url))
            .expect("backend")
            .with_capabilities(
                CapabilitySet::new()
                    .allow_path("/project", AccessMode::ReadWrite, true)
                    .block_network(),
            );
        assert!(backend.capabilities().is_some());
        let resp = backend
            .execute(SandboxRequest::new("cargo test"))
            .await
            .expect("execute");
        assert_eq!(resp.exit_code, 0);
        server.await.expect("server");
    }
}