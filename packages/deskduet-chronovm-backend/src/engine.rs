//! [`ChronoVmEngine`]: the shared ChronoVM Edge REST machinery behind the
//! DeskDuet ChronoVM backend.
//!
//! The engine owns the HTTP client, the config, and an in-memory registry of
//! sandboxes it has created OR FORKED (keyed by a caller-chosen logical name)
//! so that `exec` / `write_file` / `read_file` / `checkpoint` / `fork` /
//! `sleep` / `wake` / `destroy` can reference a desktop VM by name rather
//! than requiring the raw sandbox id every time.
//!
//! # Wire rules enforced here
//!
//! 1. The public sandbox id is ALWAYS parsed from top-level
//!    `vm_id` -> `sandbox_id` -> `id` FIRST; `daemon.*` is last-resort only.
//! 2. Create/fork: `POST /edge/v1/sandboxes` with `{"template","vcpus","mem_mib"}`.
//! 3. Exec: `POST /edge/v1/sandboxes/{id}/exec` with `{"command": "..."}`,
//!    wrapped in the `__DESKDUET_CVM_EXIT__:%s` printf sentinel footer.
//! 4. `timeout <secs>` wraps the whole `cd && cmd` pipeline in `sh -c`, so
//!    POSIX `timeout` never tries to exec the `cd` builtin.
//! 5. File I/O round-trips through base64 with `mkdir -p "$(dirname ...)"`
//!    and full ASCII-whitespace stripping before decode.
//! 6. Checkpoint is SINGULAR `POST .../checkpoint` with `{}` -> `daemon.ckpt_id`;
//!    fork creates a new sandbox with `template: ckpt_id` AND registers the
//!    forked logical name.
//! 7. No lock is ever held across an `.await` (satisfying
//!    `clippy::await_holding_lock`).

use std::collections::HashMap;
use std::sync::Arc;

use tokio::sync::RwLock;
use tracing::{debug, info, warn};

use crate::client::{
    build_command_with_timeout, build_mkdir_script, build_read_file_script,
    build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
    extract_checkpoint_id, map_status_error, map_transport_error, ChronoVmConfig,
    CreateSandboxRequest, CreateSandboxResponse, ExecRequestPayload, ExecOutcome, ExecResponse,
    DEFAULT_BASE_URL,
};
use crate::error::Error;

/// Wall-clock budget (seconds) applied to provisioning and readiness calls.
const PROVISION_TIMEOUT_SECS: u64 = 120;

/// Bookkeeping tracked per caller-chosen logical name.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SandboxRecord {
    /// The underlying ChronoVM sandbox id.
    sandbox_id: String,
    /// Template id the sandbox was created from (or checkpoint id when
    /// forked), if known at registration time.
    template: Option<String>,
}

/// Shared ChronoVM Edge REST engine for the DeskDuet backend.
///
/// One KVM microVM per registered logical name. State lives in an
/// `Arc<RwLock<HashMap<...>>>`.
///
/// CRITICAL: BOTH created and forked sandboxes get registered under their
/// logical name so every lifecycle call resolves identically.
///
/// CRITICAL: no lock is held across an `.await` (satisfying
/// `clippy::await_holding_lock`); every method snapshots the state it needs,
/// drops the guard, then performs the remote call.
#[derive(Debug)]
pub struct ChronoVmEngine {
    cfg: ChronoVmConfig,
    client: reqwest::Client,
    sandboxes: Arc<RwLock<HashMap<String, SandboxRecord>>>,
}

impl ChronoVmEngine {
    /// Build an engine with an explicit config.
    ///
    /// # Errors
    ///
    /// Returns [`Error::HttpSetup`] if the HTTP client cannot be constructed.
    pub fn new(cfg: ChronoVmConfig) -> Result<Self, Error> {
        let client = reqwest::Client::builder()
            .user_agent(concat!(
                "deskduet-chronovm-backend/",
                env!("CARGO_PKG_VERSION")
            ))
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| Error::HttpSetup(e.to_string()))?;
        Ok(Self {
            cfg,
            client,
            sandboxes: Arc::new(RwLock::new(HashMap::new())),
        })
    }

    /// Build an engine from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmConfig::from_env`] and HTTP client errors.
    pub fn from_env() -> Result<Self, Error> {
        Self::new(ChronoVmConfig::from_env()?)
    }

    /// Build an engine with an explicit API key and the default base URL.
    ///
    /// # Errors
    ///
    /// Propagates HTTP client construction errors.
    pub fn from_api_key(api_key: impl Into<String>) -> Result<Self, Error> {
        Self::new(ChronoVmConfig::new(DEFAULT_BASE_URL, api_key))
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
    pub async fn create_sandbox(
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
        resp.extract_sandbox_id().ok_or(Error::Decode {
            operation: "create sandbox",
            message: "response missing vm_id/sandbox_id/id/daemon.vm_id".to_string(),
        })
    }

    /// Run a raw shell command on `sandbox_id` and normalize the response.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors from the exec call.
    pub async fn exec_raw(&self, sandbox_id: &str, command: &str) -> Result<ExecOutcome, Error> {
        let url = format!("{}/edge/v1/sandboxes/{}/exec", self.base(), sandbox_id);
        let wrapped = build_wrapped_command(command);
        let body = ExecRequestPayload { command: wrapped };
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
    pub async fn exec_in(
        &self,
        sandbox_id: &str,
        command: &str,
        cwd: Option<&str>,
        timeout_secs: Option<u64>,
    ) -> Result<ExecOutcome, Error> {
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

    async fn record(&self, name: &str) -> Option<SandboxRecord> {
        self.sandboxes.read().await.get(name).cloned()
    }

    /// Resolve a caller-chosen logical name to the underlying sandbox id.
    /// Unknown names pass through unchanged (raw sandbox id semantics).
    #[must_use]
    pub async fn resolve_sandbox_id(&self, name: &str) -> String {
        match self.record(name).await {
            Some(rec) => rec.sandbox_id,
            None => name.to_string(),
        }
    }

    /// Register a caller-chosen logical `name` pointing at an existing
    /// `sandbox_id`.
    pub async fn register_sandbox(&self, name: &str, sandbox_id: String) {
        self.register(
            name,
            SandboxRecord {
                sandbox_id,
                template: None,
            },
        )
        .await;
    }

    /// Register a caller-chosen logical `name` pointing at an existing
    /// `sandbox_id`, recording which template (or checkpoint id) produced it.
    pub async fn register_sandbox_with_template(
        &self,
        name: &str,
        sandbox_id: String,
        template: impl Into<String>,
    ) {
        self.register(
            name,
            SandboxRecord {
                sandbox_id,
                template: Some(template.into()),
            },
        )
        .await;
    }

    /// Whether this engine tracks the logical `name`.
    #[must_use]
    pub async fn is_tracked(&self, name: &str) -> bool {
        self.sandboxes.read().await.contains_key(name)
    }

    /// Template (or checkpoint id) a tracked name was provisioned from.
    #[must_use]
    pub async fn template_for(&self, name: &str) -> Option<String> {
        self.sandboxes
            .read()
            .await
            .get(name)
            .and_then(|r| r.template.clone())
    }

    async fn register(&self, name: &str, record: SandboxRecord) {
        let mut state = self.sandboxes.write().await;
        state.insert(name.to_string(), record);
    }

    /// Unregister a name and return its sandbox id if it was tracked.
    pub async fn unregister_take_sandbox(&self, name: &str) -> Option<String> {
        let mut state = self.sandboxes.write().await;
        state.remove(name).map(|r| r.sandbox_id)
    }

    /// Create a new sandbox under `name`, provision its workspace, and
    /// register it. Returns the underlying sandbox id.
    ///
    /// Every failure path destroys the VM so a failed provisioning never
    /// leaks a microVM.
    ///
    /// # Errors
    ///
    /// Propagates create / provisioning errors.
    pub async fn create_registered_sandbox(
        &self,
        name: &str,
        template: &str,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<String, Error> {
        let sandbox_id = self.create_sandbox(template, vcpus, mem_mib).await?;
        info!("created sandbox {sandbox_id} for name {name}");

        let workspace_root = self.cfg.workspace_dir.clone();
        if let Err(e) = self.provision_workspace(&sandbox_id, &workspace_root).await {
            warn!("setup failed for {sandbox_id}, destroying: {e}");
            if let Err(cleanup_err) = self.destroy_sandbox(&sandbox_id).await {
                warn!("cleanup destroy of {sandbox_id} failed: {cleanup_err}");
            }
            return Err(e);
        }

        self.register(
            name,
            SandboxRecord {
                sandbox_id: sandbox_id.clone(),
                template: Some(template.to_string()),
            },
        )
        .await;

        Ok(sandbox_id)
    }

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

    /// Destroy a sandbox by id, treating `404` as idempotent success.
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP/transport errors.
    pub async fn destroy_sandbox(&self, sandbox_id: &str) -> Result<(), Error> {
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
    pub async fn checkpoint_sandbox(&self, sandbox_id: &str) -> Result<String, Error> {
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

    /// Hibernate `sandbox_id` at `$0/hr`.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    pub async fn sleep_sandbox(&self, sandbox_id: &str) -> Result<(), Error> {
        let url = self.sandbox_subpath(sandbox_id, "/sleep");
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "sleep").await
    }

    /// Wake the hibernated `sandbox_id`.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    pub async fn wake_sandbox(&self, sandbox_id: &str) -> Result<(), Error> {
        let url = self.sandbox_subpath(sandbox_id, "/wake");
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "wake").await
    }

    /// Fork a sandbox from a checkpoint.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors.
    pub async fn fork_sandbox(
        &self,
        ckpt_id: &str,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<String, Error> {
        let req = CreateSandboxRequest {
            template: ckpt_id.to_string(),
            vcpus,
            mem_mib,
        };
        let resp: CreateSandboxResponse = Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &self.sandboxes_url(),
            &self.cfg.api_key,
            &req,
            "fork sandbox",
        )
        .await?;
        resp.extract_sandbox_id().ok_or(Error::Decode {
            operation: "fork sandbox",
            message: "response missing vm_id/sandbox_id/id/daemon.vm_id".to_string(),
        })
    }

    /// Fork a sandbox from a checkpoint and auto-register the FORKED logical
    /// name, so `resolve_sandbox_id` / `destroy_registered_sandbox` work on
    /// the new desktop exactly like a freshly created one.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors from fork.
    pub async fn fork_registered_sandbox(
        &self,
        ckpt_id: &str,
        name: &str,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<String, Error> {
        let sandbox_id = self.fork_sandbox(ckpt_id, vcpus, mem_mib).await?;
        info!("forked sandbox {sandbox_id} registered as {name}");
        self.register_sandbox_with_template(name, sandbox_id.clone(), ckpt_id)
            .await;
        Ok(sandbox_id)
    }

    /// Write `content` to `path` on `sandbox_id` via a base64 round-trip.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors and a non-zero writer exit as
    /// [`Error::Process`].
    pub async fn write_file_bytes(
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
                "write {path} exited {}: {}",
                out.exit_code,
                out.stderr.trim()
            )));
        }
        Ok(())
    }

    /// Read `path` from `sandbox_id` via a base64 round-trip.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors, a non-zero reader exit, or a base64 decode
    /// failure.
    pub async fn read_file_bytes(
        &self,
        sandbox_id: &str,
        path: &str,
        timeout_secs: Option<u64>,
    ) -> Result<Vec<u8>, Error> {
        let script = build_read_file_script(path);
        let out = self.exec_in(sandbox_id, &script, None, timeout_secs).await?;
        if out.exit_code != 0 {
            return Err(Error::Process(format!(
                "read {path} exited {}: {}",
                out.exit_code,
                out.stderr.trim()
            )));
        }
        decode_base64_lenient(&out.stdout).ok_or(Error::Decode {
            operation: "read file",
            message: format!("stdout for {path} was not valid base64"),
        })
    }

    /// Destroy a sandbox and unregister it from the registry. 404s from the
    /// API are idempotent success.
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP/transport errors from destroy.
    pub async fn destroy_registered_sandbox(&self, name: &str) -> Result<(), Error> {
        let sandbox_id = self.unregister_take_sandbox(name).await;
        if let Some(id) = sandbox_id {
            self.destroy_sandbox(&id).await?;
        }
        Ok(())
    }

    /// How many sandboxes this engine currently tracks. Exposed for
    /// diagnostics and tests.
    #[must_use]
    pub async fn tracked_sandbox_count(&self) -> usize {
        self.sandboxes.read().await.len()
    }

    /// Snapshot of the tracked sandbox names, sorted, for diagnostics.
    #[must_use]
    pub async fn tracked_sandbox_names(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.sandboxes.read().await.keys().cloned().collect();
        keys.sort();
        keys
    }

    /// Destroy ALL tracked sandboxes cleanly.
    ///
    /// # Errors
    ///
    /// Returns the first error encountered (best-effort, continues on
    /// individual failures).
    pub async fn destroy_all_sandboxes(&self) -> Result<(), Error> {
        let names = self.tracked_sandbox_names().await;
        let mut first_err: Option<Error> = None;
        for name in names {
            if let Err(e) = self.destroy_registered_sandbox(&name).await {
                warn!("failed to destroy {name} during cleanup: {e}");
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
        }
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}
