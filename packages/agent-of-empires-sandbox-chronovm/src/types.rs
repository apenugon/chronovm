// agent-of-empires `src/plugin/sandbox.rs` mirror: the sandbox plugin
// contract ChronoVM must satisfy.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::error::ChronoVmError;

/// A fully resolved launch: program path, args, working directory and env.
/// Mirrors agent-of-empires `ResolvedLaunch`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedLaunch {
    /// Program to execute inside the sandbox.
    pub program: PathBuf,
    /// Arguments passed to `program`.
    pub args: Vec<String>,
    /// Working directory for the program.
    pub cwd: PathBuf,
    /// Environment variables for the program.
    pub env: BTreeMap<String, String>,
}

/// A prepared launch: same shape as [`ResolvedLaunch`], produced by
/// [`SandboxBackend::prepare`] and consumed by the sandbox runner. Mirrors
/// agent-of-empires `PreparedLaunch`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreparedLaunch {
    /// Program to execute inside the sandbox.
    pub program: PathBuf,
    /// Arguments passed to `program`.
    pub args: Vec<String>,
    /// Working directory for the program.
    pub cwd: PathBuf,
    /// Environment variables for the program.
    pub env: BTreeMap<String, String>,
}

/// Sandbox backend contract implemented by [`crate::backend::ChronoVmSandboxBackend`].
/// Mirrors agent-of-empires `src/plugin/sandbox.rs::SandboxBackend`.
pub trait SandboxBackend: Send + Sync {
    /// Stable backend identifier, e.g. `"chronovm"`.
    fn name(&self) -> &'static str;

    /// Validate and prepare a launch for remote execution.
    ///
    /// # Errors
    ///
    /// Returns [`ChronoVmError`] when `launch.program` is empty or the env
    /// map cannot be prepared deterministically.
    fn prepare(&self, launch: &ResolvedLaunch) -> Result<PreparedLaunch, ChronoVmError>;
}

/// Outcome of a remote execution, returned by
/// [`crate::backend::ChronoVmSandboxBackend::run_launch`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecOutput {
    /// Captured standard output (sentinels stripped).
    pub stdout: String,
    /// Captured standard error.
    pub stderr: String,
    /// Process exit code; `0` typically means success.
    pub exit_code: i32,
    /// The sandbox the command ran in.
    pub sandbox_id: String,
}