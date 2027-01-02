//! ChronoVM Edge REST engine for Zeroboot cloud overflow.

use std::collections::HashMap;
use std::sync::Arc;

use tokio::sync::RwLock;
use tracing::{debug, info, warn};

use crate::client::{
    build_command_with_timeout, build_mkdir_script, build_read_file_script,
    build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
    extract_checkpoint_id, is_timeout_exit, map_status_error, map_transport_error,
    ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, ExecOutcome, ExecRequestPayload,
    ExecResponse, DEFAULT_BASE_URL,
};
use crate::error::Error;

/// Wall-clock budget for workspace provisioning commands.
const PROVISION_TIMEOUT_SECS: u64 = 120;

#[derive(Debug, Clone, PartialEq, Eq)]
struct SandboxRecord {
    sandbox_id: String,
}

/// Shared ChronoVM Edge REST engine for Zeroboot cloud overflow.
///
/// Tracks logical instance names mapped to concrete sandbox ids, and owns
/// the raw REST surface (create/exec/file I/O/checkpoint/fork/sleep/wake/destroy).
#[derive(Debug)]
pub struct ChronoVmEngine {
    cfg: ChronoVmConfig,
    client: reqwest::Client,
    sandboxes: Arc<RwLock<HashMap<String, SandboxRecord>>>,
}

impl ChronoVmEngine {
    /// Build engine with explicit config.
    ///
    /// # Errors
    /// Returns [`Error::HttpSetup`] on client build failure.
    pub fn new(cfg: ChronoVmConfig) -> Result<Self, Error> {
        let client = reqwest::Client::builder()
            .user_agent(concat!(
                "zeroboot-chronovm-cloud/",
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

    /// Build engine from env.
    ///
    /// # Errors
    /// Propagates config/env/client errors.
    pub fn from_env() -> Result<Self, Error> {
        Self::new(ChronoVmConfig::from_env()?)
    }

    /// Build engine with API key and the default base URL.
    ///
    /// # Errors
    /// Propagates client build errors.
    pub fn from_api_key(api_key: impl Into<String>) -> Result<Self, Error> {
        Self::new(ChronoVmConfig::new(DEFAULT_BASE_URL, api_key))
    }

    /// Accessor for config.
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
        format!("{}{suffix}", self.sandbox_url(sandbox_id))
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
        resp.json::<T>().await.map_err(|e| Error::Decode {
            operation,
            message: e.to_string(),
        })
    }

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

    /// Create a sandbox and return its concrete id.
    ///
    /// # Errors
    /// Propagates HTTP/decode errors.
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

    /// Run a raw command, wrapping it with the Zeroboot exit sentinel.
    ///
    /// # Errors
    /// Propagates HTTP/decode errors.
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

    /// Run a command in an optional cwd with optional env and wall-clock timeout.
    ///
    /// # Errors
    /// Propagates HTTP errors and maps timeout-like exits to [`Error::Timeout`].
    pub async fn exec_in(
        &self,
        sandbox_id: &str,
        command: &str,
        cwd: Option<&str>,
        env: Option<&std::collections::HashMap<String, String>>,
        timeout_secs: Option<u64>,
    ) -> Result<ExecOutcome, Error> {
        let command = build_command_with_timeout(command, cwd, env, timeout_secs);
        let out = self.exec_raw(sandbox_id, &command).await?;
        if is_timeout_exit(out.exit_code) {
            return Err(Error::Timeout(format!(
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

    /// Resolve a logical name to a sandbox id (falls back to the name itself).
    #[must_use]
    pub async fn resolve_sandbox_id(&self, name: &str) -> String {
        match self.record(name).await {
            Some(rec) => rec.sandbox_id,
            None => name.to_string(),
        }
    }

    /// Register a logical name against an existing sandbox id.
    pub async fn register_sandbox(&self, name: &str, sandbox_id: String) {
        self.register(name, SandboxRecord { sandbox_id }).await;
    }

    async fn register(&self, name: &str, record: SandboxRecord) {
        self.sandboxes.write().await.insert(name.to_string(), record);
    }

    /// Unregister a logical name, returning its sandbox id if present.
    pub async fn unregister_take_sandbox(&self, name: &str) -> Option<String> {
        self.sandboxes.write().await.remove(name).map(|r| r.sandbox_id)
    }

    /// Create + provision + register a sandbox under a logical name.
    ///
    /// On provisioning failure the sandbox is destroyed best-effort before
    /// the error is returned.
    ///
    /// # Errors
    /// Propagates create/provision errors.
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

        self.register(name, SandboxRecord { sandbox_id: sandbox_id.clone() })
            .await;

        Ok(sandbox_id)
    }

    async fn provision_workspace(
        &self,
        sandbox_id: &str,
        workspace_root: &str,
    ) -> Result<(), Error> {
        let command = build_mkdir_script(workspace_root);
        let out = self
            .exec_in(sandbox_id, &command, None, None, Some(PROVISION_TIMEOUT_SECS))
            .await?;
        if out.exit_code != 0 {
            return Err(Error::Process(format!(
                "workspace provisioning in {workspace_root} exited {}: {}",
                out.exit_code,
                out.stderr.trim()
            )));
        }
        let probe = self
            .exec_in(sandbox_id, "true", None, None, Some(PROVISION_TIMEOUT_SECS))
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

    /// Destroy a sandbox idempotently (404 is treated as success).
    ///
    /// # Errors
    /// Propagates non-404 errors.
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

    /// Checkpoint a sandbox (Merkle CoW) and return the checkpoint id.
    ///
    /// # Errors
    /// Propagates HTTP/decode errors.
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

    /// Sleep a sandbox at `$0/hr`.
    ///
    /// # Errors
    /// Propagates HTTP errors.
    pub async fn sleep_sandbox(&self, sandbox_id: &str) -> Result<(), Error> {
        let url = self.sandbox_subpath(sandbox_id, "/sleep");
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "sleep").await
    }

    /// Wake a sleeping sandbox.
    ///
    /// # Errors
    /// Propagates HTTP errors.
    pub async fn wake_sandbox(&self, sandbox_id: &str) -> Result<(), Error> {
        let url = self.sandbox_subpath(sandbox_id, "/wake");
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "wake").await
    }

    /// Fork a new sandbox from a checkpoint id (Merkle CoW).
    ///
    /// # Errors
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

    /// Fork from a checkpoint and register the result under a logical name.
    ///
    /// # Errors
    /// Propagates fork errors.
    pub async fn fork_registered_sandbox(
        &self,
        ckpt_id: &str,
        name: &str,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<String, Error> {
        let sandbox_id = self.fork_sandbox(ckpt_id, vcpus, mem_mib).await?;
        info!("forked sandbox {sandbox_id} from checkpoint {ckpt_id} as name {name}");
        self.register_sandbox(name, sandbox_id.clone()).await;
        Ok(sandbox_id)
    }

    /// Write bytes to a path inside the microVM via base64 transport.
    ///
    /// # Errors
    /// Propagates exec/process errors.
    pub async fn write_file_bytes(
        &self,
        sandbox_id: &str,
        path: &str,
        content: &[u8],
        timeout_secs: Option<u64>,
    ) -> Result<(), Error> {
        let encoded = encode_base64(content);
        let script = build_write_file_script(path, &encoded);
        let out = self.exec_in(sandbox_id, &script, None, None, timeout_secs).await?;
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

    /// Read bytes from a path inside the microVM via base64 transport.
    ///
    /// # Errors
    /// Propagates exec/process/decode errors.
    pub async fn read_file_bytes(
        &self,
        sandbox_id: &str,
        path: &str,
        timeout_secs: Option<u64>,
    ) -> Result<Vec<u8>, Error> {
        let script = build_read_file_script(path);
        let out = self.exec_in(sandbox_id, &script, None, None, timeout_secs).await?;
        if out.exit_code != 0 {
            return Err(Error::Process(format!(
                "read {} exited {}: {}",
                path,
                out.exit_code,
                out.stderr.trim()
            )));
        }
        decode_base64_lenient(&out.stdout).ok_or(Error::Decode {
            operation: "read file",
            message: format!("stdout for {path} was not valid base64"),
        })
    }

    /// Destroy and unregister a logical name.
    ///
    /// # Errors
    /// Propagates destroy errors.
    pub async fn destroy_registered_sandbox(&self, name: &str) -> Result<(), Error> {
        let sandbox_id = self.unregister_take_sandbox(name).await;
        if let Some(id) = sandbox_id {
            self.destroy_sandbox(&id).await?;
        }
        Ok(())
    }

    /// Count tracked sandboxes.
    #[must_use]
    pub async fn tracked_sandbox_count(&self) -> usize {
        self.sandboxes.read().await.len()
    }

    /// List tracked names, sorted.
    #[must_use]
    pub async fn tracked_sandbox_names(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.sandboxes.read().await.keys().cloned().collect();
        keys.sort();
        keys
    }

    /// Destroy all tracked sandboxes; returns the first cleanup error, if any.
    ///
    /// # Errors
    /// Returns the first cleanup error encountered.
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

    /// Create a cloned engine sharing config and HTTP client but with its own
    /// sandbox registry, for parallel fork tracks.
    #[must_use]
    pub fn clone_for_parallel(&self) -> Self {
        Self {
            cfg: self.cfg.clone(),
            client: self.client.clone(),
            sandboxes: Arc::new(RwLock::new(HashMap::new())),
        }
    }
}