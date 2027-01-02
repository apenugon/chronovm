//! OpenBitFun `PtcRuntime` + `SessionExecutionTarget` contract types.
//!
//! This module re-declares a minimal, self-contained mirror of the upstream
//! OpenBitFun runtime contract from `crates/contracts/runtime-ports/src/lib.rs`,
//! so downstream code can depend on this single crate without pulling in the
//! whole OpenBitFun workspace.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Kind of execution target for a session.
///
/// Mirrors the upstream `SessionExecutionTargetKind` enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionExecutionTargetKind {
    /// Local execution (same host, no VM).
    Local,
    /// Remote microVM execution (ChronoVM or similar).
    RemoteMicroVm,
}

/// Configuration for where and how a session's execution environment is
/// provisioned.
///
/// Mirrors the upstream `SessionExecutionTarget` struct.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SessionExecutionTarget {
    /// Unique session identifier.
    pub id: String,
    /// Execution target kind.
    pub kind: SessionExecutionTargetKind,
    /// Template for the VM (or checkpoint id when forking).
    pub template: String,
    /// vCPU count for the VM.
    pub vcpus: u32,
    /// Memory (MiB) for the VM.
    pub mem_mib: u32,
    /// Absolute workspace root inside the VM.
    pub workspace_root: String,
}

impl SessionExecutionTarget {
    /// Build a new target with explicit values.
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        template: impl Into<String>,
        vcpus: u32,
        mem_mib: u32,
        workspace_root: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            kind: SessionExecutionTargetKind::RemoteMicroVm,
            template: template.into(),
            vcpus,
            mem_mib,
            workspace_root: workspace_root.into(),
        }
    }

    /// Build a local execution target (no VM).
    #[must_use]
    pub fn local(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            kind: SessionExecutionTargetKind::Local,
            template: String::new(),
            vcpus: 0,
            mem_mib: 0,
            workspace_root: String::new(),
        }
    }

    /// Check if this target provisions a remote microVM.
    #[must_use]
    pub fn is_remote(&self) -> bool {
        matches!(self.kind, SessionExecutionTargetKind::RemoteMicroVm)
    }
}

/// Availability status of the PTC runtime.
///
/// Mirrors the upstream `PtcRuntimeAvailability` enum.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum PtcRuntimeAvailability {
    /// Runtime is available at the given endpoint and version.
    Available {
        /// Base URL of the runtime endpoint.
        endpoint: String,
        /// Version string.
        version: String,
    },
    /// Runtime is unavailable for the given reason.
    Unavailable {
        /// Reason for unavailability.
        reason: String,
    },
}

impl PtcRuntimeAvailability {
    /// Check if the runtime is available.
    #[must_use]
    pub fn is_available(&self) -> bool {
        matches!(self, Self::Available { .. })
    }
}

/// Request to execute code in a session.
///
/// Mirrors the upstream `PtcExecutionRequest` struct.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PtcExecutionRequest {
    /// Session identifier (provisions or reuses a VM keyed by this id).
    pub session_id: String,
    /// Shell command to execute.
    pub code: String,
    /// Programming language or shell (e.g. `"bash"`, `"python"`).
    pub language: String,
    /// Working directory inside the VM (or `None` for the default workspace).
    pub cwd: Option<String>,
    /// Environment variables to set before execution.
    pub env: Vec<(String, String)>,
    /// Optional wall-clock timeout in seconds.
    pub timeout_secs: Option<u64>,
    /// Files to upload before execution (`(path, content)` pairs).
    pub files: Vec<(String, Vec<u8>)>,
}

impl PtcExecutionRequest {
    /// Build a new execution request.
    #[must_use]
    pub fn new(session_id: impl Into<String>, code: impl Into<String>, language: impl Into<String>) -> Self {
        Self {
            session_id: session_id.into(),
            code: code.into(),
            language: language.into(),
            cwd: None,
            env: Vec::new(),
            timeout_secs: None,
            files: Vec::new(),
        }
    }

    /// Builder: set the working directory.
    #[must_use]
    pub fn with_cwd(mut self, cwd: impl Into<String>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    /// Builder: add an environment variable.
    #[must_use]
    pub fn with_env(mut self, key: impl Into<String>, val: impl Into<String>) -> Self {
        self.env.push((key.into(), val.into()));
        self
    }

    /// Builder: set the timeout in seconds.
    #[must_use]
    pub fn with_timeout(mut self, secs: u64) -> Self {
        self.timeout_secs = Some(secs);
        self
    }

    /// Builder: add a file for upload.
    #[must_use]
    pub fn with_file(mut self, path: impl Into<String>, content: Vec<u8>) -> Self {
        self.files.push((path.into(), content));
        self
    }

    /// Validate the request.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Invalid`] for a blank session id or empty code.
    pub fn validate(&self) -> Result<(), Error> {
        if self.session_id.trim().is_empty() {
            return Err(Error::Invalid("session_id must not be empty".to_string()));
        }
        if self.code.trim().is_empty() {
            return Err(Error::Invalid("code must not be empty".to_string()));
        }
        Ok(())
    }
}

/// Response from a PTC execution.
///
/// Mirrors the upstream `PtcExecutionResponse` struct.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PtcExecutionResponse {
    /// Standard output.
    pub stdout: String,
    /// Standard error.
    pub stderr: String,
    /// Exit code.
    pub exit_code: i32,
    /// Elapsed time in milliseconds.
    pub elapsed_ms: u64,
    /// Sandbox id where the execution ran.
    pub sandbox_id: String,
}

impl PtcExecutionResponse {
    /// Check if the execution succeeded.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

/// Reference to a workspace snapshot (checkpoint).
///
/// Mirrors the upstream `WorkspaceSnapshotRef` struct.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WorkspaceSnapshotRef {
    /// Session id the snapshot was taken from.
    pub session_id: String,
    /// Sandbox id where the session was running.
    pub sandbox_id: String,
    /// Checkpoint id.
    pub checkpoint_id: String,
}

/// Error taxonomy for the `PtcRuntime` trait.
///
/// Covers setup-time failures, remote API failures, and process-level errors.
#[derive(Debug, Error)]
pub enum Error {
    /// The caller supplied an invalid request or config.
    #[error("invalid: {0}")]
    Invalid(String),
    /// The request was denied by policy or permissions.
    #[error("denied: {0}")]
    Denied(String),
    /// A required dependency or resource was unavailable.
    #[error("unavailable: {0}")]
    Unavailable(String),
    /// The runtime does not support the requested operation.
    #[error("unsupported: {0}")]
    Unsupported(String),
    /// A file / command operation failed inside the microVM.
    #[error("process failed: {0}")]
    Process(String),
    /// The session's microVM terminated before the operation completed.
    #[error("terminated: {0}")]
    Terminated(String),
    /// The ChronoVM API key is missing or empty (setup-time failure).
    #[error("ChronoVM API key not set (set CHRONOVM_API_KEY or pass api_key explicitly; free key: https://chronovm.com/studio?tab=billing)")]
    MissingApiKey,
    /// The HTTP client could not be constructed (setup-time failure).
    #[error("http client: {0}")]
    HttpSetup(String),
    /// A remote ChronoVM Edge request failed (transport or HTTP status).
    #[error("ChronoVM {operation} failed: {message}")]
    Remote {
        /// The operation that failed, e.g. `create sandbox`.
        operation: &'static str,
        /// Transport or provider-level message.
        message: String,
    },
    /// A response payload was missing an expected field.
    #[error("ChronoVM {operation} response: {message}")]
    Decode {
        /// The operation that produced the bad payload.
        operation: &'static str,
        /// What went wrong decoding it.
        message: String,
    },
}

impl Error {
    /// Classify this error into a coarse kind for callers who only need to
    /// branch on the class of failure without matching every variant.
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        match self {
            Self::Invalid(_) | Self::MissingApiKey | Self::HttpSetup(_) => ErrorKind::Invalid,
            Self::Denied(_) => ErrorKind::Denied,
            Self::Unavailable(_) => ErrorKind::Unavailable,
            Self::Unsupported(_) => ErrorKind::Unsupported,
            Self::Terminated(_) => ErrorKind::Terminated,
            Self::Process(_) | Self::Remote { .. } | Self::Decode { .. } => ErrorKind::Failed,
        }
    }

    /// Convert to the `String` error type (for interop with traits that use
    /// `Result<T, String>`).
    #[must_use]
    pub fn into_string(self) -> String {
        self.to_string()
    }
}

/// Coarse error classification for the `PtcRuntime` trait.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    /// Invalid request, config, or setup failure.
    Invalid,
    /// Denied by policy or permissions.
    Denied,
    /// Unavailable resource or capacity.
    Unavailable,
    /// Unsupported operation.
    Unsupported,
    /// Terminated session or sandbox.
    Terminated,
    /// Process, remote, or decode failure.
    Failed,
}

/// The PTC Runtime trait: remote microVM execution seam.
///
/// Mirrors the upstream `PtcRuntime` trait from
/// `crates/contracts/runtime-ports/src/lib.rs`.
#[async_trait]
pub trait PtcRuntime: Send + Sync {
    /// Check the runtime's availability.
    async fn availability(&self) -> PtcRuntimeAvailability;

    /// Execute code in a session (provisions or reuses a VM).
    ///
    /// # Errors
    ///
    /// Propagates [`Error`] variants on setup, transport, or process failure.
    async fn execute(&self, req: PtcExecutionRequest) -> Result<PtcExecutionResponse, Error>;

    /// Take a workspace snapshot (Merkle CoW checkpoint) for a session.
    ///
    /// # Errors
    ///
    /// Propagates [`Error`] on decode or remote failure.
    async fn snapshot_session(&self, session_id: &str) -> Result<WorkspaceSnapshotRef, Error>;

    /// Fork a new session from a snapshot.
    ///
    /// # Errors
    ///
    /// Propagates [`Error`] on create or transport failure.
    async fn fork_session(
        &self,
        snapshot: &WorkspaceSnapshotRef,
        new_session_id: &str,
    ) -> Result<String, Error>;

    /// Hibernate a session at `$0/hr` idle billing.
    ///
    /// # Errors
    ///
    /// Propagates [`Error`] on remote failure.
    async fn sleep_session(&self, session_id: &str) -> Result<(), Error>;

    /// Resume a hibernated session.
    ///
    /// # Errors
    ///
    /// Propagates [`Error`] on remote failure.
    async fn wake_session(&self, session_id: &str) -> Result<(), Error>;

    /// Destroy a session's VM (idempotent: 404 is OK).
    ///
    /// # Errors
    ///
    /// Propagates [`Error`] on non-404 remote failure.
    async fn destroy_session(&self, session_id: &str) -> Result<(), Error>;
}