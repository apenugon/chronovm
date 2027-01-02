//! Mirror of OpenInterpreter's core sandbox types: [`SandboxSelection`],
//! [`SandboxPolicy`], [`CommandSpec`] and [`SandboxExecResult`].
//!
//! The types are re-declared here so downstream code can depend on this single
//! crate without pulling in the whole OpenInterpreter workspace.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Which sandbox flavor to use for a given policy.
///
/// OpenInterpreter ships several built-in selections; ChronoVM implements the
/// KVM-backed variant and maps the others onto KVM microVMs with varying
/// degrees of restriction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxSelection {
    /// Full-access KVM microVM (default). Writable roots + network access.
    ChronoVmKvm,
    /// Read-only KVM microVM: no writable roots, no network.
    ReadOnly,
    /// Workspace-write KVM microVM: writable roots only, no network.
    WorkspaceWrite,
    /// Full-access KVM microVM: writable roots + network + full env passthrough.
    DangerFullAccess,
}

impl SandboxSelection {
    /// Human-readable name (used for template mapping and logging).
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            SandboxSelection::ChronoVmKvm => "chronovm_kvm",
            SandboxSelection::ReadOnly => "read_only",
            SandboxSelection::WorkspaceWrite => "workspace_write",
            SandboxSelection::DangerFullAccess => "danger_full_access",
        }
    }
}

/// Whether a policy allows network access out of the sandbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkAccess {
    /// No outbound network.
    None,
    /// Full outbound network.
    Full,
    /// Localhost / loopback only.
    Localhost,
}

/// A sandbox policy: what the agent is allowed to do inside the VM.
///
/// This is a mirror of OpenInterpreter's `SandboxPolicy` shape, so callers
/// can pass their existing policy structs directly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxPolicy {
    /// Which sandbox flavor to use.
    pub selection: SandboxSelection,
    /// Absolute paths that may be written to inside the VM. Empty for
    /// read-only policies.
    pub writable_roots: Vec<PathBuf>,
    /// Whether outbound network is allowed.
    pub network_access: NetworkAccess,
    /// Allowlist of env var names that may be forwarded into the VM. Empty
    /// means "reject any explicit env override" — the caller must set env
    /// inside the VM via a command wrapper.
    pub env_allowlist: Vec<String>,
}

impl SandboxPolicy {
    /// Build a default full-access policy (`ChronoVmKvm`, full network, empty
    /// env allowlist, no writable roots).
    #[must_use]
    pub fn full_access() -> Self {
        Self {
            selection: SandboxSelection::ChronoVmKvm,
            writable_roots: Vec::new(),
            network_access: NetworkAccess::Full,
            env_allowlist: Vec::new(),
        }
    }

    /// Build a read-only policy with no writable roots and no network.
    #[must_use]
    pub fn read_only() -> Self {
        Self {
            selection: SandboxSelection::ReadOnly,
            writable_roots: Vec::new(),
            network_access: NetworkAccess::None,
            env_allowlist: Vec::new(),
        }
    }

    /// Build a workspace-write policy.
    #[must_use]
    pub fn workspace_write(roots: Vec<PathBuf>) -> Self {
        Self {
            selection: SandboxSelection::WorkspaceWrite,
            writable_roots: roots,
            network_access: NetworkAccess::None,
            env_allowlist: Vec::new(),
        }
    }

    /// Whether any env var key in `keys` is in the allowlist. Empty allowlist
    /// means "reject everything".
    #[must_use]
    pub fn allows_env(&self, keys: &[String]) -> bool {
        if self.env_allowlist.is_empty() {
            return keys.is_empty();
        }
        keys.iter().all(|k| self.env_allowlist.contains(k))
    }
}

/// A command to run inside the sandbox.
///
/// This is a mirror of OpenInterpreter's `CommandSpec` shape.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandSpec {
    /// Program to run (e.g. `bash`, `python`).
    pub program: PathBuf,
    /// Arguments passed to `program`.
    pub args: Vec<String>,
    /// Working directory inside the VM. `None` means the default (`/`).
    pub cwd: Option<PathBuf>,
    /// Environment variables to set before running the program.
    pub env: std::collections::BTreeMap<String, String>,
    /// Hard timeout in milliseconds. `None` means "no timeout" (rely on the
    /// VM's own limits).
    pub timeout_ms: Option<u64>,
}

impl CommandSpec {
    /// Build a minimal `CommandSpec` with only `program` set.
    #[must_use]
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            cwd: None,
            env: std::collections::BTreeMap::new(),
            timeout_ms: None,
        }
    }
}

/// Result of a sandboxed command execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxExecResult {
    /// Clean stdout (sentinel markers stripped).
    pub stdout: String,
    /// Raw stderr.
    pub stderr: String,
    /// Exit code returned by the wrapped command.
    pub exit_code: i32,
    /// The sandbox id that ran the command.
    pub sandbox_id: String,
}