// ChronoVM-backed Warp remote runner: provisioning, exec, file I/O with base64
// wire, plus checkpoint / fork / sleep / wake / destroy lifecycle.

use std::collections::BTreeMap;
use std::sync::Mutex;

use reqwest::{Client, Method};
use serde::Serialize;

use crate::client::{
    build_wrapped_command, decode_base64_lenient, encode_base64, extract_exit_code, shell_quote,
    valid_env_key, ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, CMD_DONE_PREFIX,
    EXIT_SENTINEL_PREFIX,
};
use crate::config::{OrchestrationConfig, OrchestrationConfigStatus, OrchestrationExecutionMode, RunAgentTask};
use crate::error::ChronoVmError;

/// Task output from ChronoVM execution.
#[derive(Debug, Clone)]
pub struct TaskOutput {
    /// The VM/sandbox id where the task ran.
    pub sandbox_id: String,
    /// Clean stdout (sentinels stripped).
    pub stdout: String,
    /// Stderr.
    pub stderr: String,
    /// Exit code (0 = success).
    pub exit_code: i32,
}

/// ChronoVM-backed Warp remote agent runner.
///
/// Owns a single ChronoVM Edge client and exposes the full remote runner
/// surface: `provision_remote_env`, `run_task`, `write_file`, `read_file`,
/// `checkpoint`, `fork_env`, `sleep`, `wake`, `destroy`.
///
/// The active sandbox id is cached in a `Mutex<Option<String>>` so concurrent
/// callers share the same VM (for lifecycle ops after initial provisioning).
pub struct ChronoVmWarpRunner {
    cfg: ChronoVmConfig,
    client: Client,
    active: Mutex<Option<String>>,
}

impl ChronoVmWarpRunner {
    /// Build a runner with an explicit config.
    ///
    /// # Errors
    ///
    /// Returns [`ChronoVmError::HttpSetup`] if the HTTP client cannot be
    /// constructed.
    pub fn new(cfg: ChronoVmConfig) -> Result<Self, ChronoVmError> {
        let client = Client::builder()
            .user_agent(concat!(
                "warp-chronovm-remote-runner/",
                env!("CARGO_PKG_VERSION")
            ))
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| ChronoVmError::HttpSetup(e.to_string()))?;
        Ok(Self {
            cfg,
            client,
            active: Mutex::new(None),
        })
    }

    /// Build a runner from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmConfig::from_env`] and HTTP client errors.
    pub fn from_env() -> Result<Self, ChronoVmError> {
        Self::new(ChronoVmConfig::from_env()?)
    }

    /// Accessor for the cached active sandbox id, if any.
    #[must_use]
    pub fn active_sandbox_id(&self) -> Option<String> {
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Return the current config (for tests and diagnostics).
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

    /// Provision a remote environment (ChronoVM microVM) and return an updated
    /// config with `Remote` execution mode pointing to the new VM.
    ///
    /// **Rejects disapproved configs** (before making any network call!).
    ///
    /// # Errors
    ///
    /// Returns [`ChronoVmError::DisapprovedConfig`] if the config status is
    /// [`OrchestrationConfigStatus::Disapproved`]. Propagates HTTP/decode
    /// errors from the create call.
    pub async fn provision_remote_env(
        &self,
        cfg: &OrchestrationConfig,
    ) -> Result<OrchestrationConfig, ChronoVmError> {
        // Reject Disapproved before any network call.
        if cfg.status == OrchestrationConfigStatus::Disapproved {
            return Err(ChronoVmError::DisapprovedConfig);
        }

        let req = CreateSandboxRequest {
            template: self.cfg.template.clone(),
            vcpus: self.cfg.vcpus,
            mem_mib: self.cfg.mem_mib,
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
        let sandbox_id = resp.resolved_sandbox_id().ok_or(ChronoVmError::Decode {
            operation: "create sandbox",
            message: "response missing vm_id/sandbox_id/id/daemon.vm_id".to_string(),
        })?;

        // Update the cache (best-effort).
        {
            let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
            *guard = Some(sandbox_id.clone());
        }

        // Return an updated config with Remote execution mode.
        Ok(OrchestrationConfig {
            model_id: cfg.model_id.clone(),
            harness_type: cfg.harness_type.clone(),
            execution_mode: OrchestrationExecutionMode::Remote {
                environment_id: sandbox_id.clone(),
                worker_host: self.base(),
                runner_id: format!("runner-{}", &sandbox_id[..8.min(sandbox_id.len())]),
            },
            status: cfg.status,
        })
    }

    /// Run a task (command with optional cwd, env, timeout) inside a provisioned
    /// microVM.
    ///
    /// Validates POSIX env keys, applies `timeout <secs>` BEFORE `cd`, executes
    /// safely inside `environment_id` from the config's `Remote` execution mode.
    ///
    /// # Errors
    ///
    /// Returns [`ChronoVmError::InvalidEnvKey`] for invalid POSIX key names.
    /// Propagates HTTP/decode errors.
    pub async fn run_task(
        &self,
        cfg: &OrchestrationConfig,
        task: &RunAgentTask,
    ) -> Result<TaskOutput, ChronoVmError> {
        // Validate env keys against the POSIX rule.
        for key in task.env.keys() {
            if !valid_env_key(key) {
                return Err(ChronoVmError::InvalidEnvKey(key.clone()));
            }
        }

        // Extract the environment_id from the Remote mode.
        let sandbox_id = match &cfg.execution_mode {
            OrchestrationExecutionMode::Remote { environment_id, .. } => environment_id.clone(),
            OrchestrationExecutionMode::Local => {
                // Fallback: use the cached active sandbox if available.
                self.active_sandbox_id()
                    .ok_or_else(|| ChronoVmError::Decode {
                        operation: "run_task",
                        message: "local mode with no cached sandbox".to_string(),
                    })?
            }
        };

        // Build the command line: if `task.command` is set, use it; else the prompt is the command.
        let cmd = task.command.as_deref().unwrap_or(&task.prompt);

        // Apply timeout_ms as `timeout <secs> <program> ...` (POSIX seconds,
        // before `cd` so `timeout` never tries to exec the shell builtin `cd`).
        let mut wrapped = cmd.to_string();
        if let Some(ms) = task.timeout_ms {
            let secs = ms.div_ceil(1000).max(1);
            wrapped = format!("timeout {secs} {wrapped}");
        }

        // Prepend `cd <cwd> && ...` when a cwd is set.
        if let Some(cwd) = task.cwd.as_ref() {
            wrapped = format!("cd {} && {wrapped}", shell_quote(cwd));
        }

        let output = self.exec_on(&sandbox_id, &wrapped, &task.env).await?;

        Ok(TaskOutput {
            sandbox_id,
            stdout: output.stdout,
            stderr: output.stderr,
            exit_code: output.exit_code,
        })
    }

    /// Run an exec call against `sandbox_id` and normalize the response.
    async fn exec_on(
        &self,
        sandbox_id: &str,
        command: &str,
        env: &BTreeMap<String, String>,
    ) -> Result<TaskOutput, ChronoVmError> {
        let url = self.sandbox_subpath(sandbox_id, "/exec");
        let wrapped = build_wrapped_command(command, env);
        let body = crate::client::ExecRequestPayload { command: &wrapped };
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

        // Precedence: __WARP_CVM_EXIT__ > __CMD_DONE__ > daemon.exit_code > 0.
        let exit_code = if stdout_raw.contains(EXIT_SENTINEL_PREFIX)
            || stdout_raw.contains(CMD_DONE_PREFIX)
        {
            sentinel_code
        } else {
            resp.daemon_exit_code()
        };

        Ok(TaskOutput {
            sandbox_id: sandbox_id.to_string(),
            stdout: clean_stdout,
            stderr: resp.raw_stderr(),
            exit_code,
        })
    }

    /// Public helper for tests: run `exec_on` with an explicit sandbox id and env.
    pub async fn exec_on_public(
        &self,
        sandbox_id: &str,
        command: &str,
        env: &BTreeMap<String, String>,
    ) -> Result<TaskOutput, ChronoVmError> {
        self.exec_on(sandbox_id, command, env).await
    }

    /// Write bytes to a file inside a sandbox. The payload is base64-encoded
    /// on the wire (guest stdout strips raw `\t` and non-ASCII bytes), and
    /// the parent directory is created with `mkdir -p "$(dirname ...)"`.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors and reports non-zero exit codes as
    /// [`ChronoVmError::FileIo`].
    pub async fn write_file(
        &self,
        sandbox_id: &str,
        path: &str,
        bytes: &[u8],
    ) -> Result<(), ChronoVmError> {
        let encoded = encode_base64(bytes);
        let script = format!(
            "mkdir -p \"$(dirname {})\" && printf '%s' {} | base64 -d > {}",
            shell_quote(path),
            shell_quote(&encoded),
            shell_quote(path)
        );
        let out = self.exec_on(sandbox_id, &script, &BTreeMap::new()).await?;
        if out.exit_code != 0 {
            return Err(ChronoVmError::FileIo {
                operation: "write",
                sandbox_id: sandbox_id.to_string(),
                message: format!("exit {}: {}", out.exit_code, out.stderr.trim()),
            });
        }
        Ok(())
    }

    /// Read a file from a sandbox as raw bytes. The guest emits base64
    /// (lossless for tabs, NULs and non-ASCII) which is decoded here.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors and reports a decode failure when the
    /// guest payload is not valid base64.
    pub async fn read_file(
        &self,
        sandbox_id: &str,
        path: &str,
    ) -> Result<Vec<u8>, ChronoVmError> {
        let script = format!("base64 {}", shell_quote(path));
        let out = self.exec_on(sandbox_id, &script, &BTreeMap::new()).await?;
        if out.exit_code != 0 {
            return Err(ChronoVmError::FileIo {
                operation: "read",
                sandbox_id: sandbox_id.to_string(),
                message: format!("exit {}: {}", out.exit_code, out.stderr.trim()),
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
    pub async fn fork_env(
        &self,
        ckpt_id: &str,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<String, ChronoVmError> {
        let req = CreateSandboxRequest {
            template: ckpt_id.to_string(),
            vcpus,
            mem_mib,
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