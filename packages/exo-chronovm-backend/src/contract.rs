//! The upstream `exoharness/exo` managed-agents contract, re-declared inline
//! so downstream code can depend on this single crate without pulling in the
//! whole `exoharness/exo` workspace.
//!
//! Mirrors `crates/managed-agents/src/lib.rs`: [`AgentBackend`],
//! [`AgentDefinition`], [`AgentHandle`], [`ThreadOptions`], [`ThreadInfo`],
//! [`SessionId`], [`ExecOutcome`], and the [`BackendError`] taxonomy this
//! crate maps ChronoVM failures onto.
//!
//! # Managed-agent lifecycle
//!
//! The exo runtime drives an arbitrary agent implementation through
//! [`AgentBackend`]. ChronoVM implements it by binding one bare-metal AMD
//! Zen 5 / Linux 6.12 KVM microVM per managed agent:
//!
//! ```text
//! create_managed_agent  -> provision the microVM + export env + mkdir artifacts
//! configure_agent       -> write the initial artifact set (base64 round-trip)
//! configure_thread      -> create/attach a work thread (cwd, harness, timeout)
//! exec_in_agent         -> run one shell command inside the agent's VM
//! end_session           -> park the VM at $0/hr (sleep) or destroy it
//! ```
//!
//! [`ChronoVmAgentBackend`](crate::ChronoVmAgentBackend) additionally exposes
//! the ChronoVM superpowers [`checkpoint_agent`](crate::ChronoVmAgentBackend::checkpoint_agent),
//! [`fork_agent`](crate::ChronoVmAgentBackend::fork_agent),
//! [`sleep_agent`](crate::ChronoVmAgentBackend::sleep_agent),
//! [`wake_agent`](crate::ChronoVmAgentBackend::wake_agent) and
//! [`delete_agent`](crate::ChronoVmAgentBackend::delete_agent).

use std::collections::BTreeMap;
use std::fmt;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::BackendError;

/// The stable name reported by [`ChronoVmAgentBackend`] /
/// [`agent_backend_name`].
pub const CHRONOVM_BACKEND_NAME: &str = "chronovm";

/// Stable class of failure an [`BackendError`] represents.
///
/// Mirrors the upstream `BackendErrorKind` taxonomy so orchestrators can
/// branch on [`BackendError::kind`] without parsing message strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BackendErrorKind {
    /// The caller supplied an invalid definition / spec / handle.
    Invalid,
    /// The request was denied by policy or permissions.
    Denied,
    /// A required dependency or resource was unavailable.
    Unavailable,
    /// The backend does not support the requested operation.
    Unsupported,
    /// A generic failure occurred.
    Failed,
    /// The agent's microVM terminated before the operation completed.
    Terminated,
}

impl fmt::Display for BackendErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid => f.write_str("invalid"),
            Self::Denied => f.write_str("denied"),
            Self::Unavailable => f.write_str("unavailable"),
            Self::Unsupported => f.write_str("unsupported"),
            Self::Failed => f.write_str("failed"),
            Self::Terminated => f.write_str("terminated"),
        }
    }
}

/// Declarative description of a managed agent.
///
/// Mirrors the upstream `AgentDefinition` exactly: the sizing fields map 1:1
/// onto the ChronoVM Edge create payload (`template` / `vcpus` / `mem_mib`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentDefinition {
    /// Human-readable agent name (informational; logged for diagnostics).
    #[serde(default)]
    pub name: String,
    /// ChronoVM sandbox template id. `None` falls back to the backend
    /// config default (`[crate::client::DEFAULT_TEMPLATE]`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    /// vCPU count. `None` / `0` falls back to the backend config default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vcpus: Option<u32>,
    /// Memory in MiB. `None` / `0` falls back to the backend config default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mem_mib: Option<u32>,
    /// Environment variables exported into the agent's microVM shell.
    /// Rendered in deterministic (sorted) order.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// Absolute working directory the agent's threads run in. Created with
    /// `mkdir -p` during provisioning. Defaults to
    /// `[crate::client::DEFAULT_WORKSPACE_DIR]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_dir: Option<String>,
    /// Initial artifacts seeded into the VM by
    /// [`AgentBackend::configure_agent`]. Keys are absolute paths inside the
    /// microVM; values are written verbatim (base64 round-trip).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub artifacts: BTreeMap<String, String>,
}

impl AgentDefinition {
    /// Build a definition with the minimum viable sizing (defaults applied by
    /// the backend) and no env/artifacts.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    /// Builder: set the sandbox template.
    #[must_use]
    pub fn with_template(mut self, template: impl Into<String>) -> Self {
        self.template = Some(template.into());
        self
    }

    /// Builder: set the vCPU count.
    #[must_use]
    pub fn with_vcpus(mut self, vcpus: u32) -> Self {
        self.vcpus = Some(vcpus);
        self
    }

    /// Builder: set the memory (MiB).
    #[must_use]
    pub fn with_mem_mib(mut self, mem_mib: u32) -> Self {
        self.mem_mib = Some(mem_mib);
        self
    }

    /// Builder: add one environment variable.
    #[must_use]
    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.insert(key.into(), value.into());
        self
    }

    /// Builder: set the workspace directory.
    #[must_use]
    pub fn with_workspace_dir(mut self, dir: impl Into<String>) -> Self {
        self.workspace_dir = Some(dir.into());
        self
    }

    /// Builder: add one initial artifact.
    #[must_use]
    pub fn with_artifact(mut self, path: impl Into<String>, content: impl Into<String>) -> Self {
        self.artifacts.insert(path.into(), content.into());
        self
    }

    /// The workspace directory to use, falling back to
    /// [`crate::client::DEFAULT_WORKSPACE_DIR`] when unset or blank.
    ///
    /// A `~`-prefixed path is expanded to `/root`.
    #[must_use]
    pub fn effective_workspace_dir(&self) -> String {
        let raw = self
            .workspace_dir
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        match raw {
            Some(dir) => expand_home(dir),
            None => crate::client::DEFAULT_WORKSPACE_DIR.to_string(),
        }
    }

    /// The template to provision with, falling back to `default`.
    #[must_use]
    pub fn effective_template<'a>(&'a self, default: &'a str) -> &'a str {
        self.template
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(default)
    }

    /// The vCPU count to provision with, falling back to `default` when
    /// unset or zero.
    #[must_use]
    pub fn effective_vcpus(&self, default: u32) -> u32 {
        self.vcpus.filter(|v| *v > 0).unwrap_or(default)
    }

    /// The memory (MiB) to provision with, falling back to `default` when
    /// unset or zero.
    #[must_use]
    pub fn effective_mem_mib(&self, default: u32) -> u32 {
        self.mem_mib.filter(|v| *v > 0).unwrap_or(default)
    }

    /// Render deterministic (BTreeMap-sorted) `export KEY='val' && ...`
    /// preamble lines for this definition's env. Empty when no env is set.
    #[must_use]
    pub fn env_prelude(&self) -> String {
        let mut out = String::new();
        for (k, v) in &self.env {
            if k.trim().is_empty() {
                continue;
            }
            out.push_str(&format!(
                "export {}={} && ",
                crate::client::shell_quote(k),
                crate::client::shell_quote(v)
            ));
        }
        out
    }

    /// Validate the definition before any HTTP request is issued.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError::Invalid`] when:
    /// - the name is empty (after trimming)
    /// - a template value is present but blank
    /// - a workspace dir is present but not absolute
    /// - an artifact path is present but not absolute
    pub fn validate(&self, name: &str) -> Result<(), BackendError> {
        let label = if name.trim().is_empty() {
            &self.name
        } else {
            name
        };
        if label.trim().is_empty() {
            return Err(BackendError::Invalid(
                "agent name must not be empty".to_string(),
            ));
        }
        if self.template.as_deref().is_some_and(|t| t.trim().is_empty()) {
            return Err(BackendError::Invalid(
                "template must not be blank when set".to_string(),
            ));
        }
        if self.vcpus == Some(0) {
            return Err(BackendError::Invalid(
                "vcpus must be > 0 when set".to_string(),
            ));
        }
        if self.mem_mib == Some(0) {
            return Err(BackendError::Invalid(
                "mem_mib must be > 0 when set".to_string(),
            ));
        }
        if let Some(dir) = self.workspace_dir.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            if !dir.starts_with('/') && !dir.starts_with('~') {
                return Err(BackendError::Invalid(format!(
                    "workspace_dir must be absolute or ~-relative: {dir}"
                )));
            }
        }
        for path in self.artifacts.keys() {
            if !path.starts_with('/') {
                return Err(BackendError::Invalid(format!(
                    "artifact path must be absolute: {path}"
                )));
            }
        }
        Ok(())
    }
}

/// Expand a leading `~` to `/root` inside the microVM.
fn expand_home(path: &str) -> String {
    if path == "~" {
        return "/root".to_string();
    }
    if let Some(rest) = path.strip_prefix("~/") {
        return format!("/root/{rest}");
    }
    path.to_string()
}

/// Opaque handle to a provisioned managed agent.
///
/// Mirrors the upstream `AgentHandle` exactly. `sandbox_id` is the ChronoVM
/// Edge public sandbox id and is what every superpower call targets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentHandle {
    /// Backend-assigned opaque id (equals `sandbox_id` for ChronoVM).
    pub id: String,
    /// Human-readable agent name supplied at creation.
    pub name: String,
    /// URL/registry-safe slug supplied at creation.
    pub slug: String,
    /// ChronoVM Edge public sandbox id backing this agent.
    pub sandbox_id: String,
}

impl AgentHandle {
    /// Build a handle for a freshly provisioned sandbox.
    ///
    /// `id` and `sandbox_id` are set to the same public sandbox id: on
    /// ChronoVM there is exactly one VM per agent, so the sandbox id *is* the
    /// stable handle id.
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        slug: impl Into<String>,
        sandbox_id: impl Into<String>,
    ) -> Self {
        let sandbox_id = sandbox_id.into();
        Self {
            id: sandbox_id.clone(),
            name: name.into(),
            slug: slug.into(),
            sandbox_id,
        }
    }

    /// Whether this handle points at a live sandbox id.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        !self.id.trim().is_empty() && !self.sandbox_id.trim().is_empty()
    }

    /// Derive a URL-safe slug from `raw`: lowercase, non-alphanumerics
    /// collapsed to `-`, trimmed of leading/trailing `-`, and truncated to
    /// 63 bytes with a trailing `-` trimmed. Empty input becomes `agent`.
    #[must_use]
    pub fn derive_slug(raw: &str) -> String {
        let mut out = String::with_capacity(raw.len());
        for ch in raw.chars() {
            if ch.is_ascii_alphanumeric() {
                out.push(ch.to_ascii_lowercase());
            } else {
                out.push('-');
            }
        }
        while out.starts_with('-') {
            out.remove(0);
        }
        while out.ends_with('-') {
            out.pop();
        }
        if out.is_empty() {
            return "agent".to_string();
        }
        let truncated: String = out.chars().take(63).collect();
        truncated.trim_end_matches('-').to_string()
    }
}

/// Per-thread runtime options for [`AgentBackend::configure_thread`].
///
/// Mirrors the upstream `ThreadOptions` exactly. `timeout_secs` is applied
/// through POSIX `timeout(1)` wrapping the whole `cd && cmd` pipeline.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadOptions {
    /// Harness / runner label the thread will execute (e.g. `claude-code`).
    /// Exported as `EXO_HARNESS` inside the microVM.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    /// Model override for the thread. Exported as `EXO_MODEL`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Absolute working directory for the thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Wall-clock timeout in seconds applied via `timeout <secs> sh -c ...`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
}

impl ThreadOptions {
    /// Build options with just a harness label.
    #[must_use]
    pub fn from_harness(harness: impl Into<String>) -> Self {
        Self {
            harness: Some(harness.into()),
            ..Self::default()
        }
    }

    /// Builder: set the model override.
    #[must_use]
    pub fn with_model(mut self, model: impl Into<String>) -> Self {
        self.model = Some(model.into());
        self
    }

    /// Builder: set the cwd.
    #[must_use]
    pub fn with_cwd(mut self, cwd: impl Into<String>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    /// Builder: set the timeout in seconds.
    #[must_use]
    pub fn with_timeout(mut self, secs: u64) -> Self {
        self.timeout_secs = Some(secs);
        self
    }

    /// The effective cwd for this thread: `cwd` when set and non-blank,
    /// otherwise `workspace_dir`.
    #[must_use]
    pub fn effective_cwd(&self, workspace_dir: &str) -> String {
        let dir = self.cwd.as_deref().map(str::trim).filter(|s| !s.is_empty());
        match dir {
            Some(d) => expand_home(d),
            None => expand_home(workspace_dir),
        }
    }

    /// Render deterministic `export` preamble lines for the harness/model
    /// labels. Empty when neither is set.
    #[must_use]
    pub fn env_prelude(&self) -> String {
        let mut out = String::new();
        if let Some(h) = self.harness.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            out.push_str(&format!(
                "export {}={} && ",
                crate::client::shell_quote("EXO_HARNESS"),
                crate::client::shell_quote(h)
            ));
        }
        if let Some(m) = self.model.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            out.push_str(&format!(
                "export {}={} && ",
                crate::client::shell_quote("EXO_MODEL"),
                crate::client::shell_quote(m)
            ));
        }
        out
    }
}

/// Runtime info returned by [`AgentBackend::configure_thread`].
///
/// Mirrors the upstream `ThreadInfo` exactly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadInfo {
    /// Caller-supplied thread id.
    pub thread_id: String,
    /// Sandbox backing the thread.
    pub sandbox_id: String,
    /// Absolute working directory the thread will run in.
    pub cwd: String,
    /// Lifecycle status of the thread.
    pub status: ThreadStatus,
}

impl ThreadInfo {
    /// Build a `status = Ready` thread info (the common case: the thread's
    /// cwd exists inside the microVM).
    #[must_use]
    pub fn ready(thread_id: impl Into<String>, sandbox_id: impl Into<String>, cwd: impl Into<String>) -> Self {
        Self {
            thread_id: thread_id.into(),
            sandbox_id: sandbox_id.into(),
            cwd: cwd.into(),
            status: ThreadStatus::Ready,
        }
    }

    /// Build a `status = Created` thread info for a thread that was not
    /// materialized inside the microVM (`created == false`).
    #[must_use]
    pub fn created(thread_id: impl Into<String>, sandbox_id: impl Into<String>, cwd: impl Into<String>) -> Self {
        Self {
            thread_id: thread_id.into(),
            sandbox_id: sandbox_id.into(),
            cwd: cwd.into(),
            status: ThreadStatus::Created,
        }
    }
}

/// Lifecycle status of a configured exo thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreadStatus {
    /// A handle exists but the thread was not materialized in the microVM.
    Created,
    /// The thread's working directory exists and the thread is runnable.
    Ready,
    /// The thread ran to completion.
    Completed,
    /// The thread failed or was cancelled.
    Failed,
}

impl fmt::Display for ThreadStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Created => f.write_str("created"),
            Self::Ready => f.write_str("ready"),
            Self::Completed => f.write_str("completed"),
            Self::Failed => f.write_str("failed"),
        }
    }
}

/// Opaque exo session id.
///
/// Mirrors the upstream `SessionId`: a newtype over a caller-chosen string.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SessionId(String);

impl SessionId {
    /// Build a session id from anything string-like.
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// Borrow the inner value.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether the session id is blank.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.trim().is_empty()
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<String> for SessionId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for SessionId {
    fn from(value: &str) -> Self {
        Self(value.to_string())
    }
}

/// Outcome of an [`AgentBackend::exec_in_agent`] call.
///
/// Mirrors the upstream `ExecOutcome` exactly.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecOutcome {
    /// Captured stdout after exit-sentinel stripping.
    pub stdout: String,
    /// Captured stderr.
    pub stderr: String,
    /// Process exit code (0 for success).
    pub exit_code: i32,
}

impl ExecOutcome {
    /// Build a successful outcome.
    #[must_use]
    pub fn ok(stdout: impl Into<String>) -> Self {
        Self {
            stdout: stdout.into(),
            ..Self::default()
        }
    }

    /// Build a failed outcome.
    #[must_use]
    pub fn failure(exit_code: i32, stderr: impl Into<String>) -> Self {
        Self {
            stderr: stderr.into(),
            exit_code,
            ..Self::default()
        }
    }

    /// Whether the command exited zero.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

/// How [`AgentBackend::end_session`] tears the agent down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SessionEnd {
    /// Merkle-checkpoint and park at `$0/hr` idle compute cost, keeping the
    /// VM resumable (`wake_agent`).
    Sleep,
    /// Destroy the microVM outright.
    Destroy,
}

impl fmt::Display for SessionEnd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sleep => f.write_str("sleep"),
            Self::Destroy => f.write_str("destroy"),
        }
    }
}

/// The exo managed-agent sandbox seam, re-declared inline to avoid pulling in
/// the whole `exoharness/exo` workspace.
///
/// Object-safe (`dyn AgentBackend`) and `Send + Sync` so a single backend can
/// be shared across async tasks.
#[async_trait]
pub trait AgentBackend: Send + Sync {
    /// Stable backend identifier, e.g. `chronovm`.
    fn backend_name(&self) -> &'static str;

    /// Provision a new managed agent.
    ///
    /// ChronoVM boots one KVM microVM from `definition` (`template`,
    /// `vcpus`, `mem_mib`), exports `definition.env`, and `mkdir -p`s
    /// `definition.workspace_dir`.
    ///
    /// # Errors
    ///
    /// Propagates validation and HTTP errors. **On any setup failure after
    /// the VM is created, the VM is destroyed automatically** so a failed
    /// provisioning never leaks a microVM.
    async fn create_managed_agent(
        &self,
        definition: &AgentDefinition,
        name: &str,
        slug: &str,
    ) -> Result<AgentHandle, BackendError>;

    /// Seed the agent's initial artifacts.
    ///
    /// Each entry in `definition.artifacts` is written through a base64
    /// round-trip, creating parent directories with
    /// `mkdir -p "$(dirname ...)"`.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors and reports a non-zero writer exit as
    /// [`BackendError::Process`].
    async fn configure_agent(
        &self,
        agent: &AgentHandle,
        definition: &AgentDefinition,
    ) -> Result<(), BackendError>;

    /// Materialize a thread inside the agent's microVM.
    ///
    /// When `created` is `true` the thread's `cwd` is created (or verified)
    /// with `mkdir -p` and a readiness probe; the returned [`ThreadInfo`]
    /// reports [`ThreadStatus::Ready`]. When `created` is `false` the thread
    /// is registered bookkeeping-only and reports [`ThreadStatus::Created`]
    /// **without any HTTP request**.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors from the probe.
    async fn configure_thread(
        &self,
        agent: &AgentHandle,
        thread_id: &str,
        created: bool,
        options: &ThreadOptions,
    ) -> Result<ThreadInfo, BackendError>;

    /// End a session for `agent`, either parking it (`sleep`) or destroying
    /// it, per `end`. Idempotent for `Sleep` and `Destroy`.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors (a `404` destroy is treated as success).
    async fn end_session(
        &self,
        agent: &AgentHandle,
        session_id: &SessionId,
        end: SessionEnd,
    ) -> Result<(), BackendError>;

    /// Run one shell command inside the agent's microVM.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors and reports an empty command as
    /// [`BackendError::Invalid`].
    async fn exec_in_agent(
        &self,
        agent: &AgentHandle,
        command: &str,
        options: &ThreadOptions,
    ) -> Result<ExecOutcome, BackendError>;

    /// Write `content` to `path` inside the agent's microVM (base64
    /// round-trip, parent dirs created).
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors and a non-zero writer exit.
    async fn write_artifact(
        &self,
        agent: &AgentHandle,
        path: &str,
        content: &[u8],
    ) -> Result<(), BackendError>;

    /// Read `path` from the agent's microVM as bytes (base64 round-trip).
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors, a non-zero reader exit, and a payload that is
    /// not valid base64.
    async fn read_artifact(
        &self,
        agent: &AgentHandle,
        path: &str,
    ) -> Result<Vec<u8>, BackendError>;
}

/// The ChronoVM backend name reported by [`ChronoVmAgentBackend`].
///
/// Free function so tests and diagnostics can assert the contract without
/// constructing a backend.
#[must_use]
pub const fn agent_backend_name() -> &'static str {
    CHRONOVM_BACKEND_NAME
}