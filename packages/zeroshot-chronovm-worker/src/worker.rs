//! [`ChronoVmWorkerBackend`]: the ChronoVM Edge REST implementation of
//! zeroshot's [`ClusterWorkerBackend`] cluster worker seam, plus the
//! ChronoVM superpowers (`checkpoint_worker`, `fork_worker`,
//! `sleep_worker`, `wake_worker`, `terminate_worker`).
//!
//! # Wire rules enforced here
//!
//! 1. The public sandbox id is ALWAYS parsed from top-level
//!    `vm_id` -> `sandbox_id` -> `id` FIRST; `daemon.*` is last-resort only.
//! 2. Create/fork: `POST /edge/v1/sandboxes` with
//!    `{"template","vcpus","mem_mib"}`.
//! 3. Exec: `POST /edge/v1/sandboxes/{id}/exec` with `{"command": "..."}`,
//!    wrapped in the `__ZS_CVM_EXIT__:%s` printf sentinel footer.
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
use tracing::{info, warn};

use crate::client::{
    build_command_with_timeout, build_read_file_script, build_wrapped_command,
    build_write_file_script, decode_base64_lenient, encode_base64, extract_checkpoint_id,
    extract_exit_code, ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse,
    ExecRequestPayload, ExecResponse,
};
use crate::contract::{
    CheckpointHandle, ClusterWorkerBackend, RunObservation,
    RunRequest, WorkerHandle, WorkerSpec, WorkerState, PROTOCOL_VERSION,
    ZEROSHOT_WORKER_BACKEND_NAME,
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
    match status.as_u16() {
        401 | 403 => Error::Denied(format!("ChronoVM {operation}: HTTP {status}: {body}")),
        404 => Error::Unavailable(format!("ChronoVM {operation}: HTTP {status}: {body}")),
        409 => Error::Invalid(format!("ChronoVM {operation}: HTTP {status}: {body}")),
        410 => Error::Terminated(format!("ChronoVM {operation}: HTTP {status}: {body}")),
        429 | 503 => Error::Unavailable(format!("ChronoVM {operation}: HTTP {status}: {body}")),
        _ => Error::Remote {
            operation,
            message: format!("HTTP {status}: {body}"),
        },
    }
}

/// Map a transport-level `reqwest` error, classifying connect failures as
/// [`Error::Unavailable`] and everything else as a generic remote failure.
#[must_use]
pub fn map_transport_error(e: reqwest::Error, operation: &'static str) -> Error {
    if e.is_connect() {
        Error::Unavailable(format!("ChronoVM {operation} connect failed: {e}"))
    } else {
        Error::Remote {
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

/// Bookkeeping tracked per provisioned worker.
#[derive(Debug, Clone, PartialEq, Eq)]
struct WorkerRecord {
    sandbox_id: String,
    workspace_dir: String,
    state: WorkerState,
}

/// ChronoVM-backed zeroshot cluster worker backend.
///
/// One KVM microVM per cluster worker. State lives in an
/// `Arc<RwLock<...>>` keyed by worker_id.
///
/// CRITICAL: no lock is held across an `.await` (satisfying
/// `clippy::await_holding_lock`); every method snapshots the state it needs,
/// drops the guard, then performs the remote call.
pub struct ChronoVmWorkerBackend {
    cfg: ChronoVmConfig,
    client: reqwest::Client,
    workers: Arc<RwLock<HashMap<String, WorkerRecord>>>,
}

impl ChronoVmWorkerBackend {
    /// Build a backend with an explicit config.
    ///
    /// # Errors
    ///
    /// Returns [`Error::HttpSetup`] if the HTTP client cannot be constructed.
    pub fn new(cfg: ChronoVmConfig) -> Result<Self, Error> {
        let client = reqwest::Client::builder()
            .user_agent(concat!(
                "zeroshot-chronovm-worker/",
                env!("CARGO_PKG_VERSION")
            ))
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| Error::HttpSetup(e.to_string()))?;
        Ok(Self {
            cfg,
            client,
            workers: Arc::new(RwLock::new(HashMap::new())),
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

    /// Build a backend with an explicit API key and the default base URL.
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
                operation,
                message: e.to_string(),
            })?;

        if !status.is_success() {
            return Err(map_status_error(status, &text, operation));
        }

        serde_json::from_str(&text).map_err(|e| Error::Decode {
            operation,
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

        resp.extract_sandbox_id()
            .ok_or_else(|| Error::Decode {
                operation: "create sandbox",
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
            command: final_cmd,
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

    /// Look up a worker record, returning an error if not found.
    async fn get_worker_record(&self, worker_id: &str) -> Result<WorkerRecord, Error> {
        let workers = self.workers.read().await;
        workers
            .get(worker_id)
            .cloned()
            .ok_or_else(|| {
                Error::Invalid(format!("worker {worker_id:?} not found (not spawned or already terminated)"))
            })
    }

    /// Write an artifact into a sandbox.
    async fn write_artifact_in_sandbox(
        &self,
        sandbox_id: &str,
        path: &str,
        bytes: &[u8],
    ) -> Result<(), Error> {
        let b64 = encode_base64(bytes);
        let script = build_write_file_script(path, &b64);
        let resp = self
            .exec_in_sandbox(sandbox_id, &script, Some(120))
            .await?;

        let (_, exit_code) = extract_exit_code(resp.stdout());
        if exit_code != 0 {
            return Err(Error::Process(format!(
                "artifact write to {path:?} exited {exit_code}: {}",
                resp.stderr()
            )));
        }
        Ok(())
    }

    /// Read an artifact from a sandbox.
    async fn read_artifact_in_sandbox(
        &self,
        sandbox_id: &str,
        path: &str,
    ) -> Result<Vec<u8>, Error> {
        let script = build_read_file_script(path);
        let resp = self
            .exec_in_sandbox(sandbox_id, &script, Some(120))
            .await?;

        let (cleaned_stdout, exit_code) = extract_exit_code(resp.stdout());
        if exit_code != 0 {
            return Err(Error::Process(format!(
                "artifact read from {path:?} exited {exit_code}: {}",
                resp.stderr()
            )));
        }

        decode_base64_lenient(&cleaned_stdout).ok_or_else(|| Error::Decode {
            operation: "get_artifact",
            message: format!("payload for {path:?} is not valid base64"),
        })
    }

    /// Terminate a sandbox by id (idempotent).
    async fn terminate_sandbox_by_id(&self, sandbox_id: &str) -> Result<(), Error> {
        let url = self.sandbox_url(sandbox_id);
        let resp = self
            .client
            .delete(&url)
            .bearer_auth(&self.cfg.api_key)
            .send()
            .await
            .map_err(|e| map_transport_error(e, "destroy sandbox"))?;

        let status = resp.status();
        // 404 is idempotent OK for terminate.
        if status.is_success() || status.as_u16() == 404 {
            Ok(())
        } else {
            let text = resp.text().await.unwrap_or_default();
            Err(map_status_error(status, &text, "destroy sandbox"))
        }
    }
}

#[async_trait]
impl ClusterWorkerBackend for ChronoVmWorkerBackend {
    fn backend_name(&self) -> &'static str {
        ZEROSHOT_WORKER_BACKEND_NAME
    }

    async fn spawn_worker(&self, spec: &WorkerSpec) -> Result<WorkerHandle, Error> {
        let worker_id = spec.worker_id.trim();
        if worker_id.is_empty() {
            return Err(Error::InvalidRequest(
                "spawn_worker: worker_id must not be empty".to_string(),
            ));
        }

        let template = if spec.template.trim().is_empty() {
            &self.cfg.template
        } else {
            &spec.template
        };
        let vcpus = if spec.vcpus == 0 {
            self.cfg.vcpus
        } else {
            spec.vcpus
        };
        let mem_mib = if spec.mem_mib == 0 {
            self.cfg.mem_mib
        } else {
            spec.mem_mib
        };
        let workspace_dir = if spec.workspace_dir.trim().is_empty() {
            "/workspace"
        } else {
            &spec.workspace_dir
        };

        info!(
            worker_id = %worker_id,
            template = %template,
            vcpus = %vcpus,
            mem_mib = %mem_mib,
            "spawning cluster worker"
        );

        // Create the sandbox.
        let sandbox_id = self
            .create_sandbox(template, vcpus, mem_mib)
            .await
            .map_err(|e| {
                warn!(worker_id = %worker_id, error = %e, "create sandbox failed");
                e
            })?;

        // Export env vars if any.
        if !spec.env.is_empty() {
            let env_exports: Vec<String> = spec
                .env
                .iter()
                .map(|(k, v)| format!("export {}={}", crate::client::shell_quote(k), crate::client::shell_quote(v)))
                .collect();
            let env_script = env_exports.join("\n");
            let _ = self
                .exec_in_sandbox(&sandbox_id, &env_script, Some(60))
                .await;
        }

        // Create workspace dir.
        let mkdir_script = format!(
            "mkdir -p {}",
            crate::client::shell_quote(workspace_dir)
        );
        let _ = self
            .exec_in_sandbox(&sandbox_id, &mkdir_script, Some(60))
            .await;

        // Record the worker.
        {
            let mut workers = self.workers.write().await;
            workers.insert(
                worker_id.to_string(),
                WorkerRecord {
                    sandbox_id: sandbox_id.clone(),
                    workspace_dir: workspace_dir.to_string(),
                    state: WorkerState::Ready,
                },
            );
        }

        Ok(WorkerHandle {
            worker_id: worker_id.to_string(),
            sandbox_id,
            protocol_version: PROTOCOL_VERSION.to_string(),
            state: WorkerState::Ready,
        })
    }

    async fn run_task(&self, req: &RunRequest) -> Result<RunObservation, Error> {
        let worker_id = req.worker_id.trim();
        if worker_id.is_empty() {
            return Err(Error::InvalidRequest(
                "run_task: worker_id must not be empty".to_string(),
            ));
        }
        if req.command.trim().is_empty() {
            return Err(Error::InvalidRequest(
                "run_task: command must not be empty".to_string(),
            ));
        }

        let record = self.get_worker_record(worker_id).await?;

        // Seed artifacts_in if any.
        for artifact in &req.artifacts_in {
            if let Some(bytes) = decode_base64_lenient(&artifact.bytes_base64) {
                self.write_artifact_in_sandbox(&record.sandbox_id, &artifact.path, &bytes)
                    .await?;
            }
        }

        // Build the command with optional cwd and timeout.
        let cmd = build_command_with_timeout(
            req.command.trim(),
            req.cwd.as_deref().map(str::trim).filter(|s| !s.is_empty()),
            req.timeout_secs,
        );

        let start = Instant::now();
        let resp = self
            .exec_in_sandbox(&record.sandbox_id, &cmd, None)
            .await?;
        let elapsed_ms = start.elapsed().as_millis() as u64;

        let raw_stdout = resp.stdout();
        let (clean_stdout, exit_code) = extract_exit_code(raw_stdout);

        Ok(RunObservation {
            worker_id: worker_id.to_string(),
            sandbox_id: record.sandbox_id,
            stdout: clean_stdout,
            stderr: resp.stderr().to_string(),
            exit_code,
            elapsed_ms,
            artifacts_out: Vec::new(),
        })
    }

    async fn put_artifact(&self, worker_id: &str, path: &str, bytes: &[u8]) -> Result<(), Error> {
        let path_trimmed = path.trim();
        if path_trimmed.is_empty() {
            return Err(Error::InvalidRequest(
                "put_artifact: path must not be empty".to_string(),
            ));
        }

        let record = self.get_worker_record(worker_id).await?;
        self.write_artifact_in_sandbox(&record.sandbox_id, path_trimmed, bytes)
            .await
    }

    async fn get_artifact(&self, worker_id: &str, path: &str) -> Result<Vec<u8>, Error> {
        let path_trimmed = path.trim();
        if path_trimmed.is_empty() {
            return Err(Error::InvalidRequest(
                "get_artifact: path must not be empty".to_string(),
            ));
        }

        let record = self.get_worker_record(worker_id).await?;
        self.read_artifact_in_sandbox(&record.sandbox_id, path_trimmed)
            .await
    }

    async fn checkpoint_worker(&self, worker_id: &str) -> Result<CheckpointHandle, Error> {
        let record = self.get_worker_record(worker_id).await?;

        let resp: serde_json::Value = Self::send_json_empty(
            &self.client,
            reqwest::Method::POST,
            &self.sandbox_subpath(&record.sandbox_id, "/checkpoint"),
            &self.cfg.api_key,
            "checkpoint",
        )
        .await?;

        let checkpoint_id = extract_checkpoint_id(&resp).ok_or_else(|| Error::Decode {
            operation: "checkpoint",
            message: "response missing ckpt_id/checkpoint_id/id".to_string(),
        })?;

        Ok(CheckpointHandle {
            worker_id: worker_id.to_string(),
            sandbox_id: record.sandbox_id,
            checkpoint_id,
        })
    }

    async fn fork_worker(
        &self,
        checkpoint: &CheckpointHandle,
        new_worker_id: &str,
    ) -> Result<WorkerHandle, Error> {
        let new_worker_id_trimmed = new_worker_id.trim();
        if new_worker_id_trimmed.is_empty() {
            return Err(Error::InvalidRequest(
                "fork_worker: new_worker_id must not be empty".to_string(),
            ));
        }

        // Snapshot the original record for template/vcpus/mem_mib defaults.
        let original_record = self.get_worker_record(&checkpoint.worker_id).await;

        let (template, vcpus, mem_mib) = match &original_record {
            Ok(_r) => {
                // For fork, use the checkpoint id as the template.
                (
                    checkpoint.checkpoint_id.clone(),
                    self.cfg.vcpus,
                    self.cfg.mem_mib,
                )
            }
            Err(_) => (
                checkpoint.checkpoint_id.clone(),
                self.cfg.vcpus,
                self.cfg.mem_mib,
            ),
        };

        let sandbox_id = self
            .create_sandbox(&template, vcpus, mem_mib)
            .await
            .map_err(|e| {
                warn!(
                    new_worker_id = %new_worker_id_trimmed,
                    error = %e,
                    "fork sandbox create failed"
                );
                e
            })?;

        {
            let mut workers = self.workers.write().await;
            workers.insert(
                new_worker_id_trimmed.to_string(),
                WorkerRecord {
                    sandbox_id: sandbox_id.clone(),
                    workspace_dir: "/workspace".to_string(),
                    state: WorkerState::Ready,
                },
            );
        }

        Ok(WorkerHandle {
            worker_id: new_worker_id_trimmed.to_string(),
            sandbox_id,
            protocol_version: PROTOCOL_VERSION.to_string(),
            state: WorkerState::Ready,
        })
    }

    async fn sleep_worker(&self, worker_id: &str) -> Result<(), Error> {
        let record = self.get_worker_record(worker_id).await?;

        Self::send_json_empty(
            &self.client,
            reqwest::Method::POST,
            &self.sandbox_subpath(&record.sandbox_id, "/sleep"),
            &self.cfg.api_key,
            "sleep",
        )
        .await?;

        {
            let mut workers = self.workers.write().await;
            if let Some(r) = workers.get_mut(worker_id) {
                r.state = WorkerState::Sleeping;
            }
        }

        Ok(())
    }

    async fn wake_worker(&self, worker_id: &str) -> Result<(), Error> {
        let record = self.get_worker_record(worker_id).await?;

        Self::send_json_empty(
            &self.client,
            reqwest::Method::POST,
            &self.sandbox_subpath(&record.sandbox_id, "/wake"),
            &self.cfg.api_key,
            "wake",
        )
        .await?;

        {
            let mut workers = self.workers.write().await;
            if let Some(r) = workers.get_mut(worker_id) {
                r.state = WorkerState::Ready;
            }
        }

        Ok(())
    }

    async fn terminate_worker(&self, worker_id: &str) -> Result<(), Error> {
        // Snapshot the sandbox_id, drop the guard, then destroy.
        let sandbox_id = {
            let workers = self.workers.read().await;
            workers.get(worker_id).map(|r| r.sandbox_id.clone())
        };

        if let Some(sid) = sandbox_id {
            self.terminate_sandbox_by_id(&sid).await?;
        }

        {
            let mut workers = self.workers.write().await;
            if let Some(r) = workers.get_mut(worker_id) {
                r.state = WorkerState::Terminated;
            }
        }

        Ok(())
    }
}