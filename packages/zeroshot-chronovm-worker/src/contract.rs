//! The upstream `the-open-engine/zeroshot` cluster protocol contract,
//! re-declared inline so downstream code can depend on this single crate
//! without pulling in the whole `zeroshot` workspace.
//!
//! Mirrors `crates/openengine-cluster-protocol`: [`WorkerSpec`],
//! [`WorkerHandle`], [`RunRequest`], [`RunObservation`], [`ArtifactEntry`],
//! [`CheckpointHandle`], and the [`ClusterWorkerBackend`] trait that this
//! crate implements via ChronoVM microVMs.

use std::collections::BTreeMap;
use std::fmt;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::Error;

/// Stable name reported by [`ChronoVmWorkerBackend`] /
/// [`worker_backend_name`].
pub const ZEROSHOT_WORKER_BACKEND_NAME: &str = "chronovm";

/// Protocol name constant from `openengine.cluster/v6`.
pub const PROTOCOL_NAME: &str = "openengine.cluster";

/// Protocol version constant from `openengine.cluster/v6`.
pub const PROTOCOL_VERSION: &str = "openengine.cluster/v6";

/// Base profile constant from `openengine.cluster/v6`.
pub const PROTOCOL_BASE_PROFILE: &str = "openengine.cluster/base/v1";

/// Lifecycle state of a cluster worker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WorkerState {
    /// Worker is provisioned and ready.
    Ready,
    /// Worker is hibernated at $0/hr.
    Sleeping,
    /// Worker has been terminated.
    Terminated,
}

impl fmt::Display for WorkerState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ready => f.write_str("ready"),
            Self::Sleeping => f.write_str("sleeping"),
            Self::Terminated => f.write_str("terminated"),
        }
    }
}

/// Declarative description of a cluster worker to spawn.
///
/// Maps 1:1 onto the ChronoVM Edge create payload (`template` / `vcpus` /
/// `mem_mib`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerSpec {
    /// Unique identifier for this worker within the cluster.
    pub worker_id: String,
    /// ChronoVM sandbox template id. Defaults to
    /// `[crate::client::DEFAULT_TEMPLATE]`.
    #[serde(default)]
    pub template: String,
    /// vCPU count. `0` falls back to the backend config default.
    #[serde(default)]
    pub vcpus: u32,
    /// Memory in MiB. `0` falls back to the backend config default.
    #[serde(default)]
    pub mem_mib: u32,
    /// Absolute working directory inside the microVM.
    #[serde(default)]
    pub workspace_dir: String,
    /// Environment variables exported into the worker's microVM shell.
    /// Rendered in deterministic (sorted) order.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
}

impl WorkerSpec {
    /// Create a new spec with the minimum required fields.
    #[must_use]
    pub fn new(worker_id: impl Into<String>) -> Self {
        Self {
            worker_id: worker_id.into(),
            ..Self::default()
        }
    }

    /// Builder: set the template.
    #[must_use]
    pub fn with_template(mut self, template: impl Into<String>) -> Self {
        self.template = template.into();
        self
    }

    /// Builder: set vcpus.
    #[must_use]
    pub fn with_vcpus(mut self, v: u32) -> Self {
        self.vcpus = v;
        self
    }

    /// Builder: set mem_mib.
    #[must_use]
    pub fn with_mem_mib(mut self, mib: u32) -> Self {
        self.mem_mib = mib;
        self
    }

    /// Builder: set workspace_dir.
    #[must_use]
    pub fn with_workspace_dir(mut self, dir: impl Into<String>) -> Self {
        self.workspace_dir = dir.into();
        self
    }

    /// Builder: set an env var.
    #[must_use]
    pub fn with_env(mut self, key: impl Into<String>, val: impl Into<String>) -> Self {
        self.env.insert(key.into(), val.into());
        self
    }
}

/// Handle to a spawned cluster worker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerHandle {
    /// The worker_id from the original [`WorkerSpec`].
    pub worker_id: String,
    /// The ChronoVM sandbox id backing this worker.
    pub sandbox_id: String,
    /// Protocol version reported at spawn time.
    pub protocol_version: String,
    /// Current lifecycle state.
    pub state: WorkerState,
}

/// Request to run a task inside a cluster worker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunRequest {
    /// Which worker to run in.
    pub worker_id: String,
    /// Shell command to execute.
    pub command: String,
    /// Working directory override (optional).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Environment variables to set for this run.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// Wall-clock timeout in seconds. `None` means no timeout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
    /// Artifact paths to seed into the worker before running.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifacts_in: Vec<ArtifactEntry>,
}

impl RunRequest {
    /// Create a new run request.
    #[must_use]
    pub fn new(worker_id: impl Into<String>, command: impl Into<String>) -> Self {
        Self {
            worker_id: worker_id.into(),
            command: command.into(),
            cwd: None,
            env: BTreeMap::new(),
            timeout_secs: None,
            artifacts_in: Vec::new(),
        }
    }

    /// Builder: set cwd.
    #[must_use]
    pub fn with_cwd(mut self, cwd: impl Into<String>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    /// Builder: set timeout.
    #[must_use]
    pub fn with_timeout(mut self, secs: u64) -> Self {
        self.timeout_secs = Some(secs);
        self
    }

    /// Builder: add an artifact.
    #[must_use]
    pub fn with_artifact(mut self, path: impl Into<String>, bytes_base64: impl Into<String>) -> Self {
        self.artifacts_in.push(ArtifactEntry {
            path: path.into(),
            bytes_base64: bytes_base64.into(),
        });
        self
    }
}

/// Observation returned after a task run completes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunObservation {
    /// Which worker ran the task.
    pub worker_id: String,
    /// The sandbox id that executed the task.
    pub sandbox_id: String,
    /// Captured stdout.
    pub stdout: String,
    /// Captured stderr.
    pub stderr: String,
    /// Process exit code.
    pub exit_code: i32,
    /// Wall-clock execution time in milliseconds.
    pub elapsed_ms: u64,
    /// Artifacts produced by the task.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifacts_out: Vec<ArtifactEntry>,
}

impl RunObservation {
    /// Whether the command exited zero.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

/// A single artifact: a path inside the worker's microVM and its content
/// encoded as standard base64.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactEntry {
    /// Absolute path inside the worker's microVM.
    pub path: String,
    /// Content encoded as standard base64 (single line).
    pub bytes_base64: String,
}

/// Handle to a checkpoint of a cluster worker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckpointHandle {
    /// The worker_id that was checkpointed.
    pub worker_id: String,
    /// The sandbox_id that was checkpointed.
    pub sandbox_id: String,
    /// The checkpoint id returned by ChronoVM.
    pub checkpoint_id: String,
}

/// The zeroshot cluster worker backend trait, re-declared inline to avoid
/// pulling in the whole `the-open-engine/zeroshot` workspace.
///
/// Object-safe (`dyn ClusterWorkerBackend`) and `Send + Sync` so a single
/// backend can be shared across async tasks.
#[async_trait]
pub trait ClusterWorkerBackend: Send + Sync {
    /// Stable backend identifier, e.g. `chronovm`.
    fn backend_name(&self) -> &'static str;

    /// Spawn a new cluster worker.
    ///
    /// ChronoVM boots one KVM microVM from `spec` (`template`, `vcpus`,
    /// `mem_mib`), exports `spec.env`, and `mkdir -p`s `spec.workspace_dir`.
    ///
    /// # Errors
    ///
    /// Propagates validation and HTTP errors.
    async fn spawn_worker(&self, spec: &WorkerSpec) -> Result<WorkerHandle, Error>;

    /// Run a task inside a cluster worker.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors and reports an empty command as
    /// [`Error::InvalidRequest`].
    async fn run_task(&self, req: &RunRequest) -> Result<RunObservation, Error>;

    /// Write `bytes` to `path` inside the worker's microVM (base64
    /// round-trip, parent dirs created).
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors and a non-zero writer exit.
    async fn put_artifact(&self, worker_id: &str, path: &str, bytes: &[u8]) -> Result<(), Error>;

    /// Read `path` from the worker's microVM as bytes (base64 round-trip).
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors, a non-zero reader exit, and a payload that is
    /// not valid base64.
    async fn get_artifact(&self, worker_id: &str, path: &str) -> Result<Vec<u8>, Error>;

    /// Take a Merkle CoW checkpoint of a worker.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    async fn checkpoint_worker(&self, worker_id: &str) -> Result<CheckpointHandle, Error>;

    /// Fork a new worker from a checkpoint.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    async fn fork_worker(
        &self,
        checkpoint: &CheckpointHandle,
        new_worker_id: &str,
    ) -> Result<WorkerHandle, Error>;

    /// Hibernate a worker at $0/hr.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    async fn sleep_worker(&self, worker_id: &str) -> Result<(), Error>;

    /// Wake a hibernated worker.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    async fn wake_worker(&self, worker_id: &str) -> Result<(), Error>;

    /// Terminate a worker (idempotent: terminating an already-terminated
    /// worker is a no-op).
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors (a `404` destroy is treated as success).
    async fn terminate_worker(&self, worker_id: &str) -> Result<(), Error>;
}

/// The ChronoVM backend name reported by [`ChronoVmWorkerBackend`].
///
/// Free function so tests and diagnostics can assert the contract without
/// constructing a backend.
#[must_use]
pub const fn worker_backend_name() -> &'static str {
    ZEROSHOT_WORKER_BACKEND_NAME
}