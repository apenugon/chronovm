//! Zed Agent Panel / ACP workspace abstractions and the ChronoVM backend.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use crate::client::{build_env_and_cwd_command, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS};
use crate::engine::ChronoVmEngine;
use crate::error::Error;

/// Why a workspace runs inside a ChronoVM microVM rather than a local shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZedWorkspaceReason {
    /// The Agent Panel edit is speculative and should be branchable.
    SpeculativeEditBranching,
    /// Agent commands need native toolchains and full Linux syscalls.
    NativeToolchainRequired,
    /// The edit session must survive laptop sleep/disconnect.
    DurableRemoteSession,
    /// Idle workspaces should cost nothing until resumed.
    IdleCostFreeze,
    /// Explicit operator override.
    ExplicitPolicyOverride,
}

impl ZedWorkspaceReason {
    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SpeculativeEditBranching => "speculative_edit_branching",
            Self::NativeToolchainRequired => "native_toolchain_required",
            Self::DurableRemoteSession => "durable_remote_session",
            Self::IdleCostFreeze => "idle_cost_freeze",
            Self::ExplicitPolicyOverride => "explicit_policy_override",
        }
    }
}

/// Specification of a Zed Agent Panel remote workspace.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ZedWorkspaceSpec {
    /// Logical workspace id (Zed-side handle).
    pub workspace_id: String,
    /// Absolute project root inside the microVM.
    pub project_root: String,
    /// Sandbox template id.
    pub template: String,
    /// vCPU count.
    pub vcpus: u32,
    /// Memory (MiB).
    pub mem_mib: u32,
    /// POSIX environment variables applied to agent commands.
    pub env: Vec<(String, String)>,
    /// Why the workspace is hosted remotely.
    pub reason: ZedWorkspaceReason,
}

impl ZedWorkspaceSpec {
    /// Build a spec with defaults from a workspace id and project root.
    #[must_use]
    pub fn new(
        workspace_id: impl Into<String>,
        project_root: impl Into<String>,
    ) -> Self {
        Self {
            workspace_id: workspace_id.into(),
            project_root: project_root.into(),
            template: DEFAULT_TEMPLATE.to_string(),
            vcpus: DEFAULT_VCPUS,
            mem_mib: DEFAULT_MEM_MIB,
            env: Vec::new(),
            reason: ZedWorkspaceReason::NativeToolchainRequired,
        }
    }

    /// Attach a sandbox template.
    #[must_use]
    pub fn with_template(mut self, template: impl Into<String>) -> Self {
        self.template = template.into();
        self
    }

    /// Attach sizing.
    #[must_use]
    pub fn with_sizing(mut self, vcpus: u32, mem_mib: u32) -> Self {
        self.vcpus = vcpus;
        self.mem_mib = mem_mib;
        self
    }

    /// Attach a POSIX env var.
    #[must_use]
    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// Attach the hosting reason.
    #[must_use]
    pub fn with_reason(mut self, reason: ZedWorkspaceReason) -> Self {
        self.reason = reason;
        self
    }

    /// Validate spec fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if !self.project_root.trim().starts_with('/') {
            return Err(Error::Invalid(
                "project_root must be an absolute path".to_string(),
            ));
        }
        if self.template.trim().is_empty() {
            return Err(Error::Invalid("template must not be empty".to_string()));
        }
        if self.vcpus == 0 {
            return Err(Error::Invalid("vcpus must be > 0".to_string()));
        }
        if self.mem_mib == 0 {
            return Err(Error::Invalid("mem_mib must be > 0".to_string()));
        }
        for (k, _) in &self.env {
            if k.trim().is_empty() {
                return Err(Error::Invalid("env keys must not be empty".to_string()));
            }
        }
        Ok(())
    }
}

/// One terminal command run by the Zed Agent Panel inside a workspace.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ZedAgentCommand {
    /// Shell command to run.
    pub command: String,
    /// Optional working directory (defaults to the workspace project root).
    pub cwd: Option<String>,
    /// POSIX environment variables for this command only.
    pub env: Vec<(String, String)>,
    /// Optional wall-clock timeout in seconds.
    pub timeout_secs: Option<u64>,
}

impl ZedAgentCommand {
    /// Build a minimal command.
    #[must_use]
    pub fn new(command: impl Into<String>) -> Self {
        Self {
            command: command.into(),
            cwd: None,
            env: Vec::new(),
            timeout_secs: None,
        }
    }

    /// Attach a working directory.
    #[must_use]
    pub fn with_cwd(mut self, cwd: impl Into<String>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    /// Attach a POSIX env var.
    #[must_use]
    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// Attach a wall-clock timeout.
    #[must_use]
    pub fn with_timeout(mut self, secs: u64) -> Self {
        self.timeout_secs = Some(secs);
        self
    }

    /// Validate command fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.command.trim().is_empty() {
            return Err(Error::Invalid("command must not be empty".to_string()));
        }
        for (k, _) in &self.env {
            if k.trim().is_empty() {
                return Err(Error::Invalid("env keys must not be empty".to_string()));
            }
        }
        if self.timeout_secs == Some(0) {
            return Err(Error::Invalid("timeout_secs must be > 0".to_string()));
        }
        Ok(())
    }

    /// Render the POSIX shell line: `cd <cwd> && export ... && <command>`.
    #[must_use]
    pub fn rendered_command(&self) -> String {
        let env_pairs: Vec<(&str, &str)> = self
            .env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        build_env_and_cwd_command(&self.command, self.cwd.as_deref(), &env_pairs)
    }
}

/// Result of one Zed Agent Panel terminal command.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ZedToolResult {
    /// Logical workspace id.
    pub workspace_id: String,
    /// Concrete sandbox id.
    pub sandbox_id: String,
    /// Process exit code.
    pub exit_code: i32,
    /// Clean stdout (sentinel stripped).
    pub stdout: String,
    /// Raw stderr.
    pub stderr: String,
}

impl ZedToolResult {
    /// True when the command exited successfully.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

/// Handle for one open Zed workspace.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ZedWorkspace {
    /// Logical workspace id.
    pub workspace_id: String,
    /// Concrete ChronoVM sandbox id.
    pub sandbox_id: String,
    /// Template the workspace was created from.
    pub template: String,
    /// Project root inside the microVM.
    pub project_root: String,
    /// Why the workspace is hosted remotely.
    pub reason: ZedWorkspaceReason,
    /// POSIX environment variables from the spec, applied to every agent
    /// command in this workspace.
    pub env: Vec<(String, String)>,
    /// Whether the workspace is currently frozen at `$0/hr`.
    pub frozen: bool,
}

impl ZedWorkspace {
    /// True when the workspace is live and ready for exec or snapshot.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        !self.frozen
    }

    /// Workspace-level env pairs borrowed for shell rendering.
    #[must_use]
    pub fn env_pairs(&self) -> Vec<(&str, &str)> {
        self.env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect()
    }
}

/// Specification for one speculative edit branch.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ZedBranchSpec {
    /// Merkle CoW checkpoint id to branch from.
    pub ckpt_id: String,
    /// Logical names for the forked branches.
    pub branch_ids: Vec<String>,
    /// vCPUs per branch.
    pub vcpus: u32,
    /// Memory (MiB) per branch.
    pub mem_mib: u32,
}

impl ZedBranchSpec {
    /// Build a branch spec with default sizing.
    #[must_use]
    pub fn new(ckpt_id: impl Into<String>, branch_ids: Vec<String>) -> Self {
        Self {
            ckpt_id: ckpt_id.into(),
            branch_ids,
            vcpus: DEFAULT_VCPUS,
            mem_mib: DEFAULT_MEM_MIB,
        }
    }

    /// Validate branch fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.ckpt_id.trim().is_empty() {
            return Err(Error::Invalid("checkpoint id must not be empty".to_string()));
        }
        if self.branch_ids.is_empty() {
            return Err(Error::Invalid("branch_ids must not be empty".to_string()));
        }
        for id in &self.branch_ids {
            if id.trim().is_empty() {
                return Err(Error::Invalid("branch ids must not be empty".to_string()));
            }
        }
        if self.vcpus == 0 {
            return Err(Error::Invalid("vcpus must be > 0".to_string()));
        }
        if self.mem_mib == 0 {
            return Err(Error::Invalid("mem_mib must be > 0".to_string()));
        }
        Ok(())
    }
}

/// Outcome of forking one speculative edit branch.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ZedBranchOutcome {
    /// Logical branch id.
    pub branch_id: String,
    /// Concrete sandbox id of the forked microVM.
    pub sandbox_id: String,
    /// Source checkpoint id.
    pub ckpt_id: String,
    /// Workspace this branch was forked from.
    pub workspace_id: String,
}

/// The Zed Agent Panel remote workspace backend.
#[async_trait]
pub trait ZedAgentBackend: Send + Sync {
    /// Stable identifier for this backend implementation.
    fn backend_name(&self) -> &'static str;

    /// Open an isolated KVM microVM workspace for the Agent Panel.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn open_workspace(&self, spec: &ZedWorkspaceSpec) -> Result<ZedWorkspace, Error>;

    /// Sync an editor buffer into the workspace microVM (base64 transport).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn sync_buffer(
        &self,
        workspace_id: &str,
        guest_path: &str,
        bytes: &[u8],
    ) -> Result<(), Error>;

    /// Read a file back out of the workspace microVM (base64 transport).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn read_buffer(&self, workspace_id: &str, guest_path: &str) -> Result<Vec<u8>, Error>;

    /// Run one terminal command honoring cwd and POSIX `export` env.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn run_terminal_command(
        &self,
        workspace_id: &str,
        cmd: &ZedAgentCommand,
    ) -> Result<ZedToolResult, Error>;

    /// Snapshot the workspace (Merkle CoW) and return the checkpoint id.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn snapshot_workspace(&self, workspace_id: &str) -> Result<String, Error>;

    /// Fork N parallel speculative edit branches from a checkpoint using
    /// isolated engine clones, registering each branch on the parent engine.
    ///
    /// # Errors
    /// Propagates provider errors when no fork succeeds.
    async fn fork_speculative_branches(
        &self,
        workspace_id: &str,
        spec: &ZedBranchSpec,
    ) -> Result<Vec<ZedBranchOutcome>, Error>;

    /// Freeze an idle workspace at `$0/hr`.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn freeze_workspace(&self, workspace_id: &str) -> Result<(), Error>;

    /// Resume a frozen workspace.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn resume_workspace(&self, workspace_id: &str) -> Result<(), Error>;

    /// Close a workspace idempotently.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn close_workspace(&self, workspace_id: &str) -> Result<(), Error>;

    /// Close all tracked workspaces; returns the first error, if any.
    ///
    /// # Errors
    /// Returns the first close error encountered.
    async fn close_all(&self) -> Result<(), Error>;
}

/// Shared, `Arc`-able state for [`ChronoVmZedBackend`].
#[derive(Debug)]
struct BackendState {
    engine: ChronoVmEngine,
    workspaces: RwLock<HashMap<String, ZedWorkspace>>,
}

/// Concrete Zed Agent Panel remote workspace backend backed by ChronoVM.
#[derive(Debug, Clone)]
pub struct ChronoVmZedBackend {
    state: Arc<BackendState>,
}

impl ChronoVmZedBackend {
    /// Build from engine.
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self {
            state: Arc::new(BackendState {
                engine,
                workspaces: RwLock::new(HashMap::new()),
            }),
        }
    }

    /// Build as `Arc`.
    #[must_use]
    pub fn arc(engine: ChronoVmEngine) -> Arc<Self> {
        Arc::new(Self::new(engine))
    }

    /// Build from API key.
    ///
    /// # Errors
    /// Propagates engine build errors.
    pub fn from_api_key(api_key: impl Into<String>) -> Result<Self, Error> {
        Ok(Self::new(ChronoVmEngine::from_api_key(api_key)?))
    }

    /// Borrow the underlying engine.
    #[must_use]
    pub fn engine(&self) -> &ChronoVmEngine {
        &self.state.engine
    }

    /// Track a workspace with a given state.
    async fn track_workspace(&self, ws: &ZedWorkspace) {
        self.state
            .workspaces
            .write()
            .await
            .insert(ws.workspace_id.clone(), ws.clone());
    }

    /// Retrieve a tracked workspace.
    #[must_use]
    pub async fn get_workspace(&self, workspace_id: &str) -> Option<ZedWorkspace> {
        self.state.workspaces.read().await.get(workspace_id).cloned()
    }

    /// Number of tracked workspaces.
    #[must_use]
    pub async fn tracked_workspace_count(&self) -> usize {
        self.state.workspaces.read().await.len()
    }

    /// Look up a tracked workspace or fail with a state error.
    async fn require_workspace(&self, workspace_id: &str) -> Result<ZedWorkspace, Error> {
        self.get_workspace(workspace_id).await.ok_or_else(|| {
            Error::State(format!(
                "unknown workspace {} (open it with open_workspace first)",
                workspace_id
            ))
        })
    }

    /// Mutate a tracked workspace's frozen flag.
    async fn set_frozen(&self, workspace_id: &str, frozen: bool) {
        if let Some(ws) = self.state.workspaces.write().await.get_mut(workspace_id) {
            ws.frozen = frozen;
        }
    }

    /// Resolve the sandbox id backing a workspace or logical name.
    async fn resolve_sandbox(&self, workspace_id: &str) -> Result<String, Error> {
        let ws = self.get_workspace(workspace_id).await;
        match ws {
            Some(ws) => Ok(ws.sandbox_id),
            None => {
                let resolved = self.state.engine.resolve_sandbox_id(workspace_id).await;
                if resolved == workspace_id {
                    Err(Error::State(format!(
                        "unknown workspace {} (open it with open_workspace first)",
                        workspace_id
                    )))
                } else {
                    Ok(resolved)
                }
            }
        }
    }
}

#[async_trait]
impl ZedAgentBackend for ChronoVmZedBackend {
    fn backend_name(&self) -> &'static str {
        "chronovm-zed-backend"
    }

    async fn open_workspace(&self, spec: &ZedWorkspaceSpec) -> Result<ZedWorkspace, Error> {
        spec.validate()?;
        let sandbox_id = self
            .state
            .engine
            .create_registered_sandbox(
                &spec.workspace_id,
                &spec.template,
                spec.vcpus,
                spec.mem_mib,
            )
            .await?;
        self.state
            .engine
            .exec_in(
                &sandbox_id,
                &crate::client::build_mkdir_script(&spec.project_root),
                None,
                None,
            )
            .await?;
        let ws = ZedWorkspace {
            workspace_id: spec.workspace_id.clone(),
            sandbox_id,
            template: spec.template.clone(),
            project_root: spec.project_root.clone(),
            reason: spec.reason,
            env: spec.env.clone(),
            frozen: false,
        };
        self.track_workspace(&ws).await;
        tracing::info!(
            "opened Zed workspace {} on {} (reason: {})",
            ws.workspace_id,
            ws.sandbox_id,
            ws.reason.as_str()
        );
        Ok(ws)
    }

    async fn sync_buffer(
        &self,
        workspace_id: &str,
        guest_path: &str,
        bytes: &[u8],
    ) -> Result<(), Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if guest_path.trim().is_empty() {
            return Err(Error::Invalid("guest_path must not be empty".to_string()));
        }
        let sandbox_id = self.resolve_sandbox(workspace_id).await?;
        self.state
            .engine
            .write_file_bytes(&sandbox_id, guest_path, bytes, None)
            .await
    }

    async fn read_buffer(&self, workspace_id: &str, guest_path: &str) -> Result<Vec<u8>, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if guest_path.trim().is_empty() {
            return Err(Error::Invalid("guest_path must not be empty".to_string()));
        }
        let sandbox_id = self.resolve_sandbox(workspace_id).await?;
        self.state
            .engine
            .read_file_bytes(&sandbox_id, guest_path, None)
            .await
    }

    async fn run_terminal_command(
        &self,
        workspace_id: &str,
        cmd: &ZedAgentCommand,
    ) -> Result<ZedToolResult, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        cmd.validate()?;
        let ws = self.require_workspace(workspace_id).await?;

        // Merge workspace-level env with command-level env; command wins.
        let mut merged: Vec<(String, String)> = ws.env.clone();
        merged.extend(cmd.env.iter().cloned());
        let env_pairs: Vec<(&str, &str)> = merged
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();

        // Default cwd to the workspace project root when unset.
        let default_cwd = ws.project_root.trim();
        let cwd = cmd
            .cwd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| (!default_cwd.is_empty()).then_some(default_cwd));
        let cwd = cwd.filter(|s| !s.is_empty());
        let prepared = build_env_and_cwd_command(&cmd.command, cwd, &env_pairs);
        let out = self
            .state
            .engine
            .exec_in(&ws.sandbox_id, &prepared, None, cmd.timeout_secs)
            .await?;

        Ok(ZedToolResult {
            workspace_id: workspace_id.to_string(),
            sandbox_id: ws.sandbox_id,
            exit_code: out.exit_code,
            stdout: out.stdout,
            stderr: out.stderr,
        })
    }

    async fn snapshot_workspace(&self, workspace_id: &str) -> Result<String, Error> {
        let sandbox_id = self.resolve_sandbox(workspace_id).await?;
        let ckpt_id = self.state.engine.checkpoint_sandbox(&sandbox_id).await?;
        tracing::debug!("snapshotted workspace {workspace_id} as {ckpt_id}");
        Ok(ckpt_id)
    }

    async fn fork_speculative_branches(
        &self,
        workspace_id: &str,
        spec: &ZedBranchSpec,
    ) -> Result<Vec<ZedBranchOutcome>, Error> {
        spec.validate()?;
        // Ensure the parent workspace exists; branches are registered on
        // the parent engine and tracked as workspaces so later exec/read/destroy calls resolve.
        let parent = self.require_workspace(workspace_id).await?;
        let mut results = Vec::with_capacity(spec.branch_ids.len());
        let mut first_err: Option<Error> = None;

        for branch_id in &spec.branch_ids {
            let engine = self.state.engine.clone_for_parallel();
            let sandbox_id = engine
                .fork_registered_sandbox(&spec.ckpt_id, branch_id, spec.vcpus, spec.mem_mib)
                .await;
            match sandbox_id {
                Ok(id) => {
                    // Always register the branch on the PARENT engine AND track it
                    // in workspaces so subsequent exec/read/destroy calls resolve cleanly.
                    self.state
                        .engine
                        .register_sandbox(branch_id, id.clone())
                        .await;
                    let branch_ws = ZedWorkspace {
                        workspace_id: branch_id.clone(),
                        sandbox_id: id.clone(),
                        template: parent.template.clone(),
                        project_root: parent.project_root.clone(),
                        reason: ZedWorkspaceReason::SpeculativeEditBranching,
                        env: parent.env.clone(),
                        frozen: false,
                    };
                    self.track_workspace(&branch_ws).await;
                    results.push(ZedBranchOutcome {
                        branch_id: branch_id.clone(),
                        sandbox_id: id,
                        ckpt_id: spec.ckpt_id.clone(),
                        workspace_id: workspace_id.to_string(),
                    });
                }
                Err(e) => {
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
            }
        }

        match first_err {
            Some(e) if results.is_empty() => Err(e),
            _ => Ok(results),
        }
    }

    async fn freeze_workspace(&self, workspace_id: &str) -> Result<(), Error> {
        let sandbox_id = self.resolve_sandbox(workspace_id).await?;
        self.state.engine.sleep_sandbox(&sandbox_id).await?;
        self.set_frozen(workspace_id, true).await;
        tracing::debug!("froze workspace {workspace_id} at $0/hr");
        Ok(())
    }

    async fn resume_workspace(&self, workspace_id: &str) -> Result<(), Error> {
        let sandbox_id = self.resolve_sandbox(workspace_id).await?;
        self.state.engine.wake_sandbox(&sandbox_id).await?;
        self.set_frozen(workspace_id, false).await;
        tracing::debug!("resumed workspace {workspace_id}");
        Ok(())
    }

    async fn close_workspace(&self, workspace_id: &str) -> Result<(), Error> {
        self.state
            .engine
            .destroy_registered_sandbox(workspace_id)
            .await?;
        self.state.workspaces.write().await.remove(workspace_id);
        tracing::debug!("closed workspace {workspace_id}");
        Ok(())
    }

    async fn close_all(&self) -> Result<(), Error> {
        self.state.engine.destroy_all_sandboxes().await?;
        self.state.workspaces.write().await.clear();
        Ok(())
    }
}
