// ChronoVM-backed NemoClaw Backend: implements the Backend trait for sandbox
// and checkpoint resource kinds, plus high-level helpers for exec, file I/O,
// checkpoint, fork, sleep, wake, destroy.

use reqwest::{Client, Method};
use serde::Serialize;

use crate::client::{
    decode_base64_lenient, encode_base64, extract_exit_code, shell_quote, ChronoVmConfig,
    CreateSandboxRequest, CreateSandboxResponse, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE,
    DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX, CMD_DONE_PREFIX,
};
use crate::contract::{Backend, Mutation, ObservationError, Row};
use crate::error::ChronoVmError;

/// ExecOutput holds the result of a shell command execution.
#[derive(Debug, Clone)]
pub struct ExecOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
    pub sandbox_id: String,
}

/// ChronoVM-backed NemoClaw Backend.
///
/// Supports resource kinds:
/// - `"sandbox"`: KVM microVMs with configurable template, vcpus, mem_mib, state
/// - `"checkpoint"`: Merkle CoW checkpoints
pub struct ChronoVmNemoClawBackend {
    cfg: ChronoVmConfig,
    client: Client,
}

impl ChronoVmNemoClawBackend {
    /// Build a backend with an explicit config.
    ///
    /// # Errors
    ///
    /// Returns [`ChronoVmError::HttpSetup`] if the HTTP client cannot be
    /// constructed.
    pub fn new(cfg: ChronoVmConfig) -> Result<Self, ChronoVmError> {
        let client = Client::builder()
            .user_agent(concat!(
                "nemoclaw-chronovm-backend/",
                env!("CARGO_PKG_VERSION")
            ))
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| ChronoVmError::HttpSetup(e.to_string()))?;
        Ok(Self { cfg, client })
    }

    /// Build a backend from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmConfig::from_env`] and HTTP client errors.
    pub fn from_env() -> Result<Self, ChronoVmError> {
        Self::new(ChronoVmConfig::from_env()?)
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
        client: &Client,
        method: Method,
        url: &str,
        api_key: &str,
        body: &impl Serialize,
        operation: &'static str,
    ) -> Result<T, ChronoVmError> {
        let resp = client
            .request(method, url)
            .bearer_auth(api_key)
            .json(body)
            .send()
            .await
            .map_err(|e| ChronoVmError::Remote {
                operation,
                message: e.to_string(),
            })?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(ChronoVmError::Remote {
                operation,
                message: format!("HTTP {status}: {text}"),
            });
        }
        resp.json::<T>()
            .await
            .map_err(|e| ChronoVmError::Decode {
                operation,
                message: e.to_string(),
            })
    }

    async fn send_empty_body(
        client: &Client,
        url: &str,
        api_key: &str,
        operation: &'static str,
    ) -> Result<(), ChronoVmError> {
        let resp = client
            .post(url)
            .bearer_auth(api_key)
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|e| ChronoVmError::Remote {
                operation,
                message: e.to_string(),
            })?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(ChronoVmError::Remote {
                operation,
                message: format!("HTTP {status}: {text}"),
            });
        }
        Ok(())
    }

    /// Create a new sandbox from the configured template.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors and reports a missing sandbox id as
    /// [`ChronoVmError::Decode`].
    pub async fn create_sandbox(
        &self,
        template: &str,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<String, ChronoVmError> {
        let req = CreateSandboxRequest {
            template: template.to_string(),
            vcpus,
            mem_mib,
        };
        let resp: CreateSandboxResponse = Self::send_json(
            &self.client,
            Method::POST,
            &self.sandboxes_url(),
            &self.cfg.api_key,
            &req,
            "create sandbox",
        )
        .await?;
        resp.resolved_sandbox_id().ok_or(ChronoVmError::Decode {
            operation: "create sandbox",
            message: "response missing vm_id/sandbox_id/id/daemon.vm_id".to_string(),
        })
    }

    /// Run an exec call against `sandbox_id` and normalize the response.
    async fn exec_on(
        &self,
        sandbox_id: &str,
        command: &str,
    ) -> Result<ExecOutput, ChronoVmError> {
        let url = self.sandbox_subpath(sandbox_id, "/exec");
        let body = crate::client::ExecRequestPayload { command };
        let resp: crate::client::ExecResponse = Self::send_json(
            &self.client,
            Method::POST,
            &url,
            &self.cfg.api_key,
            &body,
            "exec",
        )
        .await?;

        let stdout_raw = resp.raw_stdout();
        let (clean_stdout, sentinel_code) = extract_exit_code(&stdout_raw);

        // Precedence: __NEMO_CVM_EXIT__ > __CMD_DONE__ > daemon.exit_code > 0.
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
            sandbox_id: sandbox_id.to_string(),
        })
    }

    /// Execute a shell command inside a sandbox.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors.
    pub async fn exec(
        &self,
        sandbox_id: &str,
        command: &str,
    ) -> Result<ExecOutput, ChronoVmError> {
        self.exec_on(sandbox_id, command).await
    }

    /// Write bytes to a file inside a sandbox. The payload is base64-encoded
    /// on the wire (guest stdout strips raw `\t` and non-ASCII bytes), and the
    /// write is verified by reading the file back and comparing bytes.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors, or reports a mismatch when the read-back
    /// payload differs from what was written.
    pub async fn write_file(
        &self,
        sandbox_id: &str,
        path: &str,
        content: &[u8],
    ) -> Result<(), ChronoVmError> {
        let encoded = encode_base64(content);
        let script = format!(
            "printf '%s' {} | base64 -d > {}",
            shell_quote(&encoded),
            shell_quote(path)
        );
        let out = self.exec_on(sandbox_id, &script).await?;
        if out.exit_code != 0 {
            return Err(ChronoVmError::Remote {
                operation: "write_file",
                message: format!(
                    "write exit {}: {}",
                    out.exit_code,
                    out.stderr.trim()
                ),
            });
        }
        // Verify round-trip: read back and compare.
        let read_back = self.read_file(sandbox_id, path).await?;
        if read_back != content {
            return Err(ChronoVmError::Remote {
                operation: "write_file",
                message: "read-back mismatch after write".to_string(),
            });
        }
        Ok(())
    }

    /// Read a file from a sandbox as raw bytes. The guest emits base64 (lossless
    /// for tabs, NULs and non-ASCII) which is decoded here.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors, or reports a decode failure when the
    /// guest payload is not valid base64.
    pub async fn read_file(
        &self,
        sandbox_id: &str,
        path: &str,
    ) -> Result<Vec<u8>, ChronoVmError> {
        let script = format!("base64 {}", shell_quote(path));
        let out = self.exec_on(sandbox_id, &script).await?;
        if out.exit_code != 0 {
            return Err(ChronoVmError::Remote {
                operation: "read_file",
                message: format!(
                    "read exit {}: {}",
                    out.exit_code,
                    out.stderr.trim()
                ),
            });
        }
        decode_base64_lenient(&out.stdout).ok_or(ChronoVmError::Decode {
            operation: "read_file",
            message: "guest payload is not valid base64".to_string(),
        })
    }

    /// Take a Merkle copy-on-write checkpoint of a sandbox and return its id.
    /// Posts to the SINGULAR `/checkpoint` path with body `{}` and parses
    /// `daemon.ckpt_id` (with top-level fallbacks).
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors and reports a missing checkpoint id as
    /// [`ChronoVmError::Decode`].
    pub async fn checkpoint(&self, sandbox_id: &str) -> Result<String, ChronoVmError> {
        let url = self.sandbox_subpath(sandbox_id, "/checkpoint");
        let resp: serde_json::Value = Self::send_json(
            &self.client,
            Method::POST,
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
            .ok_or_else(|| ChronoVmError::Decode {
                operation: "checkpoint",
                message: "response missing daemon.ckpt_id/checkpoint_id/ckpt_id/id".to_string(),
            })
    }

    /// Fork a new microVM from a checkpoint id (Merkle CoW clone). The
    /// checkpoint id is passed directly as the `template` field of
    /// `POST /edge/v1/sandboxes`.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors.
    pub async fn fork(
        &self,
        checkpoint_id: &str,
        vcpus: Option<u32>,
        mem_mib: Option<u32>,
    ) -> Result<String, ChronoVmError> {
        let req = CreateSandboxRequest {
            template: checkpoint_id.to_string(),
            vcpus: vcpus.unwrap_or(DEFAULT_VCPUS),
            mem_mib: mem_mib.unwrap_or(DEFAULT_MEM_MIB),
        };
        let resp: CreateSandboxResponse = Self::send_json(
            &self.client,
            Method::POST,
            &self.sandboxes_url(),
            &self.cfg.api_key,
            &req,
            "fork",
        )
        .await?;
        resp.resolved_sandbox_id().ok_or(ChronoVmError::Decode {
            operation: "fork",
            message: "response missing vm_id/sandbox_id/id/daemon.vm_id".to_string(),
        })
    }

    /// Hibernate a sandbox at `$0/hr` idle billing.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    pub async fn sleep(&self, sandbox_id: &str) -> Result<(), ChronoVmError> {
        let url = self.sandbox_subpath(sandbox_id, "/sleep");
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "sleep").await
    }

    /// Wake a hibernated sandbox.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    pub async fn wake(&self, sandbox_id: &str) -> Result<(), ChronoVmError> {
        let url = self.sandbox_subpath(sandbox_id, "/wake");
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "wake").await
    }

    /// Destroy a sandbox by id. `404` is treated as idempotent success.
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP/transport errors.
    pub async fn destroy(&self, sandbox_id: &str) -> Result<(), ChronoVmError> {
        let url = self.sandbox_url(sandbox_id);
        let resp = self
            .client
            .delete(&url)
            .bearer_auth(&self.cfg.api_key)
            .send()
            .await
            .map_err(|e| ChronoVmError::Remote {
                operation: "destroy",
                message: e.to_string(),
            })?;
        let status = resp.status();
        if status.is_success() || status.as_u16() == 404 {
            Ok(())
        } else {
            let text = resp.text().await.unwrap_or_default();
            Err(ChronoVmError::Remote {
                operation: "destroy",
                message: format!("HTTP {status}: {text}"),
            })
        }
    }
}

#[async_trait::async_trait]
impl Backend for ChronoVmNemoClawBackend {
    async fn plan(
        &self,
        kind: &str,
        desired: &Row,
    ) -> Result<Row, ChronoVmError> {
        match kind {
            "sandbox" => {
                let mut plan = Row::new();
                let template = desired
                    .get("template")
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| DEFAULT_TEMPLATE.to_string());
                plan.insert("template".to_string(), template);

                let vcpus_str = desired
                    .get("vcpus")
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| DEFAULT_VCPUS.to_string());
                let vcpus: u32 = vcpus_str.parse().map_err(|_| {
                    ChronoVmError::InvalidDesired(format!(
                        "invalid vcpus: {vcpus_str}"
                    ))
                })?;
                if vcpus == 0 {
                    return Err(ChronoVmError::InvalidDesired(
                        "vcpus must be > 0".to_string(),
                    ));
                }
                plan.insert("vcpus".to_string(), vcpus.to_string());

                let mem_str = desired
                    .get("mem_mib")
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| DEFAULT_MEM_MIB.to_string());
                let mem_mib: u32 = mem_str.parse().map_err(|_| {
                    ChronoVmError::InvalidDesired(format!(
                        "invalid mem_mib: {mem_str}"
                    ))
                })?;
                if mem_mib == 0 {
                    return Err(ChronoVmError::InvalidDesired(
                        "mem_mib must be > 0".to_string(),
                    ));
                }
                plan.insert("mem_mib".to_string(), mem_mib.to_string());

                // Optional state: "running" | "sleeping"
                if let Some(state) = desired.get("state") {
                    if state != "running" && state != "sleeping" {
                        return Err(ChronoVmError::InvalidDesired(format!(
                            "invalid state: {state} (must be 'running' or 'sleeping')"
                        )));
                    }
                    plan.insert("state".to_string(), state.clone());
                }

                Ok(plan)
            }
            "checkpoint" => {
                let sandbox_id = desired
                    .get("sandbox_id")
                    .ok_or_else(|| {
                        ChronoVmError::InvalidDesired(
                            "checkpoint requires 'sandbox_id'".to_string(),
                        )
                    })?;
                let mut plan = Row::new();
                plan.insert("sandbox_id".to_string(), sandbox_id.clone());
                Ok(plan)
            }
            _ => Err(ChronoVmError::InvalidKind(kind.to_string())),
        }
    }

    async fn read(
        &self,
        kind: &str,
        prior: &Row,
    ) -> Result<Option<Row>, ChronoVmError> {
        match kind {
            "sandbox" => {
                // Try to get vm_id from prior state
                let vm_id = prior.get("vm_id").map(ToOwned::to_owned);
                if let Some(id) = vm_id {
                    let url = self.sandbox_url(&id);
                    let resp = self
                        .client
                        .get(&url)
                        .bearer_auth(&self.cfg.api_key)
                        .send()
                        .await
                        .map_err(|e| ChronoVmError::Remote {
                            operation: "read sandbox",
                            message: e.to_string(),
                        })?;
                    let status = resp.status();
                    if status.as_u16() == 404 {
                        return Ok(None);
                    }
                    if !status.is_success() {
                        let text = resp.text().await.unwrap_or_default();
                        return Err(ChronoVmError::Remote {
                            operation: "read sandbox",
                            message: format!("HTTP {status}: {text}"),
                        });
                    }
                    let data: serde_json::Value = resp.json().await.map_err(|e| {
                        ChronoVmError::Decode {
                            operation: "read sandbox",
                            message: e.to_string(),
                        }
                    })?;
                    let mut row = Row::new();
                    row.insert("vm_id".to_string(), id);
                    if let Some(state) = data.get("state").and_then(|v| v.as_str()) {
                        row.insert("state".to_string(), state.to_string());
                    }
                    return Ok(Some(row));
                }
                // No vm_id in prior, so list all sandboxes and look for match
                let url = self.sandboxes_url();
                let resp = self
                    .client
                    .get(&url)
                    .bearer_auth(&self.cfg.api_key)
                    .send()
                    .await
                    .map_err(|e| ChronoVmError::Remote {
                        operation: "list sandboxes",
                        message: e.to_string(),
                    })?;
                if !resp.status().is_success() {
                    let status = resp.status();
                    let text = resp.text().await.unwrap_or_default();
                    return Err(ChronoVmError::Remote {
                        operation: "list sandboxes",
                        message: format!("HTTP {status}: {text}"),
                    });
                }
                let data: serde_json::Value = resp.json().await.map_err(|e| {
                    ChronoVmError::Decode {
                        operation: "list sandboxes",
                        message: e.to_string(),
                    }
                })?;
                // Return first sandbox found
                if let Some(sandboxes) = data.as_array() {
                    if let Some(first) = sandboxes.first() {
                        let mut row = Row::new();
                        if let Some(vm_id) = first.get("vm_id").and_then(|v| v.as_str()) {
                            row.insert("vm_id".to_string(), vm_id.to_string());
                        }
                        if let Some(state) = first.get("state").and_then(|v| v.as_str()) {
                            row.insert("state".to_string(), state.to_string());
                        }
                        return Ok(Some(row));
                    }
                }
                Ok(None)
            }
            "checkpoint" => {
                let ckpt_id = prior.get("ckpt_id").map(ToOwned::to_owned);
                if let Some(id) = ckpt_id {
                    // Checkpoint exists if we have the id
                    let mut row = Row::new();
                    row.insert("ckpt_id".to_string(), id);
                    return Ok(Some(row));
                }
                Ok(None)
            }
            _ => Err(ChronoVmError::InvalidKind(kind.to_string())),
        }
    }

    async fn ensure(
        &self,
        kind: &str,
        desired: &Row,
        _prior: Option<&Row>,
    ) -> Result<Mutation, ChronoVmError> {
        match kind {
            "sandbox" => {
                let template = desired
                    .get("template")
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| DEFAULT_TEMPLATE.to_string());
                let vcpus: u32 = desired
                    .get("vcpus")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(DEFAULT_VCPUS);
                let mem_mib: u32 = desired
                    .get("mem_mib")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(DEFAULT_MEM_MIB);

                let vm_id = self.create_sandbox(&template, vcpus, mem_mib).await?;

                let mut row = Row::new();
                row.insert("vm_id".to_string(), vm_id.clone());
                row.insert("template".to_string(), template);
                row.insert("vcpus".to_string(), vcpus.to_string());
                row.insert("mem_mib".to_string(), mem_mib.to_string());
                row.insert("state".to_string(), "running".to_string());

                // If desired state is "sleeping", call /sleep and return partial on failure
                if let Some(state) = desired.get("state") {
                    if state == "sleeping" {
                        if let Err(e) = self.sleep(&vm_id).await {
                            row.insert("state".to_string(), "sleeping".to_string());
                            return Ok(Mutation::partial(
                                row,
                                ObservationError::new(e.to_string()),
                            ));
                        }
                        row.insert("state".to_string(), "sleeping".to_string());
                    }
                }

                Ok(Mutation::complete(row))
            }
            "checkpoint" => {
                let sandbox_id = desired
                    .get("sandbox_id")
                    .ok_or_else(|| {
                        ChronoVmError::InvalidDesired(
                            "checkpoint ensure requires 'sandbox_id'".to_string(),
                        )
                    })?;
                let ckpt_id = self.checkpoint(sandbox_id).await?;
                let mut row = Row::new();
                row.insert("sandbox_id".to_string(), sandbox_id.clone());
                row.insert("ckpt_id".to_string(), ckpt_id.clone());
                Ok(Mutation::complete(row))
            }
            _ => Err(ChronoVmError::InvalidKind(kind.to_string())),
        }
    }

    async fn update(
        &self,
        kind: &str,
        desired: &Row,
        prior: &Row,
    ) -> Result<Mutation, ChronoVmError> {
        match kind {
            "sandbox" => {
                let vm_id = prior
                    .get("vm_id")
                    .ok_or_else(|| {
                        ChronoVmError::InvalidDesired(
                            "update sandbox requires prior vm_id".to_string(),
                        )
                    })?;
                let current_state = prior
                    .get("state")
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| "running".to_string());
                let desired_state = desired
                    .get("state")
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| current_state.clone());

                let mut row = prior.clone();

                // Transition running <-> sleeping
                if desired_state != current_state {
                    if desired_state == "sleeping" {
                        self.sleep(vm_id).await?;
                    } else if desired_state == "running" {
                        self.wake(vm_id).await?;
                    }
                    row.insert("state".to_string(), desired_state);
                }

                // Reconcile checkpoint/fork if checkpoint_id changed
                if let Some(new_ckpt) = desired.get("checkpoint_id") {
                    let old_ckpt = prior.get("checkpoint_id");
                    if old_ckpt.map(AsRef::<str>::as_ref) != Some(new_ckpt.as_str()) {
                        // Fork from new checkpoint
                        let new_vm = self
                            .fork(new_ckpt, None, None)
                            .await?;
                        row.insert("vm_id".to_string(), new_vm);
                        row.insert("checkpoint_id".to_string(), new_ckpt.clone());
                    }
                }

                Ok(Mutation::complete(row))
            }
            "checkpoint" => {
                // Re-checkpoint the sandbox
                let sandbox_id = desired
                    .get("sandbox_id")
                    .ok_or_else(|| {
                        ChronoVmError::InvalidDesired(
                            "update checkpoint requires 'sandbox_id'".to_string(),
                        )
                    })?;
                let ckpt_id = self.checkpoint(sandbox_id).await?;
                let mut row = prior.clone();
                row.insert("ckpt_id".to_string(), ckpt_id);
                Ok(Mutation::complete(row))
            }
            _ => Err(ChronoVmError::InvalidKind(kind.to_string())),
        }
    }

    async fn remove(
        &self,
        kind: &str,
        current: &Row,
    ) -> Result<Mutation, ChronoVmError> {
        match kind {
            "sandbox" => {
                let vm_id = current
                    .get("vm_id")
                    .ok_or_else(|| {
                        ChronoVmError::InvalidDesired(
                            "remove sandbox requires vm_id".to_string(),
                        )
                    })?;
                self.destroy(vm_id).await?;
                let mut row = current.clone();
                row.remove("vm_id");
                row.insert("state".to_string(), "removed".to_string());
                Ok(Mutation::complete(row))
            }
            "checkpoint" => {
                // Checkpoints are immutable; no-op remove
                let mut row = current.clone();
                row.insert("state".to_string(), "removed".to_string());
                Ok(Mutation::complete(row))
            }
            _ => Err(ChronoVmError::InvalidKind(kind.to_string())),
        }
    }
}