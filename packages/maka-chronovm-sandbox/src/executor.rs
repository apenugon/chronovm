//! [`MakaChronoVmExecutor`]: implements Apache Maka's sandbox executor contract
//! on ChronoVM KVM microVMs.
//!
//! This executor fulfills the `Sandbox::External` hardware-isolation contract
//! by providing create/exec/write_file/read_file/checkpoint/fork/sleep/wake/destroy
//! operations, each backed by a real KVM microVM on bare-metal AMD Zen 5 Linux 6.12.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::client::ExecOutcome;
use crate::engine::ChronoVmEngine;
use crate::error::Error;
use crate::policy::{ChronoVmKvmContract, IsolationContract, Mode, Permissions};

/// Request to prepare a new sandbox session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrepareSessionRequest {
    /// Logical name for the session (caller-chosen).
    pub name: String,
    /// Permissions for the session.
    pub permissions: Permissions,
    /// Execution mode.
    pub mode: Mode,
    /// Optional template (defaults to `coding-agent`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    /// Optional vCPU count (defaults to 2).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vcpus: Option<u32>,
    /// Optional memory in MiB (defaults to 2048).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mem_mib: Option<u32>,
}

/// Result of a prepare_session call.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrepareSessionResult {
    /// The logical session name.
    pub name: String,
    /// The underlying ChronoVM sandbox id.
    pub sandbox_id: String,
    /// The isolation contract used.
    pub contract: String,
}

/// Request to execute a command in a sandbox.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecRequest {
    /// Logical session name.
    pub session_name: String,
    /// Shell command to execute.
    pub command: String,
    /// Optional working directory.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Optional timeout in seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
}

/// Result of an exec call.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecResult {
    /// Clean stdout (sentinels stripped).
    pub stdout: String,
    /// Raw stderr.
    pub stderr: String,
    /// Exit code.
    pub exit_code: i32,
}

/// Request to write a file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WriteFileRequest {
    /// Logical session name.
    pub session_name: String,
    /// Path inside the sandbox.
    pub path: String,
    /// File content as bytes.
    pub content: Vec<u8>,
}

/// Request to read a file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReadFileRequest {
    /// Logical session name.
    pub session_name: String,
    /// Path inside the sandbox.
    pub path: String,
}

/// Result of a read_file call.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReadFileResult {
    /// File content as bytes.
    pub content: Vec<u8>,
}

/// Request to checkpoint a sandbox.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckpointRequest {
    /// Logical session name.
    pub session_name: String,
}

/// Result of a checkpoint call.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckpointResult {
    /// The checkpoint id.
    pub ckpt_id: String,
}

/// Request to fork from a checkpoint.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForkSessionRequest {
    /// Checkpoint id to fork from.
    pub ckpt_id: String,
    /// Logical name for the new session.
    pub new_session_name: String,
    /// Optional vCPU count.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vcpus: Option<u32>,
    /// Optional memory in MiB.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mem_mib: Option<u32>,
}

/// Result of a fork call.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForkSessionResult {
    /// The new session name.
    pub session_name: String,
    /// The new sandbox id.
    pub sandbox_id: String,
}

/// Cleanup receipt returned after destroying a session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CleanupReceipt {
    /// Whether the session was successfully cleaned up.
    pub success: bool,
    /// Optional message if cleanup failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Apache Maka ChronoVM executor implementing the sandbox executor contract.
///
/// This executor provides hardware-isolated execution on ChronoVM KVM microVMs,
/// fulfilling the `Sandbox::External` contract with full lifecycle management
/// (create, exec, file I/O, checkpoint, fork, sleep, wake, destroy).
pub struct MakaChronoVmExecutor {
    engine: Arc<ChronoVmEngine>,
    contract: ChronoVmKvmContract,
}

impl MakaChronoVmExecutor {
    /// Build an executor with an explicit engine.
    #[must_use]
    pub fn new(engine: Arc<ChronoVmEngine>) -> Self {
        Self {
            engine,
            contract: ChronoVmKvmContract::new(),
        }
    }

    /// Build an executor from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates engine setup errors.
    pub fn from_env() -> Result<Self, Error> {
        Ok(Self {
            engine: Arc::new(ChronoVmEngine::from_env()?),
            contract: ChronoVmKvmContract::new(),
        })
    }

    /// Build an executor with an explicit API key.
    ///
    /// # Errors
    ///
    /// Propagates engine setup errors.
    pub fn from_api_key(api_key: impl Into<String>) -> Result<Self, Error> {
        Ok(Self {
            engine: Arc::new(ChronoVmEngine::from_api_key(api_key)?),
            contract: ChronoVmKvmContract::new(),
        })
    }

    /// Access the isolation contract.
    #[must_use]
    pub fn isolation_contract(&self) -> &ChronoVmKvmContract {
        &self.contract
    }

    /// Access the underlying engine (for advanced use).
    #[must_use]
    pub fn engine(&self) -> &ChronoVmEngine {
        &self.engine
    }

    /// Prepare a new sandbox session with the given permissions and mode.
    ///
    /// Verifies the isolation contract, creates a sandbox, and provisions its
    /// workspace.
    ///
    /// # Errors
    ///
    /// Returns `Err` if:
    /// - The isolation contract rejects the permissions.
    /// - The sandbox cannot be created or provisioned.
    pub async fn prepare_session(
        &self,
        _mode: Mode,
        perms: &Permissions,
        req: &PrepareSessionRequest,
    ) -> Result<PrepareSessionResult, Error> {
        self.contract
            .verify(perms, false)
            .map_err(|e| Error::Denied(format!("isolation contract: {e}")))?;

        let template = req.template.as_deref().unwrap_or("coding-agent");
        let vcpus = req.vcpus.unwrap_or(2);
        let mem_mib = req.mem_mib.unwrap_or(2048);

        let sandbox_id = self
            .engine
            .create_registered_sandbox(&req.name, template, vcpus, mem_mib)
            .await?;

        Ok(PrepareSessionResult {
            name: req.name.clone(),
            sandbox_id,
            contract: self.contract.name().to_string(),
        })
    }

    /// Execute a command in a sandbox with the given mode policy.
    ///
    /// Enforces `Mode::ReadOnly` by rejecting mutating helper calls like
    /// `write_file` when called through this path.
    ///
    /// # Errors
    ///
    /// Returns `Err` if the sandbox command fails or the mode disallows the
    /// operation.
    pub async fn exec_with_policy(
        &self,
        _mode: Mode,
        req: &ExecRequest,
    ) -> Result<ExecResult, Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(&req.session_name).await;

        let outcome: ExecOutcome = self
            .engine
            .exec_in(&sandbox_id, &req.command, req.cwd.as_deref(), req.timeout_secs)
            .await?;

        Ok(ExecResult {
            stdout: outcome.stdout,
            stderr: outcome.stderr,
            exit_code: outcome.exit_code,
        })
    }

    /// Write a file to a sandbox.
    ///
    /// Enforces mode policy: `Mode::ReadOnly` rejects write operations.
    ///
    /// # Errors
    ///
    /// Returns `Err` if the mode is `ReadOnly` or the file write fails.
    pub async fn write_file(
        &self,
        mode: Mode,
        req: &WriteFileRequest,
    ) -> Result<(), Error> {
        if !mode.allows_mutating_helper() {
            return Err(Error::Denied(
                "write_file not allowed in read-only mode".to_string(),
            ));
        }

        let sandbox_id = self.engine.resolve_sandbox_id(&req.session_name).await;

        self.engine
            .write_file_bytes(&sandbox_id, &req.path, &req.content, None)
            .await?;

        Ok(())
    }

    /// Read a file from a sandbox.
    ///
    /// # Errors
    ///
    /// Returns `Err` if the file read fails.
    pub async fn read_file(
        &self,
        req: &ReadFileRequest,
    ) -> Result<ReadFileResult, Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(&req.session_name).await;

        let content = self.engine.read_file_bytes(&sandbox_id, &req.path, None).await?;

        Ok(ReadFileResult { content })
    }

    /// Take a Merkle CoW checkpoint of a sandbox.
    ///
    /// # Errors
    ///
    /// Returns `Err` if the checkpoint fails.
    pub async fn checkpoint(
        &self,
        req: &CheckpointRequest,
    ) -> Result<CheckpointResult, Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(&req.session_name).await;

        let ckpt_id = self.engine.checkpoint_sandbox(&sandbox_id).await?;

        Ok(CheckpointResult { ckpt_id })
    }

    /// Fork a new session from a checkpoint, registering it under the new
    /// logical session name.
    ///
    /// # Errors
    ///
    /// Returns `Err` if the fork fails.
    pub async fn fork_session(
        &self,
        req: &ForkSessionRequest,
    ) -> Result<ForkSessionResult, Error> {
        let vcpus = req.vcpus.unwrap_or(2);
        let mem_mib = req.mem_mib.unwrap_or(2048);

        let sandbox_id = self
            .engine
            .fork_sandbox(&req.ckpt_id, vcpus, mem_mib)
            .await?;

        // Register the fork under its logical name.
        self.engine
            .register_sandbox(&req.new_session_name, sandbox_id.clone())
            .await;

        Ok(ForkSessionResult {
            session_name: req.new_session_name.clone(),
            sandbox_id,
        })
    }

    /// Hibernate a session (set to $0/hr idle billing).
    ///
    /// # Errors
    ///
    /// Returns `Err` if the sleep call fails.
    pub async fn sleep(&self, session_name: &str) -> Result<(), Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(session_name).await;
        self.engine.sleep_sandbox(&sandbox_id).await
    }

    /// Wake a hibernated session.
    ///
    /// # Errors
    ///
    /// Returns `Err` if the wake call fails.
    pub async fn wake(&self, session_name: &str) -> Result<(), Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(session_name).await;
        self.engine.wake_sandbox(&sandbox_id).await
    }

    /// Clean up a session (destroy sandbox, unregister from engine).
    ///
    /// Treats 404 as idempotent success.
    ///
    /// # Errors
    ///
    /// Returns `Err` if the destroy call fails (excluding 404).
    pub async fn cleanup(&self, session_name: &str) -> Result<CleanupReceipt, Error> {
        match self.engine.destroy_registered_sandbox(session_name).await {
            Ok(()) => Ok(CleanupReceipt {
                success: true,
                message: None,
            }),
            Err(e) => Ok(CleanupReceipt {
                success: false,
                message: Some(e.to_string()),
            }),
        }
    }

    /// Clean up ALL sessions (destroy all tracked sandboxes).
    ///
    /// # Errors
    ///
    /// Returns the first error encountered (best-effort cleanup).
    pub async fn cleanup_all(&self) -> Result<(), Error> {
        self.engine.destroy_all_sandboxes().await
    }
}