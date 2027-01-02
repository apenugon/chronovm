//! [`FullingJobWorker`] and [`ChronoVmFullingWorker`]: the worker seam that
//! executes Fulling's data-agent pipelines (document ingestion,
//! spreadsheet/SQL extraction, scheduled refresh jobs) inside hardware-
//! isolated ChronoVM Linux 6.12 KVM microVMs.
//!
//! The worker models Fulling's job lifecycle:
//!
//! - `prepare_worker` provisions an isolated microVM for a worker identity,
//! - `upload_artifact` / `download_artifact` move provenance inputs/outputs
//!   in and out (base64 round-trips through the guest),
//! - `run_job` executes a [`JobSpec`] command with optional `cwd` /
//!   timeout and captures a Merkle CoW `checkpoint_id` for provenance
//!   receipts when `capture_checkpoint` is set,
//! - `fork_from_checkpoint` replays a provenance checkpoint into a fresh
//!   registered microVM,
//! - `hibernate_worker` / `resume_worker` park idle scheduled workers at
//!   `$0/hr` between runs,
//! - `cancel_and_destroy` tears the worker down idempotently.

use std::sync::{Arc, RwLock as StdRwLock};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

use crate::engine::ChronoVmEngine;
use crate::error::Error;

/// Read-only/write capability class attached to every Fulling job.
///
/// The worker enforces the policy at the artifact seam: a `ReadOnlyQuery`
/// worker rejects mutating [`upload_artifact`] calls when the worker is
/// constructed with `enforce_policy: true`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobPolicy {
    /// Read-only SQL / spreadsheet queries: no artifact mutation allowed.
    ReadOnlyQuery,
    /// Document / spreadsheet ingestion: artifacts may be uploaded.
    WorkspaceIngest,
    /// Scheduled refresh jobs: full mutation + checkpointing.
    ScheduledRefresh,
}

impl JobPolicy {
    /// Whether an `upload_artifact` (mutating) call is permitted under this
    /// policy.
    #[must_use]
    pub const fn allows_artifact_upload(self) -> bool {
        matches!(self, Self::WorkspaceIngest | Self::ScheduledRefresh)
    }

    /// Whether a Merkle CoW checkpoint is meaningful for this policy
    /// (provenance receipts are captured for ingest and refresh jobs).
    #[must_use]
    pub const fn supports_checkpoint(self) -> bool {
        matches!(self, Self::WorkspaceIngest | Self::ScheduledRefresh)
    }
}

/// Lifecycle status of a Fulling job / worker as reported on receipts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    /// Queued, not yet dispatched.
    Queued,
    /// Executing inside the microVM.
    Running,
    /// Finished with a Merkle CoW checkpoint captured.
    Checkpointed,
    /// Hibernated at `$0/hr` (scheduled worker between runs).
    Hibernated,
    /// Finished successfully (exit code 0, no checkpoint requested).
    Completed,
    /// Cancelled by the Fulling scheduler.
    Cancelled,
    /// Finished with a non-zero exit code or an error.
    Failed,
}

impl JobStatus {
    /// Whether this status is terminal (no further transitions expected).
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Checkpointed | Self::Completed | Self::Cancelled | Self::Failed
        )
    }
}

/// Fulling job specification executed by the worker.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobSpec {
    /// Fulling job id (used for receipts and provenance).
    pub job_id: String,
    /// Shell command to run inside the microVM.
    pub command: String,
    /// Optional working directory inside the microVM.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Optional wall-clock timeout in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
    /// Read-only / write capability class.
    pub policy: JobPolicy,
    /// Capture a Merkle CoW `checkpoint_id` for the provenance receipt when
    /// the job exits 0 and the policy supports checkpoints.
    pub capture_checkpoint: bool,
}

impl JobSpec {
    /// Validate the spec: `job_id` and `command` must be non-empty,
    /// `timeout_secs` (when set) must be positive.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Invalid`] describing the first violation.
    pub fn validate(&self) -> Result<(), Error> {
        if self.job_id.trim().is_empty() {
            return Err(Error::Invalid("job_id must not be empty".to_string()));
        }
        if self.command.trim().is_empty() {
            return Err(Error::Invalid("command must not be empty".to_string()));
        }
        if let Some(t) = self.timeout_secs {
            if t == 0 {
                return Err(Error::Invalid("timeout_secs must be > 0".to_string()));
            }
        }
        Ok(())
    }
}

/// Provenance receipt returned after a job / lifecycle operation completes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobReceipt {
    /// Fulling job id the receipt covers.
    pub job_id: String,
    /// Underlying ChronoVM sandbox id.
    pub sandbox_id: String,
    /// Final lifecycle status.
    pub status: JobStatus,
    /// Exit code of the job command (0 when no command ran).
    pub exit_code: i32,
    /// Clean stdout (sentinels stripped).
    pub stdout: String,
    /// Raw stderr.
    pub stderr: String,
    /// Merkle CoW checkpoint id, when one was captured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint_id: Option<String>,
}

impl JobReceipt {
    /// Whether the job succeeded (exit code 0).
    #[must_use]
    pub const fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

/// Async trait for Fulling data-agent workers backed by hardware-isolated
/// ChronoVM microVMs.
#[async_trait]
pub trait FullingJobWorker: Send + Sync {
    /// Provision an isolated microVM worker under logical name `worker_name`.
    ///
    /// # Errors
    ///
    /// Propagates provisioning / HTTP errors.
    async fn prepare_worker(&self, worker_name: &str) -> Result<String, Error>;

    /// Upload `content` to `path` inside the `worker_name` microVM.
    ///
    /// Rejected with [`Error::Denied`] when the worker's active policy is
    /// [`JobPolicy::ReadOnlyQuery`] and `enforce_policy` is on.
    ///
    /// # Errors
    ///
    /// Propagates policy / HTTP errors.
    async fn upload_artifact(
        &self,
        worker_name: &str,
        path: &str,
        content: &[u8],
    ) -> Result<(), Error>;

    /// Download `path` from the `worker_name` microVM as bytes.
    ///
    /// # Errors
    ///
    /// Propagates HTTP / decode errors.
    async fn download_artifact(
        &self,
        worker_name: &str,
        path: &str,
    ) -> Result<Vec<u8>, Error>;

    /// Run `spec` on the `worker_name` microVM and return a provenance
    /// receipt.
    ///
    /// # Errors
    ///
    /// Propagates HTTP / process errors (a non-zero exit is reported on the
    /// receipt, not as an `Err`).
    async fn run_job(&self, worker_name: &str, spec: &JobSpec) -> Result<JobReceipt, Error>;

    /// Fork a fresh registered worker from a Merkle CoW checkpoint id and
    /// return its sandbox id.
    ///
    /// # Errors
    ///
    /// Propagates HTTP / decode errors.
    async fn fork_from_checkpoint(
        &self,
        ckpt_id: &str,
        worker_name: &str,
    ) -> Result<String, Error>;

    /// Hibernate the `worker_name` microVM at `$0/hr` (between scheduled
    /// Fulling refresh runs).
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    async fn hibernate_worker(&self, worker_name: &str) -> Result<(), Error>;

    /// Resume the hibernated `worker_name` microVM.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    async fn resume_worker(&self, worker_name: &str) -> Result<(), Error>;

    /// Cancel and destroy the `worker_name` microVM idempotently (unknown
    /// workers and already-destroyed sandboxes succeed).
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP errors.
    async fn cancel_and_destroy(&self, worker_name: &str) -> Result<JobReceipt, Error>;
}

/// Concrete [`FullingJobWorker`] implementation backed by ChronoVM Edge.
pub struct ChronoVmFullingWorker {
    engine: ChronoVmEngine,
    /// Active policy applied to `upload_artifact` calls per registered worker.
    policies: StdRwLock<std::collections::HashMap<String, JobPolicy>>,
    /// Whether policy checks reject mutating uploads (set at construction).
    enforce_policy: bool,
}

impl ChronoVmFullingWorker {
    /// Build a worker with policy enforcement enabled.
    ///
    /// # Errors
    ///
    /// Propagates engine construction errors.
    pub fn with_policy_enforcement(engine: ChronoVmEngine) -> Self {
        Self {
            engine,
            policies: StdRwLock::new(std::collections::HashMap::new()),
            enforce_policy: true,
        }
    }

    /// Build a worker with policy enforcement disabled (policy is recorded
    /// but never enforced).
    ///
    /// # Errors
    ///
    /// Propagates engine construction errors.
    pub fn without_policy_enforcement(engine: ChronoVmEngine) -> Self {
        Self {
            engine,
            policies: StdRwLock::new(std::collections::HashMap::new()),
            enforce_policy: false,
        }
    }

    /// Accessor for the underlying engine.
    #[must_use]
    pub const fn engine(&self) -> &ChronoVmEngine {
        &self.engine
    }

    /// Whether policy enforcement is on.
    #[must_use]
    pub const fn enforce_policy(&self) -> bool {
        self.enforce_policy
    }

    /// Wrap an engine in an [`Arc`] for shared use.
    #[must_use]
    pub fn arc(engine: ChronoVmEngine) -> Arc<Self> {
        Arc::new(Self::with_policy_enforcement(engine))
    }

    fn set_policy(&self, worker_name: &str, policy: JobPolicy) {
        if let Ok(mut map) = self.policies.write() {
            map.insert(worker_name.to_string(), policy);
        }
    }

    fn recorded_policy(&self, worker_name: &str) -> Option<JobPolicy> {
        self.policies
            .read()
            .ok()
            .and_then(|map| map.get(worker_name).copied())
    }
}

#[async_trait]
impl FullingJobWorker for ChronoVmFullingWorker {
    async fn prepare_worker(&self, worker_name: &str) -> Result<String, Error> {
        let cfg = self.engine.config();
        let sandbox_id = self
            .engine
            .create_registered_sandbox(
                worker_name,
                &cfg.template,
                cfg.vcpus,
                cfg.mem_mib,
            )
            .await?;
        info!(
            "fulling worker {worker_name} ready on sandbox {sandbox_id} \
             (enforce_policy={})",
            self.enforce_policy
        );
        Ok(sandbox_id)
    }

    async fn upload_artifact(
        &self,
        worker_name: &str,
        path: &str,
        content: &[u8],
    ) -> Result<(), Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(worker_name).await;

        // Policy enforcement: mutating uploads are rejected for read-only
        // query workers (when enforcement is on and a policy is recorded).
        if self.enforce_policy {
            if let Some(policy) = self.recorded_policy(worker_name) {
                if !policy.allows_artifact_upload() {
                    return Err(Error::Denied(format!(
                        "artifact upload to {path} on worker {worker_name} rejected by \
                         {:?} policy",
                        policy
                    )));
                }
            }
        }

        debug!(
            "fulling worker {worker_name}: uploading artifact to {path} ({} bytes)",
            content.len()
        );
        self.engine
            .write_file_bytes(&sandbox_id, path, content, None)
            .await
    }

    async fn download_artifact(
        &self,
        worker_name: &str,
        path: &str,
    ) -> Result<Vec<u8>, Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(worker_name).await;
        debug!(
            "fulling worker {worker_name}: downloading artifact {path}"
        );
        self.engine.read_file_bytes(&sandbox_id, path, None).await
    }

    async fn run_job(&self, worker_name: &str, spec: &JobSpec) -> Result<JobReceipt, Error> {
        spec.validate()?;
        self.set_policy(worker_name, spec.policy);
        let sandbox_id = self.engine.resolve_sandbox_id(worker_name).await;

        info!(
            "fulling worker {worker_name}: running job {} (policy {:?})",
            spec.job_id, spec.policy
        );

        let out = self
            .engine
            .exec_in(
                &sandbox_id,
                &spec.command,
                spec.cwd.as_deref(),
                spec.timeout_secs,
            )
            .await?;

        // Capture a Merkle CoW checkpoint for provenance when requested and
        // the policy supports it, on a clean exit.
        let mut checkpoint_id = None;
        if spec.capture_checkpoint && out.exit_code == 0 && spec.policy.supports_checkpoint() {
            match self.engine.checkpoint_sandbox(&sandbox_id).await {
                Ok(ckpt) => checkpoint_id = Some(ckpt),
                Err(e) => warn!(
                    "job {}: checkpoint capture failed (job still succeeded): {e}",
                    spec.job_id
                ),
            }
        }

        let status = if out.exit_code != 0 {
            JobStatus::Failed
        } else if checkpoint_id.is_some() {
            JobStatus::Checkpointed
        } else {
            JobStatus::Completed
        };

        Ok(JobReceipt {
            job_id: spec.job_id.clone(),
            sandbox_id,
            status,
            exit_code: out.exit_code,
            stdout: out.stdout,
            stderr: out.stderr,
            checkpoint_id,
        })
    }

    async fn fork_from_checkpoint(
        &self,
        ckpt_id: &str,
        worker_name: &str,
    ) -> Result<String, Error> {
        let cfg = self.engine.config();
        let sandbox_id = self
            .engine
            .fork_registered_sandbox(ckpt_id, worker_name, cfg.vcpus, cfg.mem_mib)
            .await?;
        info!(
            "fulling worker forked as {worker_name} (sandbox {sandbox_id}) from {ckpt_id}"
        );
        Ok(sandbox_id)
    }

    async fn hibernate_worker(&self, worker_name: &str) -> Result<(), Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(worker_name).await;
        debug!("fulling worker {worker_name}: hibernating at $0/hr");
        self.engine.sleep_sandbox(&sandbox_id).await
    }

    async fn resume_worker(&self, worker_name: &str) -> Result<(), Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(worker_name).await;
        debug!("fulling worker {worker_name}: resuming");
        self.engine.wake_sandbox(&sandbox_id).await
    }

    async fn cancel_and_destroy(&self, worker_name: &str) -> Result<JobReceipt, Error> {
        // Idempotent: unregistered names resolve to themselves, and destroy
        // treats 404 as success.
        let sandbox_id = self.engine.resolve_sandbox_id(worker_name).await;
        debug!("fulling worker {worker_name}: cancel and destroy");
        self.engine
            .destroy_registered_sandbox(worker_name)
            .await?;
        if let Ok(mut map) = self.policies.write() {
            map.remove(worker_name);
        }
        Ok(JobReceipt {
            job_id: "cancel".to_string(),
            sandbox_id,
            status: JobStatus::Cancelled,
            exit_code: 0,
            stdout: String::new(),
            stderr: String::new(),
            checkpoint_id: None,
        })
    }
}