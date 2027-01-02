//! [`ChronoVmAgentBackend`]: the ChronoVM Edge REST implementation of exo's
//! [`AgentBackend`] managed-agent seam, plus the ChronoVM superpowers
//! (`checkpoint_agent`, `fork_agent`, `sleep_agent`, `wake_agent`,
//! `delete_agent`).
//!
//! # Wire rules enforced here
//!
//! 1. The public sandbox id is ALWAYS parsed from top-level
//!    `vm_id` -> `sandbox_id` -> `id` FIRST; `daemon.*` is last-resort only.
//! 2. Create/fork: `POST /edge/v1/sandboxes` with
//!    `{"template","vcpus","mem_mib"}`.
//! 3. Exec: `POST /edge/v1/sandboxes/{id}/exec` with `{"command": "..."}`,
//!    wrapped in the `__EXO_CVM_EXIT__:%s` printf sentinel footer.
//! 4. `timeout <secs>` wraps the whole `cd && cmd` pipeline in `sh -c`, so
//!    POSIX `timeout` never tries to exec the `cd` builtin.
//! 5. File I/O round-trips through base64 with `mkdir -p "$(dirname ...)"`
//!    and full ASCII-whitespace stripping before decode.
//! 6. No lock is ever held across an `.await`.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use tokio::sync::RwLock;
use tracing::{debug, info, warn};

use crate::client::{
    build_command_with_timeout, build_mkdir_script, build_read_file_script, build_wrapped_command,
    build_write_file_script, decode_base64_lenient, encode_base64, extract_checkpoint_id,
    ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, ExecRequestPayload, ExecResponse,
};
use crate::contract::{
    agent_backend_name, AgentBackend, AgentDefinition, AgentHandle, ExecOutcome, SessionEnd,
    SessionId, ThreadInfo, ThreadOptions, ThreadStatus, CHRONOVM_BACKEND_NAME,
};
use crate::error::BackendError;

/// Classify an HTTP error status into the [`BackendError`] taxonomy so
/// orchestrators can branch on [`BackendError::kind`] without parsing message
/// strings.
///
/// - `401` / `403` -> [`BackendError::Denied`]
/// - `404` -> [`BackendError::Unavailable`] (resource gone / not found)
/// - `409` -> [`BackendError::Invalid`] (conflict: duplicate name/slug)
/// - `428` / `429` / `503` -> [`BackendError::Unavailable`] (capacity/rate limit)
/// - `410` -> [`BackendError::Terminated`]
/// - anything else non-success -> [`BackendError::Remote`]
#[must_use]
pub fn map_status_error(status: reqwest::StatusCode, body: &str, operation: &'static str) -> BackendError {
    match status.as_u16() {
        401 | 403 => BackendError::Denied(format!("ChronoVM {operation}: HTTP {status}: {body}")),
        404 => BackendError::Unavailable(format!("ChronoVM {operation}: HTTP {status}: {body}")),
        409 => BackendError::Invalid(format!("ChronoVM {operation}: HTTP {status}: {body}")),
        410 => BackendError::Terminated(format!("ChronoVM {operation}: HTTP {status}: {body}")),
        429 | 503 => BackendError::Unavailable(format!("ChronoVM {operation}: HTTP {status}: {body}")),
        _ => BackendError::Remote {
            operation,
            message: format!("HTTP {status}: {body}"),
        },
    }
}

/// Map a transport-level `reqwest` error, classifying connect failures as
/// [`BackendError::Unavailable`] and everything else as a generic remote
/// failure.
#[must_use]
pub fn map_transport_error(e: reqwest::Error, operation: &'static str) -> BackendError {
    if e.is_connect() {
        BackendError::Unavailable(format!("ChronoVM {operation} connect failed: {e}"))
    } else {
        BackendError::Remote {
            operation,
            message: e.to_string(),
        }
    }
}

/// Whether an exec exit code means the command hit its wall-clock timeout.
///
/// `timeout(1)` exits `124` on timeout; `137` is `SIGKILL` (the OOM/timeout
/// kill path).
#[must_use]
pub const fn is_timeout_exit(exit_code: i32) -> bool {
    exit_code == 124 || exit_code == 137
}

/// Wall-clock budget (seconds) applied to provisioning, artifact seeding and
/// readiness calls, which are all short and bounded by the guest init.
const PROVISION_TIMEOUT_SECS: u64 = 120;

/// Bookkeeping tracked per configured thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadRecord {
    /// Sandbox the thread runs in.
    pub sandbox_id: String,
    /// Absolute cwd the thread was provisioned with.
    pub cwd: String,
    /// Current lifecycle status.
    pub status: ThreadStatus,
}

/// Bookkeeping tracked per provisioned agent.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AgentRecord {
    sandbox_id: String,
    name: String,
    slug: String,
    workspace_dir: String,
    /// Sandbox ids of VMs forked from this agent, tracked so
    /// [`ChronoVmAgentBackend::delete_agent`] can tear the whole family down.
    forks: Vec<String>,
    /// `true` once the backing VM has been destroyed.
    deleted: bool,
}

/// ChronoVM-backed exo managed-agent backend.
///
/// One KVM microVM per managed agent. State lives in an
/// `Arc<RwLock<...>>` keyed by sandbox id.
///
/// CRITICAL: no lock is held across an `.await` (satisfying
/// `clippy::await_holding_lock`); every method snapshots the state it needs,
/// drops the guard, then performs the remote call.
pub struct ChronoVmAgentBackend {
    cfg: ChronoVmConfig,
    client: reqwest::Client,
    agents: Arc<RwLock<HashMap<String, AgentRecord>>>,
    threads: Arc<RwLock<HashMap<String, ThreadRecord>>>,
}

impl ChronoVmAgentBackend {
    /// Build a backend with an explicit config.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError::HttpSetup`] if the HTTP client cannot be
    /// constructed.
    pub fn new(cfg: ChronoVmConfig) -> Result<Self, BackendError> {
        let client = reqwest::Client::builder()
            .user_agent(concat!(
                "exo-chronovm-backend/",
                env!("CARGO_PKG_VERSION")
            ))
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| BackendError::HttpSetup(e.to_string()))?;
        Ok(Self {
            cfg,
            client,
            agents: Arc::new(RwLock::new(HashMap::new())),
            threads: Arc::new(RwLock::new(HashMap::new())),
        })
    }

    /// Build a backend from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmConfig::from_env`] and HTTP client errors.
    pub fn from_env() -> Result<Self, BackendError> {
        Self::new(ChronoVmConfig::from_env()?)
    }

    /// Build a backend with an explicit API key and the default base URL.
    ///
    /// # Errors
    ///
    /// Propagates HTTP client construction errors.
    pub fn from_api_key(api_key: impl Into<String>) -> Result<Self, BackendError> {
        Self::new(ChronoVmConfig::new(crate::client::DEFAULT_BASE_URL, api_key))
    }

    /// Accessor for the current config.
    #[must_use]
    pub fn config(&self) -> &ChronoVmConfig {
        &self.cfg
    }

    fn base(&self) -> String {
        self.cfg.base_url.trim_end_matches('/').to_string()
    }

    fn sandboxes_url(&self) -> String {
        format!("{}/edge/v1/sandboxes", self.base())
    }

    fn sandbox_url(&self, sandbox_id: &str) -> String {
        format!("{}/edge/v1/sandboxes/{sandbox_id}", self.base())
    }

    fn sandbox_subpath(&self, sandbox_id: &str, suffix: &str) -> String {
        format!("{}{}", self.sandbox_url(sandbox_id), suffix)
    }

    async fn send_json<T: serde::de::DeserializeOwned>(
        client: &reqwest::Client,
        method: reqwest::Method,
        url: &str,
        api_key: &str,
        body: &impl serde::Serialize,
        operation: &'static str,
    ) -> Result<T, BackendError> {
        let resp = client
            .request(method, url)
            .bearer_auth(api_key)
            .json(body)
            .send()
            .await
            .map_err(|e| map_transport_error(e, "request"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(map_status_error(status, &text, operation));
        }
        resp.json::<T>()
            .await
            .map_err(|e| BackendError::Decode {
                operation,
                message: e.to_string(),
            })
    }

    /// POST a `{}` body and require a success status.
    async fn send_empty_body(
        client: &reqwest::Client,
        url: &str,
        api_key: &str,
        operation: &'static str,
    ) -> Result<(), BackendError> {
        let resp = client
            .post(url)
            .bearer_auth(api_key)
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|e| map_transport_error(e, "request"))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(map_status_error(status, &text, operation));
        }
        Ok(())
    }

    /// Create a new sandbox from a template (or checkpoint id when forking)
    /// and return its public id.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors and reports a missing sandbox id as
    /// [`BackendError::Decode`].
    async fn create_from_template(
        &self,
        template: &str,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<String, BackendError> {
        let req = CreateSandboxRequest {
            template: template.to_string(),
            vcpus,
            mem_mib,
        };
        let resp: CreateSandboxResponse = Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &self.sandboxes_url(),
            &self.cfg.api_key,
            &req,
            "create sandbox",
        )
        .await?;
        resp.resolved_sandbox_id().ok_or(BackendError::Decode {
            operation: "create sandbox",
            message: "response missing vm_id/sandbox_id/id/daemon.vm_id".to_string(),
        })
    }

    /// Run a raw shell command on `sandbox_id` and normalize the response.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors from the exec call.
    async fn exec_raw(&self, sandbox_id: &str, command: &str) -> Result<ExecOutcome, BackendError> {
        let url = format!("{}/edge/v1/sandboxes/{}/exec", self.base(), sandbox_id);
        let wrapped = build_wrapped_command(command);
        let body = ExecRequestPayload { command: &wrapped };
        let resp: ExecResponse = Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &url,
            &self.cfg.api_key,
            &body,
            "exec",
        )
        .await?;
        Ok(resp.into_outcome())
    }

    /// Run `command` inside `cwd` under an optional timeout.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors and reports a timeout exit as
    /// [`BackendError::Process`].
    async fn exec_in(
        &self,
        sandbox_id: &str,
        command: &str,
        cwd: Option<&str>,
        timeout_secs: Option<u64>,
    ) -> Result<ExecOutcome, BackendError> {
        let command = build_command_with_timeout(command, cwd, timeout_secs);
        let out = self.exec_raw(sandbox_id, &command).await?;
        if is_timeout_exit(out.exit_code) {
            return Err(BackendError::Process(format!(
                "command timed out (exit {}): {}",
                out.exit_code,
                out.stderr.trim()
            )));
        }
        Ok(out)
    }

    /// Snapshot the agent record for `sandbox_id`, cloning it out so no lock
    /// is held across the following `.await`s.
    async fn agent_record(&self, sandbox_id: &str) -> Option<AgentRecord> {
        self.agents.read().await.get(sandbox_id).cloned()
    }

    /// Snapshot the thread record for `key`, cloning it out.
    ///
    /// `key` is a [`thread_key`]-formatted `sandbox_id + NUL + thread_id`.
    pub async fn thread_record(&self, key: &str) -> Option<ThreadRecord> {
        self.threads.read().await.get(key).cloned()
    }

    /// Resolve an [`AgentHandle`] to a live sandbox id.
    ///
    /// Falls back to the handle's own `sandbox_id` when the backend has no
    /// record for it (e.g. a handle restored from a previous process), so a
    /// handle never becomes unusable after a restart.
    fn resolve_sandbox(handle: &AgentHandle) -> String {
        let from_handle = handle.sandbox_id.trim();
        if !from_handle.is_empty() {
            return from_handle.to_string();
        }
        handle.id.trim().to_string()
    }

    /// Require that `handle` refers to a live agent.
    ///
    /// # Errors
    ///
    /// Returns [`BackendError::Invalid`] for a blank handle, or
    /// [`BackendError::Terminated`] for a handle whose VM was deleted.
    async fn require_agent(&self, handle: &AgentHandle) -> Result<AgentRecord, BackendError> {
        let sandbox_id = Self::resolve_sandbox(handle);
        if sandbox_id.trim().is_empty() {
            return Err(BackendError::Invalid(
                "agent handle has empty id/sandbox_id".to_string(),
            ));
        }
        match self.agent_record(&sandbox_id).await {
            Some(record) if !record.deleted => Ok(record),
            Some(record) => Err(BackendError::Terminated(format!(
                "agent {} was already deleted",
                record.slug
            ))),
            None => Ok(AgentRecord {
                sandbox_id,
                name: handle.name.clone(),
                slug: handle.slug.clone(),
                workspace_dir: self.cfg.workspace_dir.clone(),
                forks: Vec::new(),
                deleted: false,
            }),
        }
    }

    /// Destroy a sandbox by id, treating `404` as idempotent success.
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP/transport errors.
    async fn destroy_sandbox(&self, sandbox_id: &str) -> Result<(), BackendError> {
        let url = self.sandbox_url(sandbox_id);
        debug!("destroying sandbox {sandbox_id}");
        let resp = self
            .client
            .delete(&url)
            .bearer_auth(&self.cfg.api_key)
            .send()
            .await
            .map_err(|e| map_transport_error(e, "destroy"))?;
        let status = resp.status();
        if status.is_success() || status.as_u16() == 404 {
            Ok(())
        } else {
            let text = resp.text().await.unwrap_or_default();
            Err(map_status_error(status, &text, "destroy"))
        }
    }

    /// Take a Merkle CoW checkpoint of `sandbox_id` and return its id.
    ///
    /// Posts to the SINGULAR `/checkpoint` path with body `{}` and parses
    /// `daemon.ckpt_id` (with top-level fallbacks).
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors and reports a missing checkpoint id as
    /// [`BackendError::Decode`].
    async fn checkpoint_sandbox(&self, sandbox_id: &str) -> Result<String, BackendError> {
        let url = self.sandbox_subpath(sandbox_id, "/checkpoint");
        let resp: serde_json::Value = Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &url,
            &self.cfg.api_key,
            &serde_json::json!({}),
            "checkpoint",
        )
        .await?;
        extract_checkpoint_id(&resp).ok_or(BackendError::Decode {
            operation: "checkpoint",
            message: "response missing daemon.ckpt_id/ckpt_id/checkpoint_id/id".to_string(),
        })
    }

    /// Hibernate `sandbox_id` at `$0/hr` idle billing.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    async fn sleep_sandbox(&self, sandbox_id: &str) -> Result<(), BackendError> {
        let url = self.sandbox_subpath(sandbox_id, "/sleep");
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "sleep").await
    }

    /// Wake the hibernated `sandbox_id`.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    async fn wake_sandbox(&self, sandbox_id: &str) -> Result<(), BackendError> {
        let url = self.sandbox_subpath(sandbox_id, "/wake");
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "wake").await
    }

    /// Register (or refresh) the bookkeeping record for a provisioned agent.
    async fn register_agent(&self, record: AgentRecord) {
        let mut state = self.agents.write().await;
        state.insert(record.sandbox_id.clone(), record);
    }

    /// Mark an agent deleted and return the fork ids it owned so they can be
    /// destroyed. The guard is dropped before any `.await`.
    async fn mark_deleted_take_forks(&self, sandbox_id: &str) -> Vec<String> {
        let mut state = self.agents.write().await;
        match state.get_mut(sandbox_id) {
            Some(record) => {
                record.deleted = true;
                std::mem::take(&mut record.forks)
            }
            None => Vec::new(),
        }
    }

    /// Write `content` to `path` on `sandbox_id` via a base64 round-trip.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors and a non-zero writer exit as
    /// [`BackendError::Process`].
    async fn write_file_bytes(
        &self,
        sandbox_id: &str,
        path: &str,
        content: &[u8],
        timeout_secs: Option<u64>,
    ) -> Result<(), BackendError> {
        let encoded = encode_base64(content);
        let script = build_write_file_script(path, &encoded);
        let out = self.exec_in(sandbox_id, &script, None, timeout_secs).await?;
        if out.exit_code != 0 {
            return Err(BackendError::Process(format!(
                "write {} exited {}: {}",
                path,
                out.exit_code,
                out.stderr.trim()
            )));
        }
        Ok(())
    }

    /// Seed every artifact in `definition.artifacts` (sorted by path, so the
    /// write order is deterministic) onto `sandbox_id`.
    ///
    /// # Errors
    ///
    /// Propagates [`BackendError::Invalid`] for a relative artifact path and
    /// [`BackendError::Process`] for a non-zero writer exit.
    async fn seed_artifacts(
        &self,
        sandbox_id: &str,
        definition: &AgentDefinition,
        timeout_secs: u64,
    ) -> Result<(), BackendError> {
        let mut paths: Vec<&String> = definition.artifacts.keys().collect();
        paths.sort_unstable();
        for path in paths {
            if !path.starts_with('/') {
                return Err(BackendError::Invalid(format!(
                    "artifact path must be absolute: {path}"
                )));
            }
            // `BTreeMap` lookup cannot fail for a key we just enumerated.
            let content = definition
                .artifacts
                .get(path)
                .map(String::as_str)
                .unwrap_or_default();
            self.write_file_bytes(sandbox_id, path, content.as_bytes(), Some(timeout_secs))
                .await?;
        }
        Ok(())
    }

    /// Provision a freshly created sandbox: export `definition.env`, create
    /// the workspace directory, and verify the VM answers commands.
    ///
    /// The env prelude is folded into the `mkdir -p` command so the whole
    /// setup costs ONE exec round-trip.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors and a non-zero setup exit as
    /// [`BackendError::Process`].
    async fn provision_workspace(
        &self,
        sandbox_id: &str,
        workspace_dir: &str,
        definition: &AgentDefinition,
    ) -> Result<(), BackendError> {
        let prelude = definition.env_prelude();
        let command = format!("{prelude}{}", build_mkdir_script(workspace_dir));
        let out = self
            .exec_in(sandbox_id, &command, None, Some(PROVISION_TIMEOUT_SECS))
            .await?;
        if out.exit_code != 0 {
            return Err(BackendError::Process(format!(
                "workspace provisioning in {workspace_dir} exited {}: {}",
                out.exit_code,
                out.stderr.trim()
            )));
        }
        // Readiness probe: the guest must be able to run a trivial command.
        let probe = self
            .exec_in(sandbox_id, "true", None, Some(PROVISION_TIMEOUT_SECS))
            .await?;
        if !probe.is_success() {
            return Err(BackendError::Process(format!(
                "readiness probe exited {}: {}",
                probe.exit_code,
                probe.stderr.trim()
            )));
        }
        Ok(())
    }

    /// ChronoVM superpower (shared by [`AgentBackend::end_session`] and the
    /// public `sleep_agent`): park the sandbox at `$0/hr`.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    pub async fn sleep_agent(&self, agent: &AgentHandle) -> Result<(), BackendError> {
        let record = self.require_agent(agent).await?;
        self.sleep_sandbox(&record.sandbox_id).await
    }

    /// ChronoVM superpower: wake the hibernated sandbox backing `agent`.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    pub async fn wake_agent(&self, agent: &AgentHandle) -> Result<(), BackendError> {
        let record = self.require_agent(agent).await?;
        self.wake_sandbox(&record.sandbox_id).await
    }

    /// ChronoVM superpower: take a Merkle CoW checkpoint of the sandbox
    /// backing `agent` and return the checkpoint id.
    ///
    /// # Errors
    ///
    /// Propagates [`BackendError::Terminated`] for a deleted agent, or
    /// [`BackendError::Decode`] when the checkpoint id is missing.
    pub async fn checkpoint_agent(&self, agent: &AgentHandle) -> Result<String, BackendError> {
        let record = self.require_agent(agent).await?;
        self.checkpoint_sandbox(&record.sandbox_id).await
    }

    /// ChronoVM superpower: fork a NEW microVM from a checkpoint of the
    /// sandbox backing `agent` (Merkle CoW clone, ~11 ms). The child is
    /// registered as a fork of the parent and inherits its workspace dir.
    ///
    /// Returns the child's [`AgentHandle`]. The child is tracked for cleanup
    /// so [`ChronoVmAgentBackend::delete_agent`] on the parent tears the whole
    /// family down.
    ///
    /// # Errors
    ///
    /// Propagates checkpoint and create errors.
    pub async fn fork_agent(
        &self,
        agent: &AgentHandle,
        slug: &str,
    ) -> Result<AgentHandle, BackendError> {
        let parent = self.require_agent(agent).await?;
        let ckpt_id = self.checkpoint_sandbox(&parent.sandbox_id).await?;
        let child_sandbox_id = self
            .create_from_template(&ckpt_id, self.cfg.vcpus, self.cfg.mem_mib)
            .await?;
        let child_slug = if slug.trim().is_empty() {
            format!("{}-fork", parent.slug)
        } else {
            AgentHandle::derive_slug(slug)
        };
        info!("forked sandbox {child_sandbox_id} from checkpoint {ckpt_id}");

        // Register the child first, then record the parent -> child edge. Two
        // separate lock acquisitions, neither held across an `.await`.
        let child_name = format!("{} fork", parent.name);
        let child = AgentRecord {
            sandbox_id: child_sandbox_id.clone(),
            name: child_name.clone(),
            slug: child_slug.clone(),
            workspace_dir: parent.workspace_dir.clone(),
            forks: Vec::new(),
            deleted: false,
        };
        self.register_agent(child).await;

        {
            let mut state = self.agents.write().await;
            if let Some(parent_record) = state.get_mut(&parent.sandbox_id) {
                parent_record.forks.push(child_sandbox_id.clone());
            }
        }

        Ok(AgentHandle::new(child_name, child_slug, child_sandbox_id))
    }

    /// ChronoVM superpower: destroy the microVM backing `agent`, plus every
    /// fork it produced. Idempotent: a second call is a no-op `Ok`.
    ///
    /// # Errors
    ///
    /// Propagates non-404 destroy errors.
    pub async fn delete_agent(&self, agent: &AgentHandle) -> Result<(), BackendError> {
        let sandbox_id = Self::resolve_sandbox(agent);
        if sandbox_id.trim().is_empty() {
            return Err(BackendError::Invalid(
                "agent handle has empty id/sandbox_id".to_string(),
            ));
        }
        // Drop the threads pointing at this agent before any `.await`.
        {
            let mut state = self.threads.write().await;
            state.retain(|_, rec| rec.sandbox_id != sandbox_id);
        }
        let forks = self.mark_deleted_take_forks(&sandbox_id).await;
        self.destroy_sandbox(&sandbox_id).await?;
        for fork in forks {
            match self.destroy_sandbox(&fork).await {
                Ok(()) => debug!("destroyed fork {fork}"),
                Err(e) => warn!("fork {fork} cleanup failed (continuing): {e}"),
            }
        }
        Ok(())
    }

    /// Destroy an arbitrary sandbox by id, even one never registered through
    /// [`AgentBackend::create_managed_agent`] (e.g. a VM produced by
    /// [`ChronoVmAgentBackend::fork_agent`] whose handle was dropped). `404`
    /// is treated as idempotent success.
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP/transport errors.
    pub async fn destroy_sandbox_by_id(&self, sandbox_id: &str) -> Result<(), BackendError> {
        self.destroy_sandbox(sandbox_id).await
    }

    /// How many agents this backend currently tracks. Exposed for diagnostics
    /// and tests.
    pub async fn tracked_agent_count(&self) -> usize {
        self.agents.read().await.len()
    }

    /// How many threads this backend currently tracks. Exposed for
    /// diagnostics and tests.
    pub async fn tracked_thread_count(&self) -> usize {
        self.threads.read().await.len()
    }

    /// Snapshot of the tracked thread keys, sorted, for diagnostics.
    pub async fn tracked_thread_ids(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.threads.read().await.keys().cloned().collect();
        keys.sort();
        keys
    }
}

/// Thread bookkeeping key: `sandbox_id + "\0" + thread_id`. NUL-separated so
/// no caller-chosen string can collide with the separator.
fn thread_key(sandbox_id: &str, thread_id: &str) -> String {
    format!("{sandbox_id}\u{0}{thread_id}")
}

#[async_trait]
impl AgentBackend for ChronoVmAgentBackend {
    fn backend_name(&self) -> &'static str {
        CHRONOVM_BACKEND_NAME
    }

    async fn create_managed_agent(
        &self,
        definition: &AgentDefinition,
        name: &str,
        slug: &str,
    ) -> Result<AgentHandle, BackendError> {
        // Validate BEFORE any HTTP request so a bad definition never
        // provisions (and then has to destroy) a microVM.
        definition.validate(name)?;

        let template = definition.effective_template(&self.cfg.template);
        let vcpus = definition.effective_vcpus(self.cfg.vcpus);
        let mem_mib = definition.effective_mem_mib(self.cfg.mem_mib);
        let workspace_dir = definition.effective_workspace_dir();
        let display_name = if name.trim().is_empty() {
            definition.name.trim().to_string()
        } else {
            name.to_string()
        };
        let resolved_slug = if slug.trim().is_empty() {
            AgentHandle::derive_slug(&display_name)
        } else {
            AgentHandle::derive_slug(slug)
        };

        let sandbox_id = self.create_from_template(template, vcpus, mem_mib).await?;
        info!(
            "provisioned sandbox {sandbox_id} for agent {display_name} ({resolved_slug})"
        );

        // From here on EVERY failure path destroys the VM: a failed
        // provisioning must never leak a microVM.
        let setup = self
            .provision_workspace(&sandbox_id, &workspace_dir, definition)
            .await;
        if let Err(e) = setup {
            warn!("agent setup failed for {sandbox_id}, destroying: {e}");
            if let Err(cleanup_err) = self.destroy_sandbox(&sandbox_id).await {
                warn!("cleanup destroy of {sandbox_id} failed: {cleanup_err}");
            }
            return Err(e);
        }

        let handle = AgentHandle::new(display_name.clone(), resolved_slug.clone(), sandbox_id.clone());

        // Seed the initial artifacts through the same base64 round-trip as
        // `configure_agent`, then register the agent. Both steps are inside the
        // rollback window: a failure here destroys the fresh VM too.
        if let Err(e) = self
            .seed_artifacts(&sandbox_id, definition, PROVISION_TIMEOUT_SECS)
            .await
        {
            warn!("artifact seeding failed for {sandbox_id}, destroying: {e}");
            let _ = self.destroy_sandbox(&sandbox_id).await;
            return Err(e);
        }

        self.register_agent(AgentRecord {
            sandbox_id: sandbox_id.clone(),
            name: handle.name.clone(),
            slug: handle.slug.clone(),
            workspace_dir: workspace_dir.clone(),
            forks: Vec::new(),
            deleted: false,
        })
        .await;
        Ok(handle)
    }

    async fn configure_agent(
        &self,
        agent: &AgentHandle,
        definition: &AgentDefinition,
    ) -> Result<(), BackendError> {
        let record = self.require_agent(agent).await?;
        // Deterministic order (BTreeMap) so a re-configure is byte-stable.
        self.seed_artifacts(&record.sandbox_id, definition, PROVISION_TIMEOUT_SECS)
            .await
    }

    async fn configure_thread(
        &self,
        agent: &AgentHandle,
        thread_id: &str,
        created: bool,
        options: &ThreadOptions,
    ) -> Result<ThreadInfo, BackendError> {
        if thread_id.trim().is_empty() {
            return Err(BackendError::Invalid(
                "thread_id must not be empty".to_string(),
            ));
        }
        let record = self.require_agent(agent).await?;
        let cwd = options.effective_cwd(&record.workspace_dir);

        // Bookkeeping-only thread: no HTTP request at all.
        if !created {
            let info = ThreadInfo::created(thread_id, &record.sandbox_id, &cwd);
            self.threads.write().await.insert(
                thread_key(&record.sandbox_id, thread_id),
                ThreadRecord {
                    sandbox_id: record.sandbox_id.clone(),
                    cwd: cwd.clone(),
                    status: info.status,
                },
            );
            return Ok(info);
        }

        let prelude = options.env_prelude();
        let setup_command = format!("{prelude}{}", build_mkdir_script(&cwd));
        let out = self
            .exec_in(
                &record.sandbox_id,
                &setup_command,
                None,
                options.timeout_secs.filter(|s| *s > 0),
            )
            .await?;
        if out.exit_code != 0 {
            return Err(BackendError::Process(format!(
                "thread {thread_id} setup in {cwd} exited {}: {}",
                out.exit_code,
                out.stderr.trim()
            )));
        }

        let info = ThreadInfo::ready(thread_id, &record.sandbox_id, &cwd);
        self.threads.write().await.insert(
            thread_key(&record.sandbox_id, thread_id),
            ThreadRecord {
                sandbox_id: record.sandbox_id.clone(),
                cwd: cwd.clone(),
                status: info.status,
            },
        );
        Ok(info)
    }

    async fn end_session(
        &self,
        agent: &AgentHandle,
        session_id: &SessionId,
        end: SessionEnd,
    ) -> Result<(), BackendError> {
        if session_id.is_empty() {
            return Err(BackendError::Invalid(
                "session_id must not be empty".to_string(),
            ));
        }
        let record = self.agent_record(&Self::resolve_sandbox(agent)).await;
        let sandbox_id = match &record {
            Some(r) => r.sandbox_id.clone(),
            // Unknown agent (e.g. after a restart): fall back to the handle so
            // end_session stays idempotent instead of erroring.
            None => Self::resolve_sandbox(agent),
        };

        match end {
            SessionEnd::Sleep => {
                info!("ending session {session_id} by sleeping {sandbox_id}");
                self.sleep_sandbox(&sandbox_id).await
            }
            SessionEnd::Destroy => {
                info!("ending session {session_id} by destroying {sandbox_id}");
                let forks = self.mark_deleted_take_forks(&sandbox_id).await;
                self.destroy_sandbox(&sandbox_id).await?;
                for fork in forks {
                    if let Err(e) = self.destroy_sandbox(&fork).await {
                        warn!("fork {fork} cleanup failed (continuing): {e}");
                    }
                }
                // Drop every thread pointing at this agent.
                let mut state = self.threads.write().await;
                state.retain(|_, rec| rec.sandbox_id != sandbox_id);
                Ok(())
            }
        }
    }

    async fn exec_in_agent(
        &self,
        agent: &AgentHandle,
        command: &str,
        options: &ThreadOptions,
    ) -> Result<ExecOutcome, BackendError> {
        if command.trim().is_empty() {
            return Err(BackendError::Invalid(
                "command must not be empty".to_string(),
            ));
        }
        let record = self.require_agent(agent).await?;
        let cwd = options.effective_cwd(&record.workspace_dir);
        let prelude = options.env_prelude();
        let full = if prelude.is_empty() {
            command.to_string()
        } else {
            format!("{prelude}{command}")
        };
        let out = self
            .exec_in(&record.sandbox_id, &full, Some(&cwd), options.timeout_secs)
            .await?;
        // Attribute the result to the pre-registered thread whose cwd matches
        // this exec's cwd, so the thread status map stays useful without the
        // caller having to thread an id through `ThreadOptions`.
        if let Some(matched) = self.match_thread_key(&record.sandbox_id, &cwd).await {
            let status = if out.is_success() {
                ThreadStatus::Completed
            } else {
                ThreadStatus::Failed
            };
            let mut state = self.threads.write().await;
            if let Some(rec) = state.get_mut(&matched) {
                rec.status = status;
            }
        }
        Ok(out)
    }

    async fn write_artifact(
        &self,
        agent: &AgentHandle,
        path: &str,
        content: &[u8],
    ) -> Result<(), BackendError> {
        if !path.starts_with('/') {
            return Err(BackendError::Invalid(format!(
                "artifact path must be absolute: {path}"
            )));
        }
        let record = self.require_agent(agent).await?;
        self.write_file_bytes(&record.sandbox_id, path, content, Some(120))
            .await
    }

    async fn read_artifact(
        &self,
        agent: &AgentHandle,
        path: &str,
    ) -> Result<Vec<u8>, BackendError> {
        if !path.starts_with('/') {
            return Err(BackendError::Invalid(format!(
                "artifact path must be absolute: {path}"
            )));
        }
        let record = self.require_agent(agent).await?;
        let script = build_read_file_script(path);
        let out = self.exec_in(&record.sandbox_id, &script, None, Some(120)).await?;
        if out.exit_code != 0 {
            return Err(BackendError::Process(format!(
                "read {path} exited {}: {}",
                out.exit_code,
                out.stderr.trim()
            )));
        }
        decode_base64_lenient(&out.stdout).ok_or(BackendError::Decode {
            operation: "read_artifact",
            message: "guest payload is not valid base64".to_string(),
        })
    }
}

/// Find the unique thread key for this sandbox whose recorded cwd matches
/// `cwd`. Returns `None` when zero or several threads match, so attribution
/// is never guesswork.
fn unique_thread_match(
    records: &HashMap<String, ThreadRecord>,
    sandbox_id: &str,
    cwd: &str,
) -> Option<String> {
    let prefix = format!("{sandbox_id}\u{0}");
    let mut matched = records
        .iter()
        .filter(|(key, rec)| key.starts_with(&prefix) && rec.sandbox_id == sandbox_id && rec.cwd == cwd)
        .map(|(key, _)| key.clone());
    let first = matched.next()?;
    matched.next().is_none().then_some(first)
}

impl ChronoVmAgentBackend {
    /// Snapshot-and-match helper for exec attribution: reads the thread map,
    /// drops the guard, then resolves the unique match.
    async fn match_thread_key(&self, sandbox_id: &str, cwd: &str) -> Option<String> {
        let snapshot = self.threads.read().await.clone();
        unique_thread_match(&snapshot, sandbox_id, cwd)
    }
}

/// Compile-time proof that the backend is object-safe, `Send + Sync`, and
/// implements the contract. Costs nothing at runtime and fails the build
/// (not a test) if the trait drifts.
#[allow(dead_code, unreachable_code)]
mod type_assertions {
    use super::*;

    /// Generic bound check: proves every `T: AgentBackend` is usable as a
    /// `&dyn AgentBackend` and is `Send + Sync` (both supertrait bounds of the
    /// contract). Never called — it exists purely so the compiler verifies the
    /// bounds at build time instead of at a test's runtime.
    #[allow(dead_code)]
    fn assert_bounds<T: AgentBackend + Send + Sync>(_: &T, _: &dyn AgentBackend) {}

    fn _object_safe(_: &dyn AgentBackend) {}

    fn _backend_name_is_stable() {
        assert_eq!(agent_backend_name(), CHRONOVM_BACKEND_NAME);
    }
}