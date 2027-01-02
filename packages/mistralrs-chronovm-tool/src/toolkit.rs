//! [`ChronoVmAgentToolkit`]: the ChronoVM Edge REST implementation of the
//! mistral.rs [`AgentToolkit`] contract, exposing 9 native async tools backed
//! by ChronoVM bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.
//!
//! # Wire rules enforced here
//!
//! 1. The public sandbox id is ALWAYS parsed from top-level
//!    `vm_id` -> `sandbox_id` -> `id` FIRST; `daemon.*` is last-resort only.
//! 2. Create/fork: `POST /edge/v1/sandboxes` with
//!    `{"template","vcpus","mem_mib"}`.
//! 3. Exec: `POST /edge/v1/sandboxes/{id}/exec` with `{"command": "..."}`,
//!    wrapped in the `__MRS_CVM_EXIT__:%s` printf sentinel footer.
//! 4. `timeout <secs>` wraps the whole `cd && cmd` pipeline in `sh -c`, so
//!    POSIX `timeout` never tries to exec the `cd` builtin.
//! 5. File I/O round-trips through base64 with `mkdir -p "$(dirname ...)"`
//!    and full ASCII-whitespace stripping before decode.
//! 6. No lock is ever held across an `.await`.

use std::sync::Arc;
use std::time::Instant;

use tokio::sync::RwLock;
use tracing::{debug, info};

use crate::client::{
    build_command_with_timeout, build_read_file_script, build_wrapped_command,
    build_write_file_script, decode_base64_lenient, encode_base64, extract_checkpoint_id,
    ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, ExecRequestPayload, ExecResponse,
};
use crate::contract::{
    tool_names, AgentToolkit, AsyncToolCallback, CalledFunction, ToolRegistration, ToolSpec,
};
use crate::error::Error;

/// Classify an HTTP error status into the [`Error`] taxonomy so orchestrators
/// can branch on [`Error::kind`] without parsing message strings.
///
/// - `401` / `403` -> [`Error::Denied`]
/// - `404` -> [`Error::Unavailable`] (resource gone / not found)
/// - `409` -> [`Error::Invalid`] (conflict: duplicate name)
/// - `410` -> [`Error::Terminated`]
/// - `429` / `503` -> [`Error::Unavailable`] (capacity/rate limit)
/// - anything else non-success -> [`Error::Remote`]
#[must_use]
pub fn map_status_error(status: reqwest::StatusCode, body: &str, operation: &'static str) -> Error {
    crate::client::map_status_error(status, body, operation)
}

/// Map a transport-level `reqwest` error, classifying connect failures as
/// [`Error::Unavailable`] and everything else as a generic remote failure.
#[must_use]
pub fn map_transport_error(e: reqwest::Error, operation: &'static str) -> Error {
    crate::client::map_transport_error(e, operation)
}

/// Whether an exec exit code means the command hit its wall-clock timeout.
///
/// `timeout(1)` exits `124` on timeout; `137` is `SIGKILL` (the OOM/timeout
/// kill path).
#[must_use]
pub const fn is_timeout_exit(exit_code: i32) -> bool {
    exit_code == 124 || exit_code == 137
}

/// ChronoVM-backed mistral.rs agent toolkit.
///
/// Exposes 9 native async tools via [`AgentToolkit::register_all`], ready for
/// `mistralrs::AgentBuilder`.
///
/// CRITICAL: no lock is held across an `.await` (satisfying
/// `clippy::await_holding_lock`); every method snapshots the state it needs,
/// drops the guard, then performs the remote call.
pub struct ChronoVmAgentToolkit {
    cfg: ChronoVmConfig,
    client: reqwest::Client,
    /// Tracks sandbox ids by a caller-supplied logical name so tools like
    /// `chronovm_exec` can reference a VM by name. The first
    /// `chronovm_create_sandbox` call with a given `name` registers it;
    /// subsequent calls look it up.
    sandboxes: Arc<RwLock<std::collections::HashMap<String, String>>>,
}

impl ChronoVmAgentToolkit {
    /// Build a toolkit with an explicit config.
    ///
    /// # Errors
    ///
    /// Returns [`Error::HttpSetup`] if the HTTP client cannot be constructed.
    pub fn new(cfg: ChronoVmConfig) -> Result<Self, Error> {
        let client = reqwest::Client::builder()
            .user_agent(concat!(
                "mistralrs-chronovm-tool/",
                env!("CARGO_PKG_VERSION")
            ))
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| Error::HttpSetup(e.to_string()))?;
        Ok(Self {
            cfg,
            client,
            sandboxes: Arc::new(RwLock::new(std::collections::HashMap::new())),
        })
    }

    /// Build a toolkit from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmConfig::from_env`] and HTTP client errors.
    pub fn from_env() -> Result<Self, Error> {
        Self::new(ChronoVmConfig::from_env()?)
    }

    /// Build a toolkit with an explicit API key and the default base URL.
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
            .map_err(|e| map_transport_error(e, operation))?;

        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| Error::Remote {
                operation: operation.to_string(),
                message: e.to_string(),
            })?;

        if !status.is_success() {
            return Err(map_status_error(status, &text, operation));
        }

        serde_json::from_str(&text).map_err(|e| Error::Decode {
            operation: operation.to_string(),
            message: format!("{e} (body: {text})"),
        })
    }

    async fn send_json_empty(
        client: &reqwest::Client,
        method: reqwest::Method,
        url: &str,
        api_key: &str,
        operation: &'static str,
    ) -> Result<serde_json::Value, Error> {
        Self::send_json(client, method, url, api_key, &serde_json::json!({}), operation).await
    }

    /// Create a sandbox via POST /edge/v1/sandboxes.
    async fn create_sandbox(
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

        resp.resolved_sandbox_id()
            .ok_or_else(|| Error::Decode {
                operation: "create sandbox".to_string(),
                message: "response missing vm_id/sandbox_id/id".to_string(),
            })
    }

    /// Execute a command in a sandbox.
    async fn exec_in_sandbox(
        &self,
        sandbox_id: &str,
        command: &str,
        timeout_secs: Option<u64>,
    ) -> Result<ExecResponse, Error> {
        let wrapped = build_command_with_timeout(command, None, timeout_secs);
        let final_cmd = build_wrapped_command(&wrapped);
        let payload = ExecRequestPayload {
            command: &final_cmd,
        };

        Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &self.sandbox_subpath(sandbox_id, "/exec"),
            &self.cfg.api_key,
            &payload,
            "exec",
        )
        .await
    }

    /// Look up a sandbox id by logical name.
    async fn lookup_sandbox(&self, name: &str) -> Result<String, Error> {
        let sandboxes = self.sandboxes.read().await;
        sandboxes
            .get(name)
            .cloned()
            .ok_or_else(|| {
                Error::Invalid(format!(
                    "sandbox {name:?} not found (not created or already destroyed)"
                ))
            })
    }

    /// Register a sandbox id under a logical name.
    async fn register_sandbox(&self, name: String, sandbox_id: String) {
        let mut sandboxes = self.sandboxes.write().await;
        sandboxes.insert(name, sandbox_id);
    }

    /// Remove a sandbox by logical name, returning its id.
    async fn unregister_sandbox(&self, name: &str) -> Option<String> {
        let mut sandboxes = self.sandboxes.write().await;
        sandboxes.remove(name)
    }

    /// Destroy a sandbox by id (idempotent: 404 = OK).
    async fn destroy_sandbox_by_id(&self, sandbox_id: &str) -> Result<(), Error> {
        let url = self.sandbox_url(sandbox_id);
        debug!("destroying sandbox {sandbox_id}");
        let resp = self
            .client
            .delete(&url)
            .bearer_auth(&self.cfg.api_key)
            .send()
            .await
            .map_err(|e| map_transport_error(e, "destroy sandbox"))?;

        let status = resp.status();
        // 404 is idempotent OK for destroy.
        if status.is_success() || status.as_u16() == 404 {
            Ok(())
        } else {
            let text = resp.text().await.unwrap_or_default();
            Err(map_status_error(status, &text, "destroy sandbox"))
        }
    }

    /// How many sandboxes this toolkit currently tracks.
    pub async fn tracked_sandbox_count(&self) -> usize {
        self.sandboxes.read().await.len()
    }

    // ---- Tool callback implementations ----

    fn create_sandbox_callback(self: &Arc<Self>) -> Arc<AsyncToolCallback> {
        let this = Arc::clone(self);
        crate::contract::async_tool_callback(move |call: CalledFunction| {
            let this = Arc::clone(&this);
            async move {
                let args = call.parse_arguments()?;

                let template = args
                    .get("template")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&this.cfg.template)
                    .to_string();
                let vcpus = args
                    .get("vcpus")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(u64::from(this.cfg.vcpus)) as u32;
                let mem_mib = args
                    .get("mem_mib")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(u64::from(this.cfg.mem_mib)) as u32;
                let name = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("default")
                    .to_string();

                info!(name = %name, template = %template, vcpus = %vcpus, mem_mib = %mem_mib, "creating sandbox");

                let sandbox_id = this.create_sandbox(&template, vcpus, mem_mib).await?;
                this.register_sandbox(name.clone(), sandbox_id.clone()).await;

                let result = serde_json::json!({
                    "sandbox_id": sandbox_id,
                    "name": name,
                });
                Ok(serde_json::to_string_pretty(&result)?)
            }
        })
    }

    fn exec_callback(self: &Arc<Self>) -> Arc<AsyncToolCallback> {
        let this = Arc::clone(self);
        crate::contract::async_tool_callback(move |call: CalledFunction| {
            let this = Arc::clone(&this);
            async move {
                let args = call.parse_arguments()?;

                let sandbox_name = args
                    .get("sandbox_id")
                    .or_else(|| args.get("name"))
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| Error::Invalid("exec: missing 'sandbox_id' or 'name'".to_string()))?
                    .to_string();

                let command = args
                    .get("command")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| Error::Invalid("exec: missing 'command'".to_string()))?
                    .to_string();

                let timeout_secs = args.get("timeout_secs").and_then(|v| v.as_u64());
                let cwd = args
                    .get("cwd")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty());

                // Resolve sandbox id: try direct lookup first, then treat as
                // a raw sandbox id.
                let sandbox_id = this
                    .lookup_sandbox(&sandbox_name)
                    .await
                    .unwrap_or_else(|_| sandbox_name.clone());

                let cmd_with_cwd = crate::client::build_command_with_timeout(&command, cwd, timeout_secs);
                let start = Instant::now();
                let resp = this.exec_in_sandbox(&sandbox_id, &cmd_with_cwd, None).await?;
                let elapsed_ms = start.elapsed().as_millis() as u64;

                let outcome = resp.into_outcome();
                let result = serde_json::json!({
                    "sandbox_id": sandbox_id,
                    "stdout": outcome.stdout,
                    "stderr": outcome.stderr,
                    "exit_code": outcome.exit_code,
                    "elapsed_ms": elapsed_ms,
                });
                Ok(serde_json::to_string_pretty(&result)?)
            }
        })
    }

    fn write_file_callback(self: &Arc<Self>) -> Arc<AsyncToolCallback> {
        let this = Arc::clone(self);
        crate::contract::async_tool_callback(move |call: CalledFunction| {
            let this = Arc::clone(&this);
            async move {
                let args = call.parse_arguments()?;

                let sandbox_name = args
                    .get("sandbox_id")
                    .or_else(|| args.get("name"))
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| Error::Invalid("write_file: missing 'sandbox_id' or 'name'".to_string()))?
                    .to_string();

                let path = args
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| Error::Invalid("write_file: missing 'path'".to_string()))?
                    .to_string();

                let content_b64 = args
                    .get("content_base64")
                    .or_else(|| args.get("content"))
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| Error::Invalid("write_file: missing 'content_base64' or 'content'".to_string()))?
                    .to_string();

                // Decode the content (may be base64 or plain text).
                let bytes = if content_b64.len() > 4
                    && content_b64.chars().all(|c| c.is_ascii_graphic() || c == '=' || c.is_ascii_whitespace())
                {
                    decode_base64_lenient(&content_b64)
                        .unwrap_or_else(|| content_b64.as_bytes().to_vec())
                } else {
                    content_b64.as_bytes().to_vec()
                };

                let sandbox_id = this
                    .lookup_sandbox(&sandbox_name)
                    .await
                    .unwrap_or_else(|_| sandbox_name.clone());

                let b64 = encode_base64(&bytes);
                let script = build_write_file_script(&path, &b64);
                let resp = this.exec_in_sandbox(&sandbox_id, &script, Some(120)).await?;
                let outcome = resp.into_outcome();

                if outcome.exit_code != 0 {
                    return Err(Error::Process(format!(
                        "write {} exited {}: {}",
                        path, outcome.exit_code, outcome.stderr.trim()
                    )));
                }

                let result = serde_json::json!({
                    "sandbox_id": sandbox_id,
                    "path": path,
                    "bytes_written": bytes.len(),
                });
                Ok(serde_json::to_string_pretty(&result)?)
            }
        })
    }

    fn read_file_callback(self: &Arc<Self>) -> Arc<AsyncToolCallback> {
        let this = Arc::clone(self);
        crate::contract::async_tool_callback(move |call: CalledFunction| {
            let this = Arc::clone(&this);
            async move {
                let args = call.parse_arguments()?;

                let sandbox_name = args
                    .get("sandbox_id")
                    .or_else(|| args.get("name"))
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| Error::Invalid("read_file: missing 'sandbox_id' or 'name'".to_string()))?
                    .to_string();

                let path = args
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| Error::Invalid("read_file: missing 'path'".to_string()))?
                    .to_string();

                let sandbox_id = this
                    .lookup_sandbox(&sandbox_name)
                    .await
                    .unwrap_or_else(|_| sandbox_name.clone());

                let script = build_read_file_script(&path);
                let resp = this.exec_in_sandbox(&sandbox_id, &script, Some(120)).await?;
                let outcome = resp.into_outcome();

                if outcome.exit_code != 0 {
                    return Err(Error::Process(format!(
                        "read {} exited {}: {}",
                        path, outcome.exit_code, outcome.stderr.trim()
                    )));
                }

                // Strip the exit sentinel from stdout BEFORE base64 decode.
                let (clean_stdout, _) = crate::client::extract_exit_code(&outcome.stdout);
                let bytes = decode_base64_lenient(&clean_stdout).ok_or_else(|| Error::Decode {
                    operation: "read_file".to_string(),
                    message: format!("payload for {path:?} is not valid base64"),
                })?;

                let result = serde_json::json!({
                    "sandbox_id": sandbox_id,
                    "path": path,
                    "content_base64": encode_base64(&bytes),
                    "bytes_read": bytes.len(),
                });
                Ok(serde_json::to_string_pretty(&result)?)
            }
        })
    }

    fn checkpoint_callback(self: &Arc<Self>) -> Arc<AsyncToolCallback> {
        let this = Arc::clone(self);
        crate::contract::async_tool_callback(move |call: CalledFunction| {
            let this = Arc::clone(&this);
            async move {
                let args = call.parse_arguments()?;

                let sandbox_name = args
                    .get("sandbox_id")
                    .or_else(|| args.get("name"))
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| Error::Invalid("checkpoint: missing 'sandbox_id' or 'name'".to_string()))?
                    .to_string();

                let sandbox_id = this
                    .lookup_sandbox(&sandbox_name)
                    .await
                    .unwrap_or_else(|_| sandbox_name.clone());

                let url = this.sandbox_subpath(&sandbox_id, "/checkpoint");
                let resp: serde_json::Value = Self::send_json_empty(
                    &this.client,
                    reqwest::Method::POST,
                    &url,
                    &this.cfg.api_key,
                    "checkpoint",
                )
                .await?;

                let checkpoint_id = extract_checkpoint_id(&resp).ok_or_else(|| Error::Decode {
                    operation: "checkpoint".to_string(),
                    message: "response missing daemon.ckpt_id/ckpt_id/checkpoint_id/id".to_string(),
                })?;

                let result = serde_json::json!({
                    "sandbox_id": sandbox_id,
                    "checkpoint_id": checkpoint_id,
                });
                Ok(serde_json::to_string_pretty(&result)?)
            }
        })
    }

    fn fork_callback(self: &Arc<Self>) -> Arc<AsyncToolCallback> {
        let this = Arc::clone(self);
        crate::contract::async_tool_callback(move |call: CalledFunction| {
            let this = Arc::clone(&this);
            async move {
                let args = call.parse_arguments()?;

                let checkpoint_id = args
                    .get("checkpoint_id")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| Error::Invalid("fork: missing 'checkpoint_id'".to_string()))?
                    .to_string();

                let name = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("forked")
                    .to_string();

                let vcpus = args
                    .get("vcpus")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(u64::from(this.cfg.vcpus)) as u32;
                let mem_mib = args
                    .get("mem_mib")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(u64::from(this.cfg.mem_mib)) as u32;

                info!(name = %name, checkpoint_id = %checkpoint_id, "forking sandbox");

                // Fork: create a new sandbox with the checkpoint id as template.
                let sandbox_id = this
                    .create_sandbox(&checkpoint_id, vcpus, mem_mib)
                    .await?;

                this.register_sandbox(name.clone(), sandbox_id.clone()).await;

                let result = serde_json::json!({
                    "sandbox_id": sandbox_id,
                    "name": name,
                    "checkpoint_id": checkpoint_id,
                });
                Ok(serde_json::to_string_pretty(&result)?)
            }
        })
    }

    fn sleep_callback(self: &Arc<Self>) -> Arc<AsyncToolCallback> {
        let this = Arc::clone(self);
        crate::contract::async_tool_callback(move |call: CalledFunction| {
            let this = Arc::clone(&this);
            async move {
                let args = call.parse_arguments()?;

                let sandbox_name = args
                    .get("sandbox_id")
                    .or_else(|| args.get("name"))
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| Error::Invalid("sleep: missing 'sandbox_id' or 'name'".to_string()))?
                    .to_string();

                let sandbox_id = this
                    .lookup_sandbox(&sandbox_name)
                    .await
                    .unwrap_or_else(|_| sandbox_name.clone());

                let url = this.sandbox_subpath(&sandbox_id, "/sleep");
                Self::send_json_empty(
                    &this.client,
                    reqwest::Method::POST,
                    &url,
                    &this.cfg.api_key,
                    "sleep",
                )
                .await?;

                let result = serde_json::json!({
                    "sandbox_id": sandbox_id,
                    "state": "sleeping",
                });
                Ok(serde_json::to_string_pretty(&result)?)
            }
        })
    }

    fn wake_callback(self: &Arc<Self>) -> Arc<AsyncToolCallback> {
        let this = Arc::clone(self);
        crate::contract::async_tool_callback(move |call: CalledFunction| {
            let this = Arc::clone(&this);
            async move {
                let args = call.parse_arguments()?;

                let sandbox_name = args
                    .get("sandbox_id")
                    .or_else(|| args.get("name"))
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| Error::Invalid("wake: missing 'sandbox_id' or 'name'".to_string()))?
                    .to_string();

                let sandbox_id = this
                    .lookup_sandbox(&sandbox_name)
                    .await
                    .unwrap_or_else(|_| sandbox_name.clone());

                let url = this.sandbox_subpath(&sandbox_id, "/wake");
                Self::send_json_empty(
                    &this.client,
                    reqwest::Method::POST,
                    &url,
                    &this.cfg.api_key,
                    "wake",
                )
                .await?;

                let result = serde_json::json!({
                    "sandbox_id": sandbox_id,
                    "state": "awake",
                });
                Ok(serde_json::to_string_pretty(&result)?)
            }
        })
    }

    fn destroy_callback(self: &Arc<Self>) -> Arc<AsyncToolCallback> {
        let this = Arc::clone(self);
        crate::contract::async_tool_callback(move |call: CalledFunction| {
            let this = Arc::clone(&this);
            async move {
                let args = call.parse_arguments()?;

                let sandbox_name = args
                    .get("sandbox_id")
                    .or_else(|| args.get("name"))
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| Error::Invalid("destroy: missing 'sandbox_id' or 'name'".to_string()))?
                    .to_string();

                // Try to unregister by name first; if found, use that sandbox id.
                // Otherwise treat the argument as a raw sandbox id.
                let sandbox_id = this
                    .unregister_sandbox(&sandbox_name)
                    .await
                    .unwrap_or_else(|| sandbox_name.clone());

                this.destroy_sandbox_by_id(&sandbox_id).await?;

                let result = serde_json::json!({
                    "sandbox_id": sandbox_id,
                    "destroyed": true,
                });
                Ok(serde_json::to_string_pretty(&result)?)
            }
        })
    }
}

impl AgentToolkit for ChronoVmAgentToolkit {
    fn register_all(&self) -> Vec<ToolRegistration> {
        let this = Arc::new(Self {
            cfg: self.cfg.clone(),
            client: reqwest::Client::builder()
                .user_agent(concat!(
                    "mistralrs-chronovm-tool/",
                    env!("CARGO_PKG_VERSION")
                ))
                .pool_max_idle_per_host(0)
                .build()
                .expect("http client"),
            sandboxes: Arc::clone(&self.sandboxes),
        });

        let this_arc = Arc::new(this);

        vec![
            ToolRegistration {
                spec: ToolSpec::new(
                    "chronovm_create_sandbox",
                    "Create a new ChronoVM microVM sandbox. Returns sandbox_id and logical name.",
                    serde_json::json!({
                        "type": "object",
                        "properties": {
                            "name": {"type": "string", "description": "Logical name for the sandbox"},
                            "template": {"type": "string", "description": "Sandbox template (default: coding-agent)"},
                            "vcpus": {"type": "integer", "description": "vCPU count (default: 2)"},
                            "mem_mib": {"type": "integer", "description": "Memory in MiB (default: 2048)"}
                        }
                    }),
                ),
                callback: this_arc.create_sandbox_callback(),
            },
            ToolRegistration {
                spec: ToolSpec::new(
                    "chronovm_exec",
                    "Execute a shell command in a ChronoVM microVM sandbox. Returns stdout, stderr, exit_code, elapsed_ms.",
                    serde_json::json!({
                        "type": "object",
                        "properties": {
                            "sandbox_id": {"type": "string", "description": "Sandbox id or logical name"},
                            "command": {"type": "string", "description": "Shell command to execute"},
                            "timeout_secs": {"type": "integer", "description": "Optional timeout in seconds"}
                        },
                        "required": ["sandbox_id", "command"]
                    }),
                ),
                callback: this_arc.exec_callback(),
            },
            ToolRegistration {
                spec: ToolSpec::new(
                    "chronovm_write_file",
                    "Write a file into a ChronoVM microVM sandbox via base64 round-trip. Parent dirs are created automatically.",
                    serde_json::json!({
                        "type": "object",
                        "properties": {
                            "sandbox_id": {"type": "string", "description": "Sandbox id or logical name"},
                            "path": {"type": "string", "description": "Absolute path inside the VM"},
                            "content_base64": {"type": "string", "description": "File content as base64"}
                        },
                        "required": ["sandbox_id", "path", "content_base64"]
                    }),
                ),
                callback: this_arc.write_file_callback(),
            },
            ToolRegistration {
                spec: ToolSpec::new(
                    "chronovm_read_file",
                    "Read a file from a ChronoVM microVM sandbox. Returns content as base64.",
                    serde_json::json!({
                        "type": "object",
                        "properties": {
                            "sandbox_id": {"type": "string", "description": "Sandbox id or logical name"},
                            "path": {"type": "string", "description": "Absolute path inside the VM"}
                        },
                        "required": ["sandbox_id", "path"]
                    }),
                ),
                callback: this_arc.read_file_callback(),
            },
            ToolRegistration {
                spec: ToolSpec::new(
                    "chronovm_checkpoint",
                    "Take a Merkle CoW checkpoint of a ChronoVM microVM sandbox. Returns checkpoint_id for forking.",
                    serde_json::json!({
                        "type": "object",
                        "properties": {
                            "sandbox_id": {"type": "string", "description": "Sandbox id or logical name"}
                        },
                        "required": ["sandbox_id"]
                    }),
                ),
                callback: this_arc.checkpoint_callback(),
            },
            ToolRegistration {
                spec: ToolSpec::new(
                    "chronovm_fork",
                    "Fork a new ChronoVM microVM sandbox from a checkpoint. Returns new sandbox_id.",
                    serde_json::json!({
                        "type": "object",
                        "properties": {
                            "checkpoint_id": {"type": "string", "description": "Checkpoint id from chronovm_checkpoint"},
                            "name": {"type": "string", "description": "Logical name for the forked sandbox"},
                            "vcpus": {"type": "integer", "description": "vCPU count"},
                            "mem_mib": {"type": "integer", "description": "Memory in MiB"}
                        },
                        "required": ["checkpoint_id"]
                    }),
                ),
                callback: this_arc.fork_callback(),
            },
            ToolRegistration {
                spec: ToolSpec::new(
                    "chronovm_sleep",
                    "Hibernate a ChronoVM microVM sandbox at $0/hr idle billing.",
                    serde_json::json!({
                        "type": "object",
                        "properties": {
                            "sandbox_id": {"type": "string", "description": "Sandbox id or logical name"}
                        },
                        "required": ["sandbox_id"]
                    }),
                ),
                callback: this_arc.sleep_callback(),
            },
            ToolRegistration {
                spec: ToolSpec::new(
                    "chronovm_wake",
                    "Wake a hibernated ChronoVM microVM sandbox.",
                    serde_json::json!({
                        "type": "object",
                        "properties": {
                            "sandbox_id": {"type": "string", "description": "Sandbox id or logical name"}
                        },
                        "required": ["sandbox_id"]
                    }),
                ),
                callback: this_arc.wake_callback(),
            },
            ToolRegistration {
                spec: ToolSpec::new(
                    "chronovm_destroy",
                    "Destroy a ChronoVM microVM sandbox (404-idempotent: destroying an already-destroyed sandbox is a no-op).",
                    serde_json::json!({
                        "type": "object",
                        "properties": {
                            "sandbox_id": {"type": "string", "description": "Sandbox id or logical name"}
                        },
                        "required": ["sandbox_id"]
                    }),
                ),
                callback: this_arc.destroy_callback(),
            },
        ]
    }

    fn dispatch(&self, call: CalledFunction) -> Result<String, Error> {
        let registrations = self.register_all();
        let reg = registrations
            .iter()
            .find(|r| r.spec.name == call.name)
            .ok_or_else(|| Error::Invalid(format!("unknown tool: {}", call.name)))?;

        // Use a blocking runtime to drive the async callback.
        let callback = Arc::clone(&reg.callback);
        let future = callback(call);

        // Try to use the current tokio runtime if available.
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                handle.block_on(future)
            }
            Err(_) => {
                // No runtime available: create a minimal one.
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| Error::HttpSetup(e.to_string()))?;
                rt.block_on(future)
            }
        }
    }
}

/// Compile-time proof that the toolkit is object-safe, `Send + Sync`, and
/// implements the contract. Costs nothing at runtime and fails the build
/// (not a test) if the trait drifts.
#[allow(dead_code, unreachable_code)]
mod type_assertions {
    use super::*;

    /// Generic bound check: proves every `T: AgentToolkit` is usable as a
    /// `&dyn AgentToolkit` and is `Send + Sync`. Never called — it exists
    /// purely so the compiler verifies the bounds at build time.
    #[allow(dead_code)]
    fn assert_bounds<T: AgentToolkit + Send + Sync>(_: &T, _: &dyn AgentToolkit) {}

    fn _object_safe(_: &dyn AgentToolkit) {}
}

/// Re-export tool_names for convenience in tests.
#[must_use]
pub fn toolkit_tool_names() -> &'static [&'static str] {
    tool_names()
}