//! Microsandbox types mirror: the minimal, self-contained set of types that
//! [`crate::backend::SandboxOps`] needs, re-declared inline so downstream
//! code can depend on this single crate without pulling in the whole
//! microsandbox workspace.
//!
//! Mirrors `superradcompany/microsandbox`'s `sdk/rust/lib/context/sandbox.rs`
//! and `sdk/rust/lib/sandbox/{status,config,handle,exec}.rs` contracts.

use std::collections::HashMap;

/// Lifecycle status of a sandbox, mirroring microsandbox's `SandboxStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxStatus {
    /// The sandbox has been created but not yet started.
    Created,
    /// The sandbox is running.
    Running,
    /// The sandbox is hibernated at `$0/hr` (ChronoVM extension).
    Sleeping,
    /// The sandbox has stopped.
    Stopped,
}

impl std::fmt::Display for SandboxStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SandboxStatus::Created => f.write_str("created"),
            SandboxStatus::Running => f.write_str("running"),
            SandboxStatus::Sleeping => f.write_str("sleeping"),
            SandboxStatus::Stopped => f.write_str("stopped"),
        }
    }
}

/// Configuration for creating a sandbox, mirroring microsandbox's
/// `SandboxConfig`.
#[derive(Debug, Clone, Default)]
pub struct SandboxConfig {
    /// Unique sandbox name.
    pub name: String,
    /// Image or template id to provision from.
    pub image: Option<String>,
    /// Alias for `image` kept for template-style providers (ChronoVM calls
    /// it a `template`). When both are set, `template` wins.
    pub template: Option<String>,
    /// vCPU count.
    pub cpus: Option<u32>,
    /// Memory in MiB.
    pub memory_mb: Option<u32>,
    /// Working directory that `exec` runs in (becomes `cd <workdir> && ...`).
    pub workdir: Option<String>,
    /// Environment variables exported before the command runs.
    pub env: HashMap<String, String>,
    /// Default shell used for command execution.
    pub shell: Option<String>,
}

impl SandboxConfig {
    /// Resolve the template id to provision from, falling back through
    /// `template` → `image`.
    #[must_use]
    pub fn resolved_template(&self) -> Option<&str> {
        self.template
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| self.image.as_deref().filter(|s| !s.is_empty()))
    }
}

/// A stable identity token that distinguishes one sandbox from another, even
/// when names are reused. Mirrors microsandbox's `SandboxIdentity`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SandboxIdentity {
    /// The ChronoVM sandbox id (`sbx-...`).
    SandboxId(String),
}

/// The result of a command execution, mirroring microsandbox's `ExecOutput`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecOutput {
    /// Captured standard output (sentinels stripped, trailing newline
    /// preserved when present).
    pub stdout: String,
    /// Captured standard error.
    pub stderr: String,
    /// Process exit code. `0` means success.
    pub exit_code: i32,
}

/// A lightweight persisted observation of a sandbox, mirroring
/// microsandbox's `SandboxRecord`.
#[derive(Debug, Clone)]
pub struct SandboxRecord {
    /// Sandbox name.
    pub name: String,
    /// ChronoVM sandbox id.
    pub sandbox_id: String,
    /// Current lifecycle status.
    pub status: SandboxStatus,
    /// The template the sandbox was provisioned from, when known.
    pub template: Option<String>,
}