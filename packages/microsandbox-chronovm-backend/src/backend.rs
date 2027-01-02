//! The microsandbox `SandboxOps` trait (re-declared inline to avoid pulling
//! in the full microsandbox workspace) and its ChronoVM-backed
//! implementation, `ChronoVmSandboxOps`.
//!
//! Mirrors `superradcompany/microsandbox`'s `sdk/rust/lib/context/sandbox.rs`
//! contract: lifecycle (create/start/get/list/stop/kill/remove) plus
//! `SandboxHandle`-level exec/file-I/O and ChronoVM superpowers
//! (checkpoint/fork/sleep/wake).

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::RwLock;

use crate::client::{
    build_command_with_timeout, build_read_file_script, build_wrapped_command,
    build_write_file_script, decode_base64_lenient, encode_base64, extract_exit_code,
    ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, ExecRequestPayload,
    ExecResponse, CMD_DONE_PREFIX, EXIT_SENTINEL_PREFIX,
};
use crate::error::Error;
use crate::types::{ExecOutput, SandboxConfig, SandboxIdentity, SandboxRecord, SandboxStatus};

/// A boxed, object-safe future alias used by the [`SandboxOps`] trait.
///
/// Mirrors microsandbox's `BoxFuture` type alias exactly.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Default graceful-stop budget, mirroring microsandbox's
/// `DEFAULT_STOP_TIMEOUT`.
pub const DEFAULT_STOP_TIMEOUT: Duration = Duration::from_secs(10);

/// The microsandbox `SandboxOps` trait, re-declared inline to avoid pulling
/// in the full microsandbox workspace. This mirrors
/// `superradcompany/microsandbox`'s `sdk/rust/lib/context/sandbox.rs`
/// contract.
///
/// Object-safe (`dyn SandboxOps`) and `Send + Sync` so a single backend can
/// be shared across async tasks.
pub trait SandboxOps: Send + Sync {
    /// Suggested budget for callers choosing a bounded graceful-stop
    /// observation.
    fn default_stop_timeout(&self) -> Duration {
        DEFAULT_STOP_TIMEOUT
    }

    /// Create a sandbox. When `start` is `false`, the sandbox is created in a
    /// stopped/deferred state and [`SandboxOps::start`] must be called to
    /// boot it.
    fn create<'a>(&'a self, config: SandboxConfig, start: bool) -> BoxFuture<'a, Result<SandboxHandle, Error>>;

    /// Create a sandbox that must survive after the creating process exits.
    fn create_detached<'a>(&'a self, config: SandboxConfig) -> BoxFuture<'a, Result<SandboxHandle, Error>>;

    /// Start a stopped sandbox by name.
    fn start<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<SandboxHandle, Error>>;

    /// Start a stopped sandbox by name in detached mode.
    fn start_detached<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<SandboxHandle, Error>>;

    /// Start the exact persisted sandbox identified by `identity`.
    fn start_identified<'a>(
        &'a self,
        name: &'a str,
        identity: SandboxIdentity,
    ) -> BoxFuture<'a, Result<SandboxHandle, Error>>;

    /// Get a sandbox record by name.
    fn get<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<SandboxRecord, Error>>;

    /// List all known sandbox records.
    fn list<'a>(&'a self) -> BoxFuture<'a, Result<Vec<SandboxRecord>, Error>>;

    /// Stop a running sandbox by name (graceful).
    fn stop<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<(), Error>>;

    /// Kill a running sandbox by name (force).
    fn kill<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<(), Error>>;

    /// Remove/destroy a sandbox by name.
    fn remove<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<(), Error>>;
}

/// Internal state for one managed sandbox.
#[derive(Debug, Clone)]
struct SandboxEntry {
    name: String,
    sandbox_id: String,
    template: String,
    workdir: Option<String>,
    env: HashMap<String, String>,
    status: SandboxStatus,
}

impl SandboxEntry {
    /// Render the environment prefix that exports this sandbox's configured
    /// env vars before the command runs, e.g. `export FOO='bar' && `.
    #[must_use]
    fn env_prefix(&self) -> String {
        if self.env.is_empty() {
            return String::new();
        }
        let mut sorted: Vec<_> = self.env.iter().collect();
        sorted.sort_by_key(|(k, _)| k.as_str());
        let mut out = String::new();
        for (k, v) in sorted {
            out.push_str(&format!(
                "export {}={} && ",
                crate::client::shell_quote(k),
                crate::client::shell_quote(v)
            ));
        }
        out
    }
}

/// ChronoVM-backed microsandbox backend.
///
/// Manages multiple named sandboxes, each backed by a ChronoVM Edge KVM
/// microVM. State lives in an `Arc<RwLock<...>>` so the backend can be
/// cloned cheaply (via [`Arc`]) and shared across tasks.
///
/// CRITICAL: no lock is held across an `.await` (satisfying
/// `clippy::await_holding_lock`); each method snapshots the state it needs,
/// drops the guard, then performs the remote call.
pub struct ChronoVmSandboxOps {
    cfg: ChronoVmConfig,
    client: reqwest::Client,
    state: Arc<RwLock<HashMap<String, SandboxEntry>>>,
}

impl ChronoVmSandboxOps {
    /// Build a backend with an explicit config.
    ///
    /// # Errors
    ///
    /// Returns [`Error::HttpSetup`] if the HTTP client cannot be constructed.
    pub fn new(cfg: ChronoVmConfig) -> Result<Self, Error> {
        let client = reqwest::Client::builder()
            .user_agent(concat!(
                "microsandbox-chronovm-backend/",
                env!("CARGO_PKG_VERSION")
            ))
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| Error::HttpSetup(e.to_string()))?;
        Ok(Self {
            cfg,
            client,
            state: Arc::new(RwLock::new(HashMap::new())),
        })
    }

    /// Build a backend from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmConfig::from_env`] and HTTP client errors.
    pub fn from_env() -> Result<Self, Error> {
        Self::new(ChronoVmConfig::from_env()?)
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
            .map_err(|e| Error::Remote {
                operation,
                message: e.to_string(),
            })?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(Error::Remote {
                operation,
                message: format!("HTTP {status}: {text}"),
            });
        }
        resp.json::<T>()
            .await
            .map_err(|e| Error::Decode {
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
            .map_err(|e| Error::Remote {
                operation,
                message: e.to_string(),
            })?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(Error::Remote {
                operation,
                message: format!("HTTP {status}: {text}"),
            });
        }
        Ok(())
    }



    /// Create a sandbox from a template and return its public id.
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

    /// Snapshot the entry for `name`, cloning it out so no lock is held
    /// across the following `.await`s.
    async fn entry(&self, name: &str) -> Result<SandboxEntry, Error> {
        let state = self.state.read().await;
        state
            .get(name)
            .cloned()
            .ok_or_else(|| Error::NotFound(name.to_string()))
    }

    async fn set_status(&self, name: &str, status: SandboxStatus) {
        let mut state = self.state.write().await;
        if let Some(entry) = state.get_mut(name) {
            entry.status = status;
        }
    }



    /// Destroy a sandbox by id, even when it was never registered locally
    /// (e.g. a VM produced by `fork`). `404` is treated as idempotent success.
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP/transport errors.
    pub async fn destroy_sandbox_by_id(&self, sandbox_id: &str) -> Result<(), Error> {
        self.destroy(sandbox_id).await
    }

    /// Destroy a sandbox by id. `404` is treated as idempotent success.
    async fn destroy(&self, sandbox_id: &str) -> Result<(), Error> {
        let url = self.sandbox_url(sandbox_id);
        let resp = self
            .client
            .delete(&url)
            .bearer_auth(&self.cfg.api_key)
            .send()
            .await
            .map_err(|e| Error::Remote {
                operation: "destroy",
                message: e.to_string(),
            })?;
        let status = resp.status();
        if status.is_success() || status.as_u16() == 404 {
            Ok(())
        } else {
            let text = resp.text().await.unwrap_or_default();
            Err(Error::Remote {
                operation: "destroy",
                message: format!("HTTP {status}: {text}"),
            })
        }
    }

    /// Build a [`SandboxHandle`] bound to a freshly-tracked entry.
    fn make_handle(&self, entry: SandboxEntry) -> SandboxHandle {
        SandboxHandle {
            client: self.client.clone(),
            cfg: self.cfg.clone(),
            entry,
        }
    }
}

/// A live handle to a single ChronoVM-backed sandbox, exposing
/// `exec`/`write_file`/`read_file` plus ChronoVM superpowers
/// (`checkpoint`/`fork`/`sleep`/`wake`).
///
/// The handle owns cheap clones of the HTTP client and config, so it can be
/// `Send + Sync` and moved across tasks independently of the backend that
/// produced it.
#[derive(Clone)]
pub struct SandboxHandle {
    client: reqwest::Client,
    cfg: ChronoVmConfig,
    entry: SandboxEntry,
}

impl SandboxHandle {
    /// The sandbox's name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.entry.name
    }

    /// The ChronoVM sandbox id.
    #[must_use]
    pub fn sandbox_id(&self) -> &str {
        &self.entry.sandbox_id
    }

    /// The current lifecycle status as last observed locally.
    #[must_use]
    pub fn status(&self) -> SandboxStatus {
        self.entry.status
    }

    /// Reconstruct a lightweight [`ChronoVmSandboxOps`] view of the backend
    /// this handle belongs to, so superpowers like [`SandboxHandle::fork`] can
    /// reuse the backend's create/exec plumbing without a shared lock.
    #[must_use]
    pub(crate) fn backend(&self) -> ChronoVmSandboxOps {
        ChronoVmSandboxOps {
            cfg: self.cfg.clone(),
            client: self.client.clone(),
            state: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// Execute a shell command inside the sandbox.
    ///
    /// `timeout_secs` applies `timeout <secs>` BEFORE `cd <workdir> && ...`.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors from the exec call.
    pub async fn exec(&self, cmd: &str, timeout_secs: Option<u64>) -> Result<ExecOutput, Error> {
        let env_prefix = self.entry.env_prefix();
        let command = format!(
            "{env_prefix}{}",
            build_command_with_timeout(cmd, self.entry.workdir.as_deref(), timeout_secs)
        );
        self.exec_on(&self.entry.sandbox_id, &command).await
    }

    async fn exec_on(&self, sandbox_id: &str, command: &str) -> Result<ExecOutput, Error> {
        let url = format!(
            "{}/edge/v1/sandboxes/{}/exec",
            self.cfg.base_url.trim_end_matches('/'),
            sandbox_id
        );
        let wrapped = build_wrapped_command(command);
        let body = ExecRequestPayload { command: &wrapped };
        let resp: ExecResponse = ChronoVmSandboxOps::send_json(
            &self.client,
            reqwest::Method::POST,
            &url,
            &self.cfg.api_key,
            &body,
            "exec",
        )
        .await?;
        let stdout_raw = resp.raw_stdout();
        let (clean_stdout, sentinel_code) = extract_exit_code(&stdout_raw);
        let exit_code = if stdout_raw.contains(EXIT_SENTINEL_PREFIX)
            || stdout_raw.contains(CMD_DONE_PREFIX)
        {
            sentinel_code
        } else {
            resp.daemon_exit_code()
        };
        Ok(ExecOutput {
            stdout: clean_stdout,
            stderr: resp.raw_stderr(),
            exit_code,
        })
    }

    /// Write a UTF-8 string to a file inside the sandbox, creating the parent
    /// directory tree if needed. The payload is base64-encoded on the wire.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors and reports non-zero exit codes as
    /// [`Error::FileIo`].
    pub async fn write_file(&self, path: &str, content: &str) -> Result<(), Error> {
        let encoded = encode_base64(content.as_bytes());
        let script = build_write_file_script(path, &encoded);
        let out = self.exec_on(&self.entry.sandbox_id, &script).await?;
        if out.exit_code != 0 {
            return Err(Error::FileIo {
                operation: "write",
                sandbox_id: self.entry.sandbox_id.clone(),
                message: format!("exit {}: {}", out.exit_code, out.stderr.trim()),
            });
        }
        Ok(())
    }

    /// Read a file from the sandbox as a UTF-8 string. The guest emits
    /// base64 (lossless for tabs, NULs and non-ASCII) which is decoded here.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors and reports non-zero exit codes or an
    /// invalid base64 payload.
    pub async fn read_file(&self, path: &str) -> Result<String, Error> {
        let script = build_read_file_script(path);
        let out = self.exec_on(&self.entry.sandbox_id, &script).await?;
        if out.exit_code != 0 {
            return Err(Error::FileIo {
                operation: "read",
                sandbox_id: self.entry.sandbox_id.clone(),
                message: format!("exit {}: {}", out.exit_code, out.stderr.trim()),
            });
        }
        let bytes = decode_base64_lenient(&out.stdout).ok_or(Error::Decode {
            operation: "read_file",
            message: "guest payload is not valid base64".to_string(),
        })?;
        String::from_utf8(bytes).map_err(|e| Error::Decode {
            operation: "read_file",
            message: format!("invalid UTF-8: {e}"),
        })
    }

    /// Take a Merkle CoW checkpoint of this sandbox and return its id.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors and reports a missing checkpoint id as
    /// [`Error::Decode`].
    pub async fn checkpoint(&self) -> Result<String, Error> {
        let url = format!(
            "{}/edge/v1/sandboxes/{}/checkpoint",
            self.cfg.base_url.trim_end_matches('/'),
            self.entry.sandbox_id
        );
        let resp: serde_json::Value = ChronoVmSandboxOps::send_json(
            &self.client,
            reqwest::Method::POST,
            &url,
            &self.cfg.api_key,
            &serde_json::json!({}),
            "checkpoint",
        )
        .await?;
        fn pick(v: &serde_json::Value) -> Option<String> {
            v.as_str().map(ToOwned::to_owned).filter(|s| !s.is_empty())
        }
        fn first_id(v: &serde_json::Value) -> Option<String> {
            ["ckpt_id", "checkpoint_id", "id"]
                .iter()
                .filter_map(|k| pick(v.get(k).unwrap_or(&serde_json::Value::Null)))
                .next()
        }
        resp.get("daemon")
            .and_then(first_id)
            .or_else(|| first_id(&resp))
            .ok_or_else(|| Error::Decode {
                operation: "checkpoint",
                message: "response missing daemon.ckpt_id/checkpoint_id/ckpt_id/id".to_string(),
            })
    }

    /// Fork a new microVM from this sandbox's checkpoint (Merkle CoW clone).
    /// The checkpoint id is passed directly as the `template` field of
    /// `POST /edge/v1/sandboxes`. Returns the new sandbox's id.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors.
    pub async fn fork(&self) -> Result<String, Error> {
        let ckpt_id = self.checkpoint().await?;
        let backend = self.backend();
        backend
            .create_from_template(&ckpt_id, backend.cfg.vcpus, backend.cfg.mem_mib)
            .await
    }

    /// Hibernate this sandbox at `$0/hr` idle billing.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    pub async fn sleep(&self) -> Result<(), Error> {
        let url = format!(
            "{}/edge/v1/sandboxes/{}/sleep",
            self.cfg.base_url.trim_end_matches('/'),
            self.entry.sandbox_id
        );
        ChronoVmSandboxOps::send_empty_body(&self.client, &url, &self.cfg.api_key, "sleep").await
    }

    /// Wake this hibernated sandbox.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    pub async fn wake(&self) -> Result<(), Error> {
        let url = format!(
            "{}/edge/v1/sandboxes/{}/wake",
            self.cfg.base_url.trim_end_matches('/'),
            self.entry.sandbox_id
        );
        ChronoVmSandboxOps::send_empty_body(&self.client, &url, &self.cfg.api_key, "wake").await
    }
}

impl SandboxOps for ChronoVmSandboxOps {
    fn default_stop_timeout(&self) -> Duration {
        DEFAULT_STOP_TIMEOUT
    }

    fn create<'a>(&'a self, config: SandboxConfig, start: bool) -> BoxFuture<'a, Result<SandboxHandle, Error>> {
        Box::pin(async move {
            let template = config
                .resolved_template()
                .unwrap_or(self.cfg.template.as_str())
                .to_string();
            let vcpus = config.cpus.unwrap_or(self.cfg.vcpus);
            let mem_mib = config.memory_mb.unwrap_or(self.cfg.mem_mib);
            let sandbox_id = self.create_from_template(&template, vcpus, mem_mib).await?;
            let initial_status = if start { SandboxStatus::Running } else { SandboxStatus::Created };
            let entry = SandboxEntry {
                name: config.name.clone(),
                sandbox_id,
                template,
                workdir: config.workdir.clone(),
                env: config.env.clone(),
                status: initial_status,
            };
            {
                let mut state = self.state.write().await;
                state.insert(config.name.clone(), entry.clone());
            }
            Ok(self.make_handle(entry))
        })
    }

    fn create_detached<'a>(&'a self, config: SandboxConfig) -> BoxFuture<'a, Result<SandboxHandle, Error>> {
        // Detached creation: boot the sandbox (survives the creating process).
        self.create(config, true)
    }

    fn start<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<SandboxHandle, Error>> {
        Box::pin(async move {
            let entry = self.entry(name).await?;
            if entry.status == SandboxStatus::Running {
                return Ok(self.make_handle(entry));
            }
            let url = format!(
                "{}/edge/v1/sandboxes/{}/wake",
                self.base(),
                entry.sandbox_id
            );
            Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "start").await?;
            self.set_status(name, SandboxStatus::Running).await;
            let mut updated = entry.clone();
            updated.status = SandboxStatus::Running;
            Ok(self.make_handle(updated))
        })
    }

    fn start_detached<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<SandboxHandle, Error>> {
        self.start(name)
    }

    fn start_identified<'a>(
        &'a self,
        name: &'a str,
        identity: SandboxIdentity,
    ) -> BoxFuture<'a, Result<SandboxHandle, Error>> {
        Box::pin(async move {
            match &identity {
                SandboxIdentity::SandboxId(id) => {
                    let state = self.state.read().await;
                    if state.get(name).is_some_and(|entry| &entry.sandbox_id == id) {
                        drop(state);
                        return self.start(name).await;
                    }
                }
            }
            self.start(name).await
        })
    }

    fn get<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<SandboxRecord, Error>> {
        Box::pin(async move {
            let entry = self.entry(name).await?;
            Ok(SandboxRecord {
                name: entry.name,
                sandbox_id: entry.sandbox_id,
                status: entry.status,
                template: Some(entry.template),
            })
        })
    }

    fn list<'a>(&'a self) -> BoxFuture<'a, Result<Vec<SandboxRecord>, Error>> {
        Box::pin(async move {
            let state = self.state.read().await;
            let mut records: Vec<SandboxRecord> = state
                .values()
                .map(|entry| SandboxRecord {
                    name: entry.name.clone(),
                    sandbox_id: entry.sandbox_id.clone(),
                    status: entry.status,
                    template: Some(entry.template.clone()),
                })
                .collect();
            records.sort_by(|a, b| a.name.cmp(&b.name));
            Ok(records)
        })
    }

    fn stop<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let entry = self.entry(name).await?;
            // Graceful stop maps to hibernation (`/sleep`) on ChronoVM: the
            // VM stops burning compute but its memory image is preserved, so a
            // later `start` resumes it.
            let url = format!(
                "{}/edge/v1/sandboxes/{}/sleep",
                self.base(),
                entry.sandbox_id
            );
            Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "stop").await?;
            self.set_status(name, SandboxStatus::Sleeping).await;
            Ok(())
        })
    }

    fn kill<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let entry = self.entry(name).await?;
            // Force kill maps to destroy on ChronoVM: no graceful drain is
            // possible from the Edge API, so the VM is torn down immediately.
            self.destroy(&entry.sandbox_id).await?;
            let mut state = self.state.write().await;
            state.remove(name);
            Ok(())
        })
    }

    fn remove<'a>(&'a self, name: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let entry = self.entry(name).await?;
            self.destroy(&entry.sandbox_id).await?;
            let mut state = self.state.write().await;
            state.remove(name);
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_stop_timeout_is_ten_seconds() {
        assert_eq!(DEFAULT_STOP_TIMEOUT, Duration::from_secs(10));
    }

    #[test]
    fn sandbox_ops_trait_is_object_safe_and_send_sync() {
        fn _assert<T: SandboxOps>() {}
        _assert::<ChronoVmSandboxOps>();
        fn _assert_obj(_: &dyn SandboxOps) {}
    }

    #[test]
    fn sandbox_status_display() {
        assert_eq!(SandboxStatus::Created.to_string(), "created");
        assert_eq!(SandboxStatus::Running.to_string(), "running");
        assert_eq!(SandboxStatus::Sleeping.to_string(), "sleeping");
        assert_eq!(SandboxStatus::Stopped.to_string(), "stopped");
    }

    #[test]
    fn sandbox_config_resolved_template_prefers_template() {
        let both = SandboxConfig {
            image: Some("img".to_string()),
            template: Some("tmpl".to_string()),
            ..Default::default()
        };
        assert_eq!(both.resolved_template(), Some("tmpl"));

        let image_only = SandboxConfig {
            image: Some("img".to_string()),
            ..Default::default()
        };
        assert_eq!(image_only.resolved_template(), Some("img"));

        let none = SandboxConfig::default();
        assert_eq!(none.resolved_template(), None);
    }

    #[test]
    fn sandbox_config_resolved_template_ignores_empty() {
        let empty = SandboxConfig {
            image: Some(String::new()),
            ..Default::default()
        };
        assert_eq!(empty.resolved_template(), None);
    }
}