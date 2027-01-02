//! Turborepo monorepo task fanout abstractions and the ChronoVM warm-cache runner.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use crate::client::{build_env_and_cwd_command, DEFAULT_MEM_MIB, DEFAULT_VCPUS};
use crate::engine::ChronoVmEngine;
use crate::error::Error;

/// Maximum vCPUs supported by a fanout branch (Pro plan: 32-vCPU burst).
pub const MAX_FANOUT_VCPUS: u32 = 32;

/// Build the `turbo run <task>` shell command for a [`TurboTaskSpec`].
///
/// Always emits `turbo run <task_name>` followed by `--filter=<package_filter>`
/// (when non-empty) and any extra args, each POSIX-single-quoted so that
/// package globs, quotes, and `$` pass through literally.
///
/// # Errors
/// Returns [`Error::Invalid`] when `task_name` is empty.
pub fn build_turbo_command(task_name: &str, package_filter: &str, extra_args: &[String]) -> Result<String, Error> {
    if task_name.trim().is_empty() {
        return Err(Error::Invalid("task_name must not be empty".to_string()));
    }
    let mut cmd = format!("turbo run {}", shell_quote_trimmed(task_name));
    if !package_filter.trim().is_empty() {
        cmd.push_str(&format!(" --filter={}", shell_quote_trimmed(package_filter)));
    }
    for arg in extra_args {
        cmd.push_str(&format!(" {}", shell_quote_trimmed(arg)));
    }
    Ok(cmd)
}

fn shell_quote_trimmed(val: &str) -> String {
    crate::client::shell_quote(val.trim())
}

/// A single Turborepo package task to run inside the warm monorepo workspace.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TurboTaskSpec {
    /// Package selector passed to `--filter=` (e.g. `@acme/web`, `./packages/*`).
    pub package_filter: String,
    /// Turbo task name (e.g. `build`, `test`, `lint`).
    pub task_name: String,
    /// Extra CLI arguments appended verbatim (each POSIX-quoted).
    pub extra_args: Vec<String>,
    /// Optional working directory inside the microVM (defaults to the workspace root).
    pub cwd: Option<String>,
    /// Optional POSIX environment variables applied via `export`.
    pub env: Vec<(String, String)>,
    /// Optional wall-clock timeout in seconds.
    pub timeout_secs: Option<u64>,
}

impl TurboTaskSpec {
    /// Build a minimal spec that runs `turbo run <task_name>` at the workspace root.
    #[must_use]
    pub fn new(task_name: impl Into<String>) -> Self {
        Self {
            package_filter: String::new(),
            task_name: task_name.into(),
            extra_args: Vec::new(),
            cwd: None,
            env: Vec::new(),
            timeout_secs: None,
        }
    }

    /// Restrict the run to a package selector (`--filter=<package_filter>`).
    #[must_use]
    pub fn with_filter(mut self, package_filter: impl Into<String>) -> Self {
        self.package_filter = package_filter.into();
        self
    }

    /// Append extra CLI arguments.
    #[must_use]
    pub fn with_extra_args(mut self, args: Vec<String>) -> Self {
        self.extra_args = args;
        self
    }

    /// Attach a working directory.
    #[must_use]
    pub fn with_cwd(mut self, cwd: impl Into<String>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    /// Attach a POSIX environment variable.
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

    /// Validate task fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.task_name.trim().is_empty() {
            return Err(Error::Invalid("task_name must not be empty".to_string()));
        }
        if self.timeout_secs == Some(0) {
            return Err(Error::Invalid("timeout_secs must be > 0".to_string()));
        }
        Ok(())
    }

    /// Generate the full `turbo run ...` shell command.
    ///
    /// # Errors
    /// Propagates [`build_turbo_command`] validation and [`Self::validate`] errors.
    pub fn to_command(&self) -> Result<String, Error> {
        self.validate()?;
        build_turbo_command(&self.task_name, &self.package_filter, &self.extra_args)
    }

    /// Generate the shell command with POSIX `export` env and `cd` wrapping.
    ///
    /// # Errors
    /// Propagates [`Self::to_command`] errors.
    pub fn to_wrapped_command(&self) -> Result<String, Error> {
        let base = self.to_command()?;
        let env_pairs: Vec<(&str, &str)> = self
            .env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        Ok(build_env_and_cwd_command(&base, self.cwd.as_deref(), &env_pairs))
    }

    /// Number of environment variables.
    #[must_use]
    pub fn env_len(&self) -> usize {
        self.env.len()
    }
}

/// A warm monorepo snapshot on ChronoVM (Merkle CoW checkpoint).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TurboCacheSnapshot {
    /// Logical monorepo workspace name.
    pub workspace_id: String,
    /// Merkle CoW checkpoint id.
    pub checkpoint_id: String,
    /// Hash of the lockfile the snapshot was warmed against (cache-busting key).
    pub lockfile_hash: String,
}

impl TurboCacheSnapshot {
    /// Build a snapshot record.
    #[must_use]
    pub fn new(
        workspace_id: impl Into<String>,
        checkpoint_id: impl Into<String>,
        lockfile_hash: impl Into<String>,
    ) -> Self {
        Self {
            workspace_id: workspace_id.into(),
            checkpoint_id: checkpoint_id.into(),
            lockfile_hash: lockfile_hash.into(),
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
        if self.lockfile_hash.trim().is_empty() {
            return Err(Error::Invalid("lockfile_hash must not be empty".to_string()));
        }
        Ok(())
    }

    /// True when this snapshot matches a lockfile hash (warm-cache hit).
    #[must_use]
    pub fn matches_lockfile(&self, lockfile_hash: &str) -> bool {
        self.lockfile_hash == lockfile_hash
    }
}

/// Outcome of one Turborepo task run inside a warm workspace or CoW fork.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TurboTaskOutcome {
    /// Package selector the task ran against (empty when unfiltered).
    pub package_filter: String,
    /// Turbo task name.
    pub task_name: String,
    /// Concrete sandbox id where the task ran.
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

impl TurboTaskOutcome {
    /// True when the task exited successfully.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

/// Aggregate report from an N-way CoW fanout of Turborepo tasks.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TurboFanoutReport {
    /// Merkle CoW checkpoint id the fanout branched from.
    pub checkpoint_id: String,
    /// Per-branch task outcomes.
    pub outcomes: Vec<TurboTaskOutcome>,
    /// Count of successful outcomes.
    pub passed: usize,
    /// Count of failed outcomes.
    pub failed: usize,
}

impl TurboFanoutReport {
    /// Build a report and tally pass/fail counts from outcomes.
    #[must_use]
    pub fn from_outcomes(checkpoint_id: impl Into<String>, outcomes: Vec<TurboTaskOutcome>) -> Self {
        let passed = outcomes.iter().filter(|o| o.is_success()).count();
        let failed = outcomes.len().saturating_sub(passed);
        Self {
            checkpoint_id: checkpoint_id.into(),
            outcomes,
            passed,
            failed,
        }
    }

    /// True when every task passed.
    #[must_use]
    pub fn all_passed(&self) -> bool {
        self.failed == 0 && !self.outcomes.is_empty()
    }

    /// Total number of task outcomes.
    #[must_use]
    pub fn total(&self) -> usize {
        self.outcomes.len()
    }
}

/// Resource sizing for a Turborepo warm-cache microVM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TurboSizing {
    /// vCPU count (clamped to `MAX_FANOUT_VCPUS` on fanout).
    pub vcpus: u32,
    /// Memory (MiB).
    pub mem_mib: u32,
}

impl TurboSizing {
    /// Validate sizing fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.vcpus == 0 {
            return Err(Error::Invalid("vcpus must be > 0".to_string()));
        }
        if self.mem_mib == 0 {
            return Err(Error::Invalid("mem_mib must be > 0".to_string()));
        }
        Ok(())
    }

    /// Clamp vCPUs to the 32-vCPU Pro burst ceiling.
    #[must_use]
    pub fn clamped(&self) -> Self {
        Self {
            vcpus: self.vcpus.min(MAX_FANOUT_VCPUS),
            mem_mib: self.mem_mib,
        }
    }
}

impl Default for TurboSizing {
    /// Conservative default: 2 vCPUs, 2 GiB.
    fn default() -> Self {
        Self {
            vcpus: DEFAULT_VCPUS,
            mem_mib: DEFAULT_MEM_MIB,
        }
    }
}

/// Parameters for preparing (warming) one monorepo workspace.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PrepareMonorepoRequest {
    /// Logical workspace name (used as the engine registry key).
    pub workspace_id: String,
    /// Sandbox template id.
    pub template: String,
    /// Resource sizing for the warm microVM.
    pub sizing: TurboSizing,
    /// Lockfile hash used to key the warm cache.
    pub lockfile_hash: String,
}

impl PrepareMonorepoRequest {
    /// Build a prepare request with default template and sizing.
    #[must_use]
    pub fn new(workspace_id: impl Into<String>, lockfile_hash: impl Into<String>) -> Self {
        Self {
            workspace_id: workspace_id.into(),
            template: crate::client::DEFAULT_TEMPLATE.to_string(),
            sizing: TurboSizing::default(),
            lockfile_hash: lockfile_hash.into(),
        }
    }

    /// Validate prepare fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if self.template.trim().is_empty() {
            return Err(Error::Invalid("template must not be empty".to_string()));
        }
        if self.lockfile_hash.trim().is_empty() {
            return Err(Error::Invalid("lockfile_hash must not be empty".to_string()));
        }
        self.sizing.validate()
    }
}

/// The Turborepo monorepo warm-cache ChronoVM runner.
#[async_trait]
pub trait TurboRunner: Send + Sync {
    /// Create a warm monorepo microVM (provisioned, registered, ready for files).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn prepare_monorepo(&self, req: &PrepareMonorepoRequest) -> Result<TurboCacheSnapshot, Error>;

    /// Write a monorepo file (base64 transport) into the warm workspace.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn put_workspace_file(
        &self,
        workspace_id: &str,
        guest_path: &str,
        bytes: &[u8],
    ) -> Result<(), Error>;

    /// Read a monorepo file (base64 transport) back out of the warm workspace.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn get_workspace_file(&self, workspace_id: &str, guest_path: &str) -> Result<Vec<u8>, Error>;

    /// Run one Turborepo task inside the warm workspace.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn run_turbo_task(
        &self,
        workspace_id: &str,
        spec: &TurboTaskSpec,
    ) -> Result<TurboTaskOutcome, Error>;

    /// Snapshot the warm monorepo (Merkle CoW) and return the cache snapshot.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn snapshot_warm_cache(&self, workspace_id: &str) -> Result<TurboCacheSnapshot, Error>;

    /// Fan out N parallel CoW branches and run one Turborepo task per branch.
    ///
    /// # Errors
    /// Returns the first fork error when no branch could be created.
    async fn fanout_tasks_cow(
        &self,
        snapshot: &TurboCacheSnapshot,
        tasks: &[TurboTaskSpec],
        sizing: &TurboSizing,
    ) -> Result<TurboFanoutReport, Error>;

    /// Freeze the warm workspace at `$0/hr` (sleep).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn freeze_warm_cache(&self, workspace_id: &str) -> Result<(), Error>;

    /// Wake a frozen warm workspace.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn wake_warm_cache(&self, workspace_id: &str) -> Result<(), Error>;

    /// Tear down one workspace (and its branches) idempotently.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn teardown_workspace(&self, workspace_id: &str) -> Result<(), Error>;

    /// Tear down every tracked workspace; returns the first error, if any.
    ///
    /// # Errors
    /// Returns the first teardown error encountered.
    async fn teardown_all(&self) -> Result<(), Error>;
}

/// Per-workspace tracked runner state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceRecord {
    /// Concrete ChronoVM sandbox id for the warm monorepo.
    pub sandbox_id: String,
    /// Lockfile hash the warm cache was keyed against.
    pub lockfile_hash: String,
    /// Whether the workspace is currently frozen at `$0/hr`.
    pub sleeping: bool,
    /// Logical names of CoW fanout branches spawned from this workspace.
    pub branches: Vec<String>,
}

/// Shared, `Arc`-able state for [`ChronoVmTurboRunner`].
#[derive(Debug)]
struct RunnerState {
    engine: ChronoVmEngine,
    workspaces: RwLock<HashMap<String, WorkspaceRecord>>,
}

/// Concrete Turborepo warm-cache runner backed by ChronoVM CoW forks.
#[derive(Debug, Clone)]
pub struct ChronoVmTurboRunner {
    state: Arc<RunnerState>,
}

impl ChronoVmTurboRunner {
    /// Build from engine.
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self {
            state: Arc::new(RunnerState {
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

    /// Number of tracked workspaces.
    #[must_use]
    pub async fn tracked_workspace_count(&self) -> usize {
        self.state.workspaces.read().await.len()
    }

    /// Look up a tracked workspace record.
    #[must_use]
    pub async fn get_workspace(&self, workspace_id: &str) -> Option<WorkspaceRecord> {
        self.state.workspaces.read().await.get(workspace_id).cloned()
    }

    async fn require_workspace(&self, workspace_id: &str) -> Result<WorkspaceRecord, Error> {
        self.state
            .workspaces
            .read()
            .await
            .get(workspace_id)
            .cloned()
            .ok_or_else(|| Error::State(format!("unknown workspace {workspace_id}")))
    }

    async fn track_workspace(&self, workspace_id: &str, record: WorkspaceRecord) {
        self.state
            .workspaces
            .write()
            .await
            .insert(workspace_id.to_string(), record);
    }
}

#[async_trait]
impl TurboRunner for ChronoVmTurboRunner {
    async fn prepare_monorepo(&self, req: &PrepareMonorepoRequest) -> Result<TurboCacheSnapshot, Error> {
        req.validate()?;
        let sizing = req.sizing.clamped();
        let sandbox_id = self
            .state
            .engine
            .create_registered_sandbox(
                &req.workspace_id,
                &req.template,
                sizing.vcpus,
                sizing.mem_mib,
            )
            .await?;
        tracing::info!(
            "prepared Turborepo warm workspace {} on {sandbox_id}",
            req.workspace_id
        );
        self.track_workspace(
            &req.workspace_id,
            WorkspaceRecord {
                sandbox_id,
                lockfile_hash: req.lockfile_hash.clone(),
                sleeping: false,
                branches: Vec::new(),
            },
        )
        .await;
        Ok(TurboCacheSnapshot::new(
            req.workspace_id.clone(),
            String::new(),
            req.lockfile_hash.clone(),
        ))
    }

    async fn put_workspace_file(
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
        let rec = self.require_workspace(workspace_id).await?;
        self.state
            .engine
            .write_file_bytes(&rec.sandbox_id, guest_path, bytes, None)
            .await
    }

    async fn get_workspace_file(&self, workspace_id: &str, guest_path: &str) -> Result<Vec<u8>, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if guest_path.trim().is_empty() {
            return Err(Error::Invalid("guest_path must not be empty".to_string()));
        }
        let rec = self.require_workspace(workspace_id).await?;
        self.state.engine.read_file_bytes(&rec.sandbox_id, guest_path, None).await
    }

    async fn run_turbo_task(
        &self,
        workspace_id: &str,
        spec: &TurboTaskSpec,
    ) -> Result<TurboTaskOutcome, Error> {
        spec.validate()?;
        let rec = self.require_workspace(workspace_id).await?;
        if rec.sleeping {
            return Err(Error::State(format!(
                "workspace {workspace_id} is frozen; call wake_warm_cache first"
            )));
        }
        let wrapped = spec.to_wrapped_command()?;
        let started = Instant::now();
        let out = self
            .state
            .engine
            .exec_in(&rec.sandbox_id, &wrapped, None, spec.timeout_secs)
            .await?;
        let duration_ms = started.elapsed().as_millis() as u64;
        Ok(TurboTaskOutcome {
            package_filter: spec.package_filter.clone(),
            task_name: spec.task_name.clone(),
            sandbox_id: rec.sandbox_id,
            exit_code: out.exit_code,
            stdout: out.stdout,
            stderr: out.stderr,
            duration_ms,
        })
    }

    async fn snapshot_warm_cache(&self, workspace_id: &str) -> Result<TurboCacheSnapshot, Error> {
        let rec = self.require_workspace(workspace_id).await?;
        let ckpt_id = self.state.engine.checkpoint_sandbox(&rec.sandbox_id).await?;
        tracing::debug!("snapshotted workspace {workspace_id} as {ckpt_id}");
        Ok(TurboCacheSnapshot::new(
            workspace_id.to_string(),
            ckpt_id,
            rec.lockfile_hash.clone(),
        ))
    }

    async fn fanout_tasks_cow(
        &self,
        snapshot: &TurboCacheSnapshot,
        tasks: &[TurboTaskSpec],
        sizing: &TurboSizing,
    ) -> Result<TurboFanoutReport, Error> {
        snapshot.validate()?;
        if tasks.is_empty() {
            return Err(Error::Invalid("tasks must not be empty".to_string()));
        }
        let sizing = sizing.clamped();
        let mut outcomes: Vec<TurboTaskOutcome> = Vec::with_capacity(tasks.len());
        let mut first_err: Option<Error> = None;

        for (idx, spec) in tasks.iter().enumerate() {
            spec.validate()?;
            let branch_name = format!("{}-fanout-{idx}", snapshot.workspace_id);

            // Isolated engine clone so parallel branches never fight over
            // registry locks; shares config + HTTP pool with the parent.
            let branch_engine = self.state.engine.clone_for_parallel();
            let sandbox_id = branch_engine
                .fork_registered_sandbox(
                    &snapshot.checkpoint_id,
                    &branch_name,
                    sizing.vcpus,
                    sizing.mem_mib,
                )
                .await;
            let sandbox_id = match sandbox_id {
                Ok(id) => id,
                Err(e) => {
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                    continue;
                }
            };

            // IMPORTANT: register the forked sandbox on the PARENT engine so
            // subsequent exec/read/destroy calls resolve it cleanly.
            self.state.engine.register_sandbox(&branch_name, sandbox_id.clone()).await;

            let wrapped = spec.to_wrapped_command()?;
            let started = Instant::now();
            let run = self
                .state
                .engine
                .exec_in(&sandbox_id, &wrapped, None, spec.timeout_secs)
                .await;
            let duration_ms = started.elapsed().as_millis() as u64;
            match run {
                Ok(out) => outcomes.push(TurboTaskOutcome {
                    package_filter: spec.package_filter.clone(),
                    task_name: spec.task_name.clone(),
                    sandbox_id: sandbox_id.clone(),
                    exit_code: out.exit_code,
                    stdout: out.stdout,
                    stderr: out.stderr,
                    duration_ms,
                }),
                Err(e) => {
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
            }

            // Track the branch under its parent workspace for teardown.
            if let Some(rec) = self.state.workspaces.write().await.get_mut(&snapshot.workspace_id) {
                rec.branches.push(branch_name);
            }
        }

        if outcomes.is_empty() {
            if let Some(e) = first_err {
                return Err(e);
            }
        }

        Ok(TurboFanoutReport::from_outcomes(
            snapshot.checkpoint_id.clone(),
            outcomes,
        ))
    }

    async fn freeze_warm_cache(&self, workspace_id: &str) -> Result<(), Error> {
        let rec = self.require_workspace(workspace_id).await?;
        self.state.engine.sleep_sandbox(&rec.sandbox_id).await?;
        if let Some(w) = self.state.workspaces.write().await.get_mut(workspace_id) {
            w.sleeping = true;
        }
        tracing::debug!("froze warm workspace {workspace_id} at $0/hr");
        Ok(())
    }

    async fn wake_warm_cache(&self, workspace_id: &str) -> Result<(), Error> {
        let rec = self.require_workspace(workspace_id).await?;
        self.state.engine.wake_sandbox(&rec.sandbox_id).await?;
        if let Some(w) = self.state.workspaces.write().await.get_mut(workspace_id) {
            w.sleeping = false;
        }
        tracing::debug!("woke warm workspace {workspace_id}");
        Ok(())
    }

    async fn teardown_workspace(&self, workspace_id: &str) -> Result<(), Error> {
        let branches = self
            .state
            .workspaces
            .write()
            .await
            .remove(workspace_id)
            .map(|r| r.branches)
            .unwrap_or_default();

        // Idempotent: unknown/unregistered names are skipped without an HTTP
        // call; registered sandboxes get DELETE (404 also tolerated).
        self.state
            .engine
            .destroy_registered_sandbox(workspace_id)
            .await?;

        for branch in branches {
            self.state.engine.destroy_registered_sandbox(&branch).await?;
        }

        tracing::debug!("tore down warm workspace {workspace_id}");
        Ok(())
    }

    async fn teardown_all(&self) -> Result<(), Error> {
        let names = {
            let map = self.state.workspaces.read().await;
            map.keys().cloned().collect::<Vec<String>>()
        };
        let mut first_err: Option<Error> = None;
        for name in names {
            if let Err(e) = self.teardown_workspace(&name).await {
                tracing::warn!("failed to tear down {name}: {e}");
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
        }
        // Also sweep anything the engine tracks directly (e.g. branch sandboxes).
        if let Err(e) = self.state.engine.destroy_all_sandboxes().await {
            if first_err.is_none() {
                first_err = Some(e);
            }
        }
        self.state.workspaces.write().await.clear();
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}