//! Jujutsu (jj) workspace abstractions and the ChronoVM backend.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use crate::client::{
    build_env_and_cwd_command, encode_base64, shell_quote, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE,
    DEFAULT_VCPUS, MAX_FANOUT_WIDTH,
};
use crate::engine::ChronoVmEngine;
use crate::error::Error;

/// Why a Jujutsu (jj) `jj` operation runs inside a ChronoVM microVM rather
/// than a local shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JjEnvReason {
    /// Change-evaluation/test/rebase shards are speculative and branchable via CoW fanout.
    ParallelCoWFanout,
    /// Untrusted contributors and contributor PRs need hardware isolation.
    UntrustedContributors,
    /// Jujutsu operation log and conflict markers need the full `jj` toolchain
    /// and Linux syscalls.
    JjToolchainRequired,
    /// Platform-specific features and native deps escape into host-specific
    /// paths and must be sandboxed.
    PlatformIsolationRequired,
    /// Idle warm `.jj/` workspaces should cost nothing between operations.
    IdleCostFreeze,
    /// Explicit operator override.
    ExplicitPolicyOverride,
}

impl JjEnvReason {
    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ParallelCoWFanout => "parallel_cow_fanout",
            Self::UntrustedContributors => "untrusted_contributors",
            Self::JjToolchainRequired => "jj_toolchain_required",
            Self::PlatformIsolationRequired => "platform_isolation_required",
            Self::IdleCostFreeze => "idle_cost_freeze",
            Self::ExplicitPolicyOverride => "explicit_policy_override",
        }
    }
}

/// The kinds of `jj` operations that can be evaluated inside a Jujutsu workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JjOperation {
    /// `jj status` — show working-copy state.
    Status,
    /// `jj diff` — show change diff.
    Diff,
    /// `jj log` — show operation/commit log.
    Log,
    /// `jj rebase` — rebase commits onto a destination revision.
    Rebase,
    /// Evaluate a candidate change (e.g. run tests against a change).
    EvalChange,
}

impl JjOperation {
    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Diff => "diff",
            Self::Log => "log",
            Self::Rebase => "rebase",
            Self::EvalChange => "eval_change",
        }
    }

    /// The `jj` subcommand this operation maps to.
    #[must_use]
    pub const fn jj_subcommand(self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Diff => "diff",
            Self::Log => "log",
            Self::Rebase => "rebase",
            Self::EvalChange => "diff",
        }
    }
}

/// Specification of a Jujutsu workspace microVM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct JjWorkspaceSpec {
    /// Logical workspace id (Jujutsu-side handle).
    pub workspace_id: String,
    /// Absolute working directory inside the microVM (the jj repo root).
    pub workdir: String,
    /// Sandbox template id.
    pub template: String,
    /// vCPU count.
    pub vcpus: u32,
    /// Memory (MiB).
    pub mem_mib: u32,
    /// POSIX environment variables applied to every `jj` invocation.
    pub env_vars: Vec<(String, String)>,
}

impl JjWorkspaceSpec {
    /// Build a spec with defaults from a workspace id and workdir.
    #[must_use]
    pub fn new(workspace_id: impl Into<String>, workdir: impl Into<String>) -> Self {
        Self {
            workspace_id: workspace_id.into(),
            workdir: workdir.into(),
            template: DEFAULT_TEMPLATE.to_string(),
            vcpus: DEFAULT_VCPUS,
            mem_mib: DEFAULT_MEM_MIB,
            env_vars: Vec::new(),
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
        self.mem_mib = mib_sanitize(mem_mib);
        self
    }

    /// Attach a POSIX env var.
    #[must_use]
    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env_vars.push((key.into(), value.into()));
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
        if !self.workdir.trim().starts_with('/') {
            return Err(Error::Invalid("workdir must be an absolute path".to_string()));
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
        for (k, _) in &self.env_vars {
            if k.trim().is_empty() {
                return Err(Error::Invalid("env var keys must not be empty".to_string()));
            }
        }
        Ok(())
    }

    /// Guest path of the synced jj config file inside the microVM.
    #[must_use]
    pub fn jj_config_path(&self) -> String {
        let dir = self.workdir.trim_end_matches('/');
        format!("{dir}/.jj/config.toml")
    }

    /// Guest path of the warm `.jj/` repo directory.
    #[must_use]
    pub fn jj_dir_path(&self) -> String {
        let dir = self.workdir.trim_end_matches('/');
        format!("{dir}/.jj")
    }
}

/// Clamp a mem_mib value to a sane positive range.
fn mib_sanitize(mem_mib: u32) -> u32 {
    if mem_mib == 0 { 1 } else { mem_mib }
}

/// One Jujutsu task executed inside a workspace: a `jj <subcommand>` invocation.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct JjTaskSpec {
    /// Stable job id (used to correlate fanout branches).
    pub job_id: String,
    /// The kind of jj operation to perform.
    pub operation: JjOperation,
    /// Runner command invoked inside the microVM (typically `jj`).
    pub runner_cmd: String,
    /// Optional revset expression (`-r <revset>`).
    pub revset: Option<String>,
    /// Optional destination revision for rebase (`-d <rev>`).
    pub destination_rev: Option<String>,
    /// Optional verification command appended after `&&`.
    pub verify_cmd: Option<String>,
    /// Skip working-copy materialization (`--ignore-working-copy`).
    pub ignore_working_copy: bool,
    /// Optional working directory (defaults to the workspace workdir).
    pub cwd: Option<String>,
    /// POSIX environment variables for this invocation only.
    pub env: Vec<(String, String)>,
    /// Optional wall-clock timeout in seconds.
    pub timeout_secs: Option<u64>,
}

impl JjTaskSpec {
    /// Build a minimal `jj <subcommand>` spec.
    #[must_use]
    pub fn new(
        job_id: impl Into<String>,
        operation: JjOperation,
        runner_cmd: impl Into<String>,
    ) -> Self {
        Self {
            job_id: job_id.into(),
            operation,
            runner_cmd: runner_cmd.into(),
            revset: None,
            destination_rev: None,
            verify_cmd: None,
            ignore_working_copy: false,
            cwd: None,
            env: Vec::new(),
            timeout_secs: None,
        }
    }

    /// Set the revset (`-r`).
    #[must_use]
    pub fn with_revset(mut self, revset: impl Into<String>) -> Self {
        self.revset = Some(revset.into());
        self
    }

    /// Set the destination revision (`-d`) for rebase.
    #[must_use]
    pub fn with_destination_rev(mut self, rev: impl Into<String>) -> Self {
        self.destination_rev = Some(rev.into());
        self
    }

    /// Set a verification command (appended after `&&`).
    #[must_use]
    pub fn with_verify_cmd(mut self, cmd: impl Into<String>) -> Self {
        self.verify_cmd = Some(cmd.into());
        self
    }

    /// Set `--ignore-working-copy`.
    #[must_use]
    pub fn with_ignore_working_copy(mut self) -> Self {
        self.ignore_working_copy = true;
        self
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

    /// Validate task spec fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.job_id.trim().is_empty() {
            return Err(Error::Invalid("job_id must not be empty".to_string()));
        }
        if self.runner_cmd.trim().is_empty() {
            return Err(Error::Invalid("runner_cmd must not be empty".to_string()));
        }
        if let Some(rev) = self.revset.as_deref() {
            if rev.trim().is_empty() {
                return Err(Error::Invalid("revset must not be blank".to_string()));
            }
        }
        if let Some(rev) = self.destination_rev.as_deref() {
            if rev.trim().is_empty() {
                return Err(Error::Invalid("destination_rev must not be blank".to_string()));
            }
        }
        if let Some(cmd) = self.verify_cmd.as_deref() {
            if cmd.trim().is_empty() {
                return Err(Error::Invalid("verify_cmd must not be blank".to_string()));
            }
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

    /// Render the `jj <subcommand> …` CLI invocation with safe POSIX quoting.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when the runner command is blank.
    pub fn rendered_command(&self) -> Result<String, Error> {
        build_jj_command(self)
    }
}

/// Render the `jj <subcommand> …` CLI invocation from a task spec with safe
/// POSIX quoting.
///
/// The rendered command is
/// `<runner_cmd> <subcommand> [-r <revset>] [-d <dest>] [--ignore-working-copy]`.
/// Every token that can contain spaces or quotes is POSIX-quoted so spaces,
/// quotes, and `$` pass through literally.
///
/// When `verify_cmd` is set, the command becomes
/// `<jj_command> && <verify_cmd>`.
///
/// # Errors
/// Returns [`Error::Invalid`] when `spec.runner_cmd` is blank.
#[must_use = "the rendered command should be executed or inspected"]
pub fn build_jj_command(spec: &JjTaskSpec) -> Result<String, Error> {
    let runner = spec.runner_cmd.trim();
    if runner.is_empty() {
        return Err(Error::Invalid(
            "jj requires a non-empty runner command".to_string(),
        ));
    }

    let subcommand = spec.operation.jj_subcommand();
    let mut parts: Vec<String> = vec![shell_quote(runner), shell_quote(subcommand)];

    if let Some(rev) = spec.revset.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        parts.push("-r".to_string());
        parts.push(shell_quote(rev));
    }
    if let Some(dest) = spec.destination_rev.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        parts.push("-d".to_string());
        parts.push(shell_quote(dest));
    }
    if spec.ignore_working_copy {
        parts.push("--ignore-working-copy".to_string());
    }

    let jj_cmd = parts.join(" ");

    // Append verify command if present.
    let full_cmd = if let Some(verify) = spec.verify_cmd.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        format!("{jj_cmd} && {verify}")
    } else {
        jj_cmd
    };

    Ok(full_cmd)
}

/// Result of one Jujutsu task execution.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct JjTaskOutcome {
    /// Job id this outcome belongs to.
    pub job_id: String,
    /// The jj operation that ran.
    pub operation: JjOperation,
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
    /// Wall-clock duration in milliseconds.
    pub duration_ms: u64,
}

impl JjTaskOutcome {
    /// True when the task exited successfully.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

/// Aggregated report of an N-way parallel CoW task fanout.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct JjFanoutReport {
    /// Merkle CoW checkpoint id every branch was forked from.
    pub checkpoint_id: String,
    /// Per-branch task outcomes (sorted by branch order).
    pub outcomes: Vec<JjTaskOutcome>,
    /// Count of tasks with exit code 0.
    pub passed: usize,
    /// Count of tasks with non-zero exit code.
    pub failed: usize,
}

impl JjFanoutReport {
    /// True when every branch passed.
    #[must_use]
    pub fn all_passed(&self) -> bool {
        self.failed == 0 && !self.outcomes.is_empty()
    }

    /// Re-tally `passed`/`failed` from the outcome list.
    pub fn retally(&mut self) {
        self.passed = self.outcomes.iter().filter(|o| o.is_success()).count();
        self.failed = self.outcomes.len() - self.passed;
    }
}

/// Handle for one open Jujutsu workspace.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct JjWorkspace {
    /// Logical workspace id.
    pub workspace_id: String,
    /// Concrete ChronoVM sandbox id.
    pub sandbox_id: String,
    /// Template the workspace was created from.
    pub template: String,
    /// Working directory inside the microVM (the jj repo root).
    pub workdir: String,
    /// vCPU count the workspace was created with.
    pub vcpus: u32,
    /// Memory (MiB) the workspace was created with.
    pub mem_mib: u32,
    /// POSIX environment variables from the spec, applied to every task.
    pub env_vars: Vec<(String, String)>,
    /// Guest path of the synced jj config.
    pub jj_config_path: String,
    /// Whether the workspace is currently frozen at `$0/hr`.
    pub frozen: bool,
}

impl JjWorkspace {
    /// True when the workspace is live and ready for exec or snapshot.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        !self.frozen
    }

    /// Workspace-level env pairs borrowed for shell rendering.
    #[must_use]
    pub fn env_pairs(&self) -> Vec<(&str, &str)> {
        self.env_vars
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect()
    }
}

/// A Merkle CoW snapshot of a warm Jujutsu workspace (`.jj/` repo state).
///
/// `cache_key` is a deterministic content key that lets orchestrators
/// deduplicate identical snapshots and hit warm CoW forks.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct JjWorkspaceSnapshot {
    /// Logical workspace id the snapshot was captured from.
    pub workspace_id: String,
    /// ChronoVM Merkle CoW checkpoint id.
    pub checkpoint_id: String,
    /// Deterministic content/cache key for deduplication.
    pub cache_key: String,
}

impl JjWorkspaceSnapshot {
    /// Build a snapshot record.
    #[must_use]
    pub fn new(
        workspace_id: impl Into<String>,
        checkpoint_id: impl Into<String>,
        cache_key: impl Into<String>,
    ) -> Self {
        Self {
            workspace_id: workspace_id.into(),
            checkpoint_id: checkpoint_id.into(),
            cache_key: cache_key.into(),
        }
    }

    /// Validate snapshot fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if self.checkpoint_id.trim().is_empty() {
            return Err(Error::Invalid("checkpoint_id must not be empty".to_string()));
        }
        if self.cache_key.trim().is_empty() {
            return Err(Error::Invalid("cache_key must not be empty".to_string()));
        }
        Ok(())
    }
}

/// The Jujutsu workspace backend.
#[async_trait]
pub trait JjKvmWorkspace: Send + Sync {
    /// Stable identifier for this workspace implementation.
    fn workspace_name(&self) -> &'static str;

    /// Provision an isolated KVM microVM workspace for Jujutsu.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn provision_workspace(&self, spec: &JjWorkspaceSpec) -> Result<JjWorkspace, Error>;

    /// Sync raw jj config into the workspace.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn sync_jj_config(&self, workspace_id: &str, config_content: &str) -> Result<(), Error>;

    /// Read a workspace file back out (base64 transport).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn read_workspace_file(&self, workspace_id: &str, guest_path: &str) -> Result<Vec<u8>, Error>;

    /// Run one Jujutsu task honoring cwd and POSIX `export` env.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn run_task(&self, workspace_id: &str, task: &JjTaskSpec) -> Result<JjTaskOutcome, Error>;

    /// Snapshot the warm repo workspace (`.jj/`) via Merkle CoW.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn snapshot_repo_workspace(
        &self,
        workspace_id: &str,
        cache_key: &str,
    ) -> Result<JjWorkspaceSnapshot, Error>;

    /// Fan out N-way parallel CoW task execution from a snapshot using
    /// isolated engine clones, registering each branch on the parent engine AND
    /// the parent domain tracker map.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when the fanout width exceeds
    /// [`MAX_FANOUT_WIDTH`] or no branch can be forked.
    async fn fanout_changes_cow(
        &self,
        workspace_id: &str,
        snap: &JjWorkspaceSnapshot,
        tasks: &[JjTaskSpec],
    ) -> Result<JjFanoutReport, Error>;

    /// Freeze an idle workspace at `$0/hr`.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn freeze_workspace(&self, workspace_id: &str) -> Result<(), Error>;

    /// Wake a frozen workspace.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn wake_workspace(&self, workspace_id: &str) -> Result<(), Error>;

    /// Destroy a workspace idempotently.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn destroy_workspace(&self, workspace_id: &str) -> Result<(), Error>;

    /// Destroy all tracked workspaces; returns the first error, if any.
    ///
    /// # Errors
    /// Returns the first destroy error encountered.
    async fn destroy_all(&self) -> Result<(), Error>;
}

/// Shared, `Arc`-able state for [`ChronoVmJjWorkspace`].
#[derive(Debug)]
struct WorkspaceState {
    engine: ChronoVmEngine,
    workspaces: RwLock<HashMap<String, JjWorkspace>>,
    snapshots: RwLock<HashMap<String, JjWorkspaceSnapshot>>,
}

/// Concrete Jujutsu workspace backed by ChronoVM.
#[derive(Debug, Clone)]
pub struct ChronoVmJjWorkspace {
    state: Arc<WorkspaceState>,
}

impl ChronoVmJjWorkspace {
    /// Build from engine.
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self {
            state: Arc::new(WorkspaceState {
                engine,
                workspaces: RwLock::new(HashMap::new()),
                snapshots: RwLock::new(HashMap::new()),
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

    /// Track a workspace.
    async fn track_workspace(&self, ws: &JjWorkspace) {
        self.state
            .workspaces
            .write()
            .await
            .insert(ws.workspace_id.clone(), ws.clone());
    }

    /// Retrieve a tracked workspace.
    #[must_use]
    pub async fn get_workspace(&self, workspace_id: &str) -> Option<JjWorkspace> {
        self.state.workspaces.read().await.get(workspace_id).cloned()
    }

    /// Number of tracked workspaces.
    #[must_use]
    pub async fn tracked_workspace_count(&self) -> usize {
        self.state.workspaces.read().await.len()
    }

    /// Store a snapshot in the domain tracker.
    pub async fn track_snapshot(&self, snap: &JjWorkspaceSnapshot) {
        self.state
            .snapshots
            .write()
            .await
            .insert(snap.cache_key.clone(), snap.clone());
    }

    /// Retrieve a tracked snapshot by cache key.
    #[must_use]
    pub async fn get_snapshot(&self, cache_key: &str) -> Option<JjWorkspaceSnapshot> {
        self.state.snapshots.read().await.get(cache_key).cloned()
    }

    /// Number of tracked snapshots.
    #[must_use]
    pub async fn tracked_snapshot_count(&self) -> usize {
        self.state.snapshots.read().await.len()
    }

    /// Look up a tracked workspace or fail with a state error.
    async fn require_workspace(&self, workspace_id: &str) -> Result<JjWorkspace, Error> {
        self.get_workspace(workspace_id).await.ok_or_else(|| {
            Error::State(format!(
                "unknown workspace {} (create it with provision_workspace first)",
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
                        "unknown workspace {} (create it with provision_workspace first)",
                        workspace_id
                    )))
                } else {
                    Ok(resolved)
                }
            }
        }
    }

    /// Merge workspace-level and task-level env; task wins.
    fn merge_env(env_level: &[(String, String)], task: &JjTaskSpec) -> Vec<(String, String)> {
        let mut merged = env_level.to_vec();
        merged.extend(task.env.iter().cloned());
        merged
    }

    /// Render and exec a prepared task against a sandbox.
    async fn exec_task_in_sandbox(
        engine: &ChronoVmEngine,
        sandbox_id: &str,
        workspace_id: &str,
        task: &JjTaskSpec,
        merged_env: &[(String, String)],
        default_workdir: &str,
    ) -> Result<JjTaskOutcome, Error> {
        let env_pairs: Vec<(&str, &str)> = merged_env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();

        let jj_cmd = task.rendered_command()?;

        // Default cwd to the workspace workdir when unset.
        let default_cwd = default_workdir.trim();
        let cwd = task
            .cwd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| (!default_cwd.is_empty()).then_some(default_cwd));
        let cwd = cwd.filter(|s| !s.is_empty());
        let prepared = build_env_and_cwd_command(&jj_cmd, cwd, &env_pairs);

        let started = Instant::now();
        let out = engine
            .exec_in(sandbox_id, &prepared, None, task.timeout_secs)
            .await?;
        Ok(JjTaskOutcome {
            job_id: task.job_id.clone(),
            operation: task.operation,
            workspace_id: workspace_id.to_string(),
            sandbox_id: sandbox_id.to_string(),
            exit_code: out.exit_code,
            stdout: out.stdout,
            stderr: out.stderr,
            duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        })
    }
}

#[async_trait]
impl JjKvmWorkspace for ChronoVmJjWorkspace {
    fn workspace_name(&self) -> &'static str {
        "chronovm-jj-workspace"
    }

    async fn provision_workspace(&self, spec: &JjWorkspaceSpec) -> Result<JjWorkspace, Error> {
        spec.validate()?;
        let sandbox_id = self
            .state
            .engine
            .create_registered_sandbox(&spec.workspace_id, &spec.template, spec.vcpus, spec.mem_mib)
            .await?;
        let ws = JjWorkspace {
            workspace_id: spec.workspace_id.clone(),
            sandbox_id,
            template: spec.template.clone(),
            workdir: spec.workdir.clone(),
            vcpus: spec.vcpus,
            mem_mib: spec.mem_mib,
            env_vars: spec.env_vars.clone(),
            jj_config_path: spec.jj_config_path(),
            frozen: false,
        };
        self.track_workspace(&ws).await;
        tracing::info!(
            "provisioned jj workspace {} on {}",
            ws.workspace_id,
            ws.sandbox_id
        );
        Ok(ws)
    }

    async fn sync_jj_config(&self, workspace_id: &str, config_content: &str) -> Result<(), Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if config_content.trim().is_empty() {
            return Err(Error::Invalid(
                "config_content must not be empty".to_string(),
            ));
        }
        let ws = self.require_workspace(workspace_id).await?;
        self.state
            .engine
            .write_file_bytes(
                &ws.sandbox_id,
                &ws.jj_config_path,
                config_content.as_bytes(),
                None,
            )
            .await?;
        tracing::debug!("synced jj config into workspace {workspace_id}");
        Ok(())
    }

    async fn read_workspace_file(
        &self,
        workspace_id: &str,
        guest_path: &str,
    ) -> Result<Vec<u8>, Error> {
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

    async fn run_task(
        &self,
        workspace_id: &str,
        task: &JjTaskSpec,
    ) -> Result<JjTaskOutcome, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        task.validate()?;
        let ws = self.require_workspace(workspace_id).await?;

        let merged = Self::merge_env(&ws.env_vars, task);
        Self::exec_task_in_sandbox(
            &self.state.engine,
            &ws.sandbox_id,
            workspace_id,
            task,
            &merged,
            &ws.workdir,
        )
        .await
    }

    async fn snapshot_repo_workspace(
        &self,
        workspace_id: &str,
        cache_key: &str,
    ) -> Result<JjWorkspaceSnapshot, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if cache_key.trim().is_empty() {
            return Err(Error::Invalid("cache_key must not be empty".to_string()));
        }
        // Deterministic snapshot content key: workspace identity + the
        // caller-supplied cache key. Callers with identical inputs dedup on
        // the same key.
        let full_cache_key = format!("jj:{workspace_id}:{cache_key}");
        let sandbox_id = self.resolve_sandbox(workspace_id).await?;
        let checkpoint_id = self.state.engine.checkpoint_sandbox(&sandbox_id).await?;
        let snap = JjWorkspaceSnapshot::new(workspace_id, checkpoint_id.clone(), full_cache_key);
        snap.validate()?;
        self.track_snapshot(&snap).await;
        tracing::debug!(
            "snapshotted workspace {workspace_id} as {checkpoint_id} (cache_key {})",
            snap.cache_key
        );
        Ok(snap)
    }

    async fn fanout_changes_cow(
        &self,
        workspace_id: &str,
        snap: &JjWorkspaceSnapshot,
        tasks: &[JjTaskSpec],
    ) -> Result<JjFanoutReport, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        snap.validate()?;
        if tasks.is_empty() {
            return Err(Error::Invalid("fanout tasks must not be empty".to_string()));
        }
        if tasks.len() > MAX_FANOUT_WIDTH {
            return Err(Error::Invalid(format!(
                "fanout width {} exceeds max {MAX_FANOUT_WIDTH}",
                tasks.len()
            )));
        }
        for task in tasks {
            task.validate()?;
        }

        // Ensure the parent workspace exists; branches are registered on the
        // PARENT engine AND tracked in the parent domain map so later
        // exec/read/destroy calls on forked branches resolve cleanly.
        let parent = self.require_workspace(workspace_id).await?;
        if snap.workspace_id != workspace_id {
            return Err(Error::Invalid(format!(
                "snapshot belongs to workspace {} but fanout targets {}",
                snap.workspace_id, workspace_id
            )));
        }

        let mut outcomes = Vec::with_capacity(tasks.len());
        let mut first_err: Option<Error> = None;

        for (branch_idx, task) in tasks.iter().enumerate() {
            let branch_id = format!("{workspace_id}-fanout-{branch_idx}");
            let engine = self.state.engine.clone_for_parallel();
            let sandbox_id = engine
                .fork_registered_sandbox(&snap.checkpoint_id, &branch_id, parent.vcpus, parent.mem_mib)
                .await;
            match sandbox_id {
                Ok(id) => {
                    // Register the forked branch on BOTH the parent engine
                    // registry and the parent domain tracker map.
                    self.state.engine.register_sandbox(&branch_id, id.clone()).await;
                    let branch_ws = JjWorkspace {
                        workspace_id: branch_id.clone(),
                        sandbox_id: id.clone(),
                        template: parent.template.clone(),
                        workdir: parent.workdir.clone(),
                        vcpus: parent.vcpus,
                        mem_mib: parent.mem_mib,
                        env_vars: parent.env_vars.clone(),
                        jj_config_path: parent.jj_config_path.clone(),
                        frozen: false,
                    };
                    self.track_workspace(&branch_ws).await;

                    let merged = Self::merge_env(&branch_ws.env_vars, task);
                    let task_result = Self::exec_task_in_sandbox(
                        &self.state.engine,
                        &id,
                        workspace_id,
                        task,
                        &merged,
                        &branch_ws.workdir,
                    )
                    .await;
                    match task_result {
                        Ok(r) => outcomes.push(r),
                        Err(e) => {
                            if first_err.is_none() {
                                first_err = Some(e);
                            }
                        }
                    }
                }
                Err(e) => {
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
            }
        }

        let mut report = JjFanoutReport {
            checkpoint_id: snap.checkpoint_id.clone(),
            outcomes,
            passed: 0,
            failed: 0,
        };
        report.retally();

        match first_err {
            Some(e) if report.outcomes.is_empty() => Err(e),
            _ => Ok(report),
        }
    }

    async fn freeze_workspace(&self, workspace_id: &str) -> Result<(), Error> {
        let sandbox_id = self.resolve_sandbox(workspace_id).await?;
        self.state.engine.sleep_sandbox(&sandbox_id).await?;
        self.set_frozen(workspace_id, true).await;
        tracing::debug!("froze workspace {workspace_id} at $0/hr");
        Ok(())
    }

    async fn wake_workspace(&self, workspace_id: &str) -> Result<(), Error> {
        let sandbox_id = self.resolve_sandbox(workspace_id).await?;
        self.state.engine.wake_sandbox(&sandbox_id).await?;
        self.set_frozen(workspace_id, false).await;
        tracing::debug!("woke workspace {workspace_id}");
        Ok(())
    }

    async fn destroy_workspace(&self, workspace_id: &str) -> Result<(), Error> {
        self.state
            .engine
            .destroy_registered_sandbox(workspace_id)
            .await?;
        self.state.workspaces.write().await.remove(workspace_id);
        tracing::debug!("destroyed workspace {workspace_id}");
        Ok(())
    }

    async fn destroy_all(&self) -> Result<(), Error> {
        self.state.engine.destroy_all_sandboxes().await?;
        self.state.workspaces.write().await.clear();
        self.state.snapshots.write().await.clear();
        Ok(())
    }
}

/// Derive a deterministic content cache key for a set of imported file payloads
/// (path + bytes). Handy for CoW dedup: identical inputs produce the same key
/// and can reuse a warm snapshot.
#[must_use]
pub fn derive_cache_key(files: &[(&str, &[u8])]) -> String {
    let mut parts: Vec<String> = Vec::new();
    for (path, bytes) in files {
        let encoded = encode_base64(bytes);
        parts.push(format!("{path}:{encoded}"));
    }
    let joined = parts.join("|");
    // Cheap deterministic digest: FNV-1a over the joined payload.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in joined.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("fnv1a:{hash:016x}")
}

/// Default Jujutsu workspace workdir inside the microVM.
pub const DEFAULT_JJ_WORKDIR: &str = "/workspace";