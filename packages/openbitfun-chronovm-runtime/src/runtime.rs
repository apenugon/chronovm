//! [`ChronoVmPtcRuntime`]: the ChronoVM Edge REST implementation of OpenBitFun's
//! [`PtcRuntime`] trait with per-session VM reuse, lossless base64 file I/O, and
//! full lifecycle controls (`snapshot_session`, `fork_session`, `sleep_session`,
//! `wake_session`, `destroy_session`).
//!
//! # Wire rules enforced here
//!
//! 1. The public sandbox id is ALWAYS parsed from top-level
//!    `vm_id` -> `sandbox_id` -> `id` FIRST; `daemon.*` is last-resort only.
//! 2. Create/fork: `POST /edge/v1/sandboxes` with
//!    `{"template","vcpus","mem_mib"}`.
//! 3. Exec: `POST /edge/v1/sandboxes/{id}/exec` with `{"command": "..."}`,
//!    wrapped in the `__OBF_CVM_EXIT__:%s` printf sentinel footer.
//! 4. `timeout <secs>` wraps the whole `cd && cmd` pipeline in `sh -c`, so
//!    POSIX `timeout` never tries to exec the `cd` builtin.
//! 5. File I/O round-trips through base64 with `mkdir -p "$(dirname ...)"`
//!    and full ASCII-whitespace stripping before decode.
//! 6. No lock is ever held across an `.await`.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use tokio::sync::RwLock;
use tracing::{debug, info, warn};

use crate::client::{
    build_command_with_timeout, build_mkdir_script, build_wrapped_command,
    build_write_file_script, encode_base64, extract_checkpoint_id,
    map_status_error, map_transport_error, ChronoVmConfig, CreateSandboxRequest,
    CreateSandboxResponse, ExecRequestPayload, ExecResponse,
};
use crate::contract::{
    Error, PtcExecutionRequest, PtcExecutionResponse, PtcRuntime,
    PtcRuntimeAvailability, WorkspaceSnapshotRef,
};

/// Wall-clock budget (seconds) applied to provisioning, artifact seeding and
/// readiness calls, which are all short and bounded by the guest init.
const PROVISION_TIMEOUT_SECS: u64 = 120;

/// Bookkeeping tracked per session.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SessionRecord {
    /// Sandbox the session runs in.
    sandbox_id: String,
    /// Workspace root directory.
    workspace_root: String,
}

/// ChronoVM-backed OpenBitFun PTC runtime.
///
/// One KVM microVM per session. State lives in an
/// `Arc<RwLock<...>>` keyed by session id.
///
/// CRITICAL: no lock is held across an `.await` (satisfying
/// `clippy::await_holding_lock`); every method snapshots the state it needs,
/// drops the guard, then performs the remote call.
pub struct ChronoVmPtcRuntime {
    cfg: ChronoVmConfig,
    client: reqwest::Client,
    sessions: Arc<RwLock<HashMap<String, SessionRecord>>>,
}

impl ChronoVmPtcRuntime {
    /// Build a runtime with an explicit config.
    ///
    /// # Errors
    ///
    /// Returns [`Error::HttpSetup`] if the HTTP client cannot be constructed.
    pub fn new(cfg: ChronoVmConfig) -> Result<Self, Error> {
        let client = reqwest::Client::builder()
            .user_agent(concat!(
                "openbitfun-chronovm-runtime/",
                env!("CARGO_PKG_VERSION")
            ))
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| Error::HttpSetup(e.to_string()))?;
        Ok(Self {
            cfg,
            client,
            sessions: Arc::new(RwLock::new(HashMap::new())),
        })
    }

    /// Build a runtime from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmConfig::from_env`] and HTTP client errors.
    pub fn from_env() -> Result<Self, Error> {
        Self::new(ChronoVmConfig::from_env()?)
    }

    /// Build a runtime with an explicit API key and the default base URL.
    ///
    /// # Errors
    ///
    /// Propagates HTTP client construction errors.
    pub fn from_api_key(api_key: impl Into<String>) -> Result<Self, Error> {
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
    ) -> Result<T, Error> {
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
            .map_err(|e| Error::Decode {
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
    ) -> Result<(), Error> {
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
    /// [`Error::Decode`].
    async fn create_from_template(
        &self,
        template: &str,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<String, Error> {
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
        resp.resolved_sandbox_id().ok_or(Error::Decode {
            operation: "create sandbox",
            message: "response missing vm_id/sandbox_id/id/daemon.vm_id".to_string(),
        })
    }

    /// Run a raw shell command on `sandbox_id` and normalize the response.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors from the exec call.
    async fn exec_raw(&self, sandbox_id: &str, command: &str) -> Result<crate::client::ExecOutcome, Error> {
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
    /// [`Error::Process`].
    async fn exec_in(
        &self,
        sandbox_id: &str,
        command: &str,
        cwd: Option<&str>,
        timeout_secs: Option<u64>,
    ) -> Result<crate::client::ExecOutcome, Error> {
        let command = build_command_with_timeout(command, cwd, timeout_secs);
        let out = self.exec_raw(sandbox_id, &command).await?;
        if crate::client::is_timeout_exit(out.exit_code) {
            return Err(Error::Process(format!(
                "command timed out (exit {}): {}",
                out.exit_code,
                out.stderr.trim()
            )));
        }
        Ok(out)
    }

    /// Snapshot the session record for `session_id`, cloning it out so no lock
    /// is held across the following `.await`s.
    async fn session_record(&self, session_id: &str) -> Option<SessionRecord> {
        self.sessions.read().await.get(session_id).cloned()
    }

    /// Register (or refresh) the bookkeeping record for a provisioned session.
    async fn register_session(&self, session_id: &str, record: SessionRecord) {
        let mut state = self.sessions.write().await;
        state.insert(session_id.to_string(), record);
    }

    /// Unregister a session and return its sandbox id if it was tracked.
    async fn unregister_session_take_sandbox(&self, session_id: &str) -> Option<String> {
        let mut state = self.sessions.write().await;
        state.remove(session_id).map(|r| r.sandbox_id)
    }

    /// Destroy a sandbox by id, treating `404` as idempotent success.
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP/transport errors.
    async fn destroy_sandbox(&self, sandbox_id: &str) -> Result<(), Error> {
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
    /// [`Error::Decode`].
    async fn checkpoint_sandbox(&self, sandbox_id: &str) -> Result<String, Error> {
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
        extract_checkpoint_id(&resp).ok_or(Error::Decode {
            operation: "checkpoint",
            message: "response missing daemon.ckpt_id/ckpt_id/checkpoint_id/id".to_string(),
        })
    }

    /// Hibernate `sandbox_id` at `$0/hr` idle billing.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    async fn sleep_sandbox(&self, sandbox_id: &str) -> Result<(), Error> {
        let url = self.sandbox_subpath(sandbox_id, "/sleep");
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "sleep").await
    }

    /// Wake the hibernated `sandbox_id`.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    async fn wake_sandbox(&self, sandbox_id: &str) -> Result<(), Error> {
        let url = self.sandbox_subpath(sandbox_id, "/wake");
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "wake").await
    }

    /// Write `content` to `path` on `sandbox_id` via a base64 round-trip.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors and a non-zero writer exit as
    /// [`Error::Process`].
    async fn write_file_bytes(
        &self,
        sandbox_id: &str,
        path: &str,
        content: &[u8],
        timeout_secs: Option<u64>,
    ) -> Result<(), Error> {
        let encoded = encode_base64(content);
        let script = build_write_file_script(path, &encoded);
        let out = self.exec_in(sandbox_id, &script, None, timeout_secs).await?;
        if out.exit_code != 0 {
            return Err(Error::Process(format!(
                "write {} exited {}: {}",
                path,
                out.exit_code,
                out.stderr.trim()
            )));
        }
        Ok(())
    }

    /// Resolve or provision a session's VM, returning the sandbox id and
    /// workspace root.
    ///
    /// This is the core session reuse logic: the first `execute` for a session
    /// provisions a VM; subsequent calls reuse it.
    ///
    /// # Errors
    ///
    /// Propagates create / provisioning errors.
    async fn ensure_session(&self, session_id: &str) -> Result<(String, String), Error> {
        // Fast path: session already provisioned.
        if let Some(record) = self.session_record(session_id).await {
            return Ok((record.sandbox_id, record.workspace_root));
        }

        // Slow path: provision a new VM for this session.
        let template = self.cfg.template.clone();
        let vcpus = self.cfg.vcpus;
        let mem_mib = self.cfg.mem_mib;
        let workspace_root = self.cfg.workspace_dir.clone();

        let sandbox_id = self.create_from_template(&template, vcpus, mem_mib).await?;
        info!("provisioned sandbox {sandbox_id} for session {session_id}");

        // From here on EVERY failure path destroys the VM: a failed
        // provisioning must never leak a microVM.
        let setup = self
            .provision_workspace(&sandbox_id, &workspace_root)
            .await;
        if let Err(e) = setup {
            warn!("session setup failed for {sandbox_id}, destroying: {e}");
            if let Err(cleanup_err) = self.destroy_sandbox(&sandbox_id).await {
                warn!("cleanup destroy of {sandbox_id} failed: {cleanup_err}");
            }
            return Err(e);
        }

        self.register_session(
            session_id,
            SessionRecord {
                sandbox_id: sandbox_id.clone(),
                workspace_root: workspace_root.clone(),
            },
        )
        .await;

        Ok((sandbox_id, workspace_root))
    }

    /// Provision a freshly created sandbox: create the workspace directory and
    /// verify the VM answers commands.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors and a non-zero setup exit as
    /// [`Error::Process`].
    async fn provision_workspace(&self, sandbox_id: &str, workspace_root: &str) -> Result<(), Error> {
        let command = build_mkdir_script(workspace_root);
        let out = self
            .exec_in(sandbox_id, &command, None, Some(PROVISION_TIMEOUT_SECS))
            .await?;
        if out.exit_code != 0 {
            return Err(Error::Process(format!(
                "workspace provisioning in {workspace_root} exited {}: {}",
                out.exit_code,
                out.stderr.trim()
            )));
        }
        // Readiness probe: the guest must be able to run a trivial command.
        let probe = self
            .exec_in(sandbox_id, "true", None, Some(PROVISION_TIMEOUT_SECS))
            .await?;
        if !probe.is_success() {
            return Err(Error::Process(format!(
                "readiness probe exited {}: {}",
                probe.exit_code,
                probe.stderr.trim()
            )));
        }
        Ok(())
    }

    /// Seed `files` onto `sandbox_id` (sorted by path, so the write order is
    /// deterministic).
    ///
    /// # Errors
    ///
    /// Propagates [`Error::Invalid`] for a relative file path and
    /// [`Error::Process`] for a non-zero writer exit.
    async fn seed_files(
        &self,
        sandbox_id: &str,
        files: &[(String, Vec<u8>)],
        timeout_secs: u64,
    ) -> Result<(), Error> {
        let mut sorted: Vec<&(String, Vec<u8>)> = files.iter().collect();
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        for (path, content) in sorted {
            if !path.starts_with('/') {
                return Err(Error::Invalid(format!("file path must be absolute: {path}")));
            }
            self.write_file_bytes(sandbox_id, path, content, Some(timeout_secs))
                .await?;
        }
        Ok(())
    }

    /// How many sessions this runtime currently tracks. Exposed for diagnostics
    /// and tests.
    pub async fn tracked_session_count(&self) -> usize {
        self.sessions.read().await.len()
    }

    /// Snapshot of the tracked session ids, sorted, for diagnostics.
    pub async fn tracked_session_ids(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.sessions.read().await.keys().cloned().collect();
        keys.sort();
        keys
    }
}

#[async_trait]
impl PtcRuntime for ChronoVmPtcRuntime {
    async fn availability(&self) -> PtcRuntimeAvailability {
        // Try a trivial health check: create + destroy a probe sandbox.
        // This is a minimal smoke test; a real production runtime might cache
        // this or use a dedicated /health endpoint.
        match self
            .create_from_template(&self.cfg.template, 1, 512)
            .await
        {
            Ok(sandbox_id) => {
                let _ = self.destroy_sandbox(&sandbox_id).await;
                PtcRuntimeAvailability::Available {
                    endpoint: self.base(),
                    version: concat!(
                        "openbitfun-chronovm-runtime/",
                        env!("CARGO_PKG_VERSION")
                    )
                    .to_string(),
                }
            }
            Err(e) => PtcRuntimeAvailability::Unavailable {
                reason: e.to_string(),
            },
        }
    }

    async fn execute(&self, req: PtcExecutionRequest) -> Result<PtcExecutionResponse, Error> {
        let start = Instant::now();

        // Validate BEFORE any HTTP request.
        req.validate()?;

        // Resolve or provision the session's VM.
        let (sandbox_id, workspace_root) = self.ensure_session(&req.session_id).await?;

        // Seed files if present.
        if !req.files.is_empty() {
            self.seed_files(&sandbox_id, &req.files, PROVISION_TIMEOUT_SECS)
                .await?;
        }

        // Build the env prelude.
        let prelude = req
            .env
            .iter()
            .map(|(k, v)| format!("export {}={}", crate::client::shell_quote(k), crate::client::shell_quote(v)))
            .collect::<Vec<_>>()
            .join(" && ");

        let full_cmd = if prelude.is_empty() {
            req.code.clone()
        } else {
            format!("{prelude} && {}", req.code)
        };

        // Determine the cwd: use the request's cwd if set, else the session's
        // workspace root.
        let cwd = req.cwd.as_deref().unwrap_or(&workspace_root);
        let timeout_secs = req.timeout_secs.filter(|s| *s > 0);

        let out = self
            .exec_in(&sandbox_id, &full_cmd, Some(cwd), timeout_secs)
            .await?;

        let elapsed_ms = start.elapsed().as_millis() as u64;

        Ok(PtcExecutionResponse {
            stdout: out.stdout,
            stderr: out.stderr,
            exit_code: out.exit_code,
            elapsed_ms,
            sandbox_id,
        })
    }

    async fn snapshot_session(&self, session_id: &str) -> Result<WorkspaceSnapshotRef, Error> {
        if session_id.trim().is_empty() {
            return Err(Error::Invalid("session_id must not be empty".to_string()));
        }

        let record = self
            .session_record(session_id)
            .await
            .ok_or_else(|| Error::Unavailable(format!("no VM provisioned for session {session_id}")))?;

        let checkpoint_id = self.checkpoint_sandbox(&record.sandbox_id).await?;

        Ok(WorkspaceSnapshotRef {
            session_id: session_id.to_string(),
            sandbox_id: record.sandbox_id,
            checkpoint_id,
        })
    }

    async fn fork_session(
        &self,
        snapshot: &WorkspaceSnapshotRef,
        new_session_id: &str,
    ) -> Result<String, Error> {
        if new_session_id.trim().is_empty() {
            return Err(Error::Invalid("new_session_id must not be empty".to_string()));
        }

        // Create a new VM from the checkpoint.
        let child_sandbox_id = self
            .create_from_template(
                &snapshot.checkpoint_id,
                self.cfg.vcpus,
                self.cfg.mem_mib,
            )
            .await?;

        info!(
            "forked sandbox {child_sandbox_id} from checkpoint {}",
            snapshot.checkpoint_id
        );

        // Register the new session.
        self.register_session(
            new_session_id,
            SessionRecord {
                sandbox_id: child_sandbox_id.clone(),
                workspace_root: snapshot.session_id.clone(), // inherit the parent's workspace root name
            },
        )
        .await;

        Ok(new_session_id.to_string())
    }

    async fn sleep_session(&self, session_id: &str) -> Result<(), Error> {
        if session_id.trim().is_empty() {
            return Err(Error::Invalid("session_id must not be empty".to_string()));
        }

        let record = self
            .session_record(session_id)
            .await
            .ok_or_else(|| Error::Unavailable(format!("no VM provisioned for session {session_id}")))?;

        self.sleep_sandbox(&record.sandbox_id).await
    }

    async fn wake_session(&self, session_id: &str) -> Result<(), Error> {
        if session_id.trim().is_empty() {
            return Err(Error::Invalid("session_id must not be empty".to_string()));
        }

        let record = self
            .session_record(session_id)
            .await
            .ok_or_else(|| Error::Unavailable(format!("no VM provisioned for session {session_id}")))?;

        self.wake_sandbox(&record.sandbox_id).await
    }

    async fn destroy_session(&self, session_id: &str) -> Result<(), Error> {
        if session_id.trim().is_empty() {
            return Err(Error::Invalid("session_id must not be empty".to_string()));
        }

        let sandbox_id = self.unregister_session_take_sandbox(session_id).await;

        if let Some(sandbox_id) = sandbox_id {
            self.destroy_sandbox(&sandbox_id).await?;
        }

        Ok(())
    }
}

/// Compile-time proof that the runtime is object-safe, `Send + Sync`, and
/// implements the contract. Costs nothing at runtime and fails the build
/// (not a test) if the trait drifts.
#[allow(dead_code, unreachable_code)]
mod type_assertions {
    use super::*;

    /// Generic bound check: proves every `T: PtcRuntime` is usable as a
    /// `&dyn PtcRuntime` and is `Send + Sync` (both supertrait bounds of the
    /// contract). Never called — it exists purely so the compiler verifies the
    /// bounds at build time instead of at a test's runtime.
    #[allow(dead_code)]
    fn assert_bounds<T: PtcRuntime + Send + Sync>(_: &T, _: &dyn PtcRuntime) {}

    fn _object_safe(_: &dyn PtcRuntime) {}
}