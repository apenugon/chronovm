//! mise toolchain & task orchestration abstractions and the ChronoVM runner backend.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use crate::client::{
    build_env_and_cwd_command, build_mise_run_command, encode_base64, MAX_FANOUT_WIDTH,
    DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
};
use crate::engine::ChronoVmEngine;
use crate::error::Error;

/// Why a mise toolchain & task environment runs inside a ChronoVM microVM
/// rather than a local shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MiseEnvReason {
    /// Tasks are speculative and should be branchable via CoW fanout.
    ParallelCoWFanout,
    /// Warm polyglot toolchains need native binaries and full Linux syscalls.
    NativeToolchainRequired,
    /// Untrusted `mise.toml` task definitions must be hardware-isolated.
    UntrustedTaskDefinitions,
    /// Warm toolchains should cost nothing between runs.
    IdleCostFreeze,
    /// Explicit operator override.
    ExplicitPolicyOverride,
}

impl MiseEnvReason {
    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ParallelCoWFanout => "parallel_cow_fanout",
            Self::NativeToolchainRequired => "native_toolchain_required",
            Self::UntrustedTaskDefinitions => "untrusted_task_definitions",
            Self::IdleCostFreeze => "idle_cost_freeze",
            Self::ExplicitPolicyOverride => "explicit_policy_override",
        }
    }
}

/// Specification of a mise toolchain microVM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MiseToolchainSpec {
    /// Logical environment id (mise-side handle).
    pub env_id: String,
    /// Absolute working directory inside the microVM.
    pub workdir: String,
    /// Sandbox template id.
    pub template: String,
    /// vCPU count.
    pub vcpus: u32,
    /// Memory (MiB).
    pub mem_mib: u32,
    /// Tool pins rendered into `mise.toml` as `(tool, version)` pairs,
    /// e.g. `("node", "22")`, `("python", "3.12")`.
    pub tools: Vec<(String, String)>,
    /// POSIX environment variables applied to every `mise run` task.
    pub env_vars: Vec<(String, String)>,
}

impl MiseToolchainSpec {
    /// Build a spec with defaults from an env id and workdir.
    #[must_use]
    pub fn new(env_id: impl Into<String>, workdir: impl Into<String>) -> Self {
        Self {
            env_id: env_id.into(),
            workdir: workdir.into(),
            template: DEFAULT_TEMPLATE.to_string(),
            vcpus: DEFAULT_VCPUS,
            mem_mib: DEFAULT_MEM_MIB,
            tools: Vec::new(),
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
        self.mem_mib = mem_mib;
        self
    }

    /// Attach a tool pin.
    #[must_use]
    pub fn with_tool(mut self, tool: impl Into<String>, version: impl Into<String>) -> Self {
        self.tools.push((tool.into(), version.into()));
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
        if self.env_id.trim().is_empty() {
            return Err(Error::Invalid("env_id must not be empty".to_string()));
        }
        if !self.workdir.trim().starts_with('/') {
            return Err(Error::Invalid(
                "workdir must be an absolute path".to_string(),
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
        for (tool, _) in &self.tools {
            if tool.trim().is_empty() {
                return Err(Error::Invalid("tool names must not be empty".to_string()));
            }
        }
        for (k, _) in &self.env_vars {
            if k.trim().is_empty() {
                return Err(Error::Invalid("env var keys must not be empty".to_string()));
            }
        }
        Ok(())
    }

    /// Render a `mise.toml` snippet pinning every configured tool plus a
    /// `[tasks]` table placeholder.
    ///
    /// Output shape (TOML):
    ///
    /// ```toml
    /// [tools]
    /// node = "22"
    /// python = "3.12"
    /// ```
    #[must_use]
    pub fn render_mise_toml(&self) -> String {
        let mut out = String::from("# managed by mise-chronovm-runner\n[tools]\n");
        for (tool, version) in &self.tools {
            out.push_str(&format!(
                "{} = {}\n",
                crate::client::shell_quote(tool),
                crate::client::shell_quote(version)
            ));
        }
        out.push_str("\n[tasks]\n");
        out
    }

    /// Guest path of the rendered `mise.toml` inside the microVM.
    #[must_use]
    pub fn mise_toml_path(&self) -> String {
        let dir = self.workdir.trim_end_matches('/');
        format!("{dir}/mise.toml")
    }
}

/// One `mise run <task>` invocation executed inside a toolchain environment.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MiseTaskSpec {
    /// mise task name (as declared in `[tasks]`).
    pub task_name: String,
    /// Arguments forwarded to `mise run <task> -- <args...>`.
    pub args: Vec<String>,
    /// Optional working directory (defaults to the toolchain workdir).
    pub cwd: Option<String>,
    /// POSIX environment variables for this task only.
    pub env: Vec<(String, String)>,
    /// Optional wall-clock timeout in seconds.
    pub timeout_secs: Option<u64>,
}

impl MiseTaskSpec {
    /// Build a minimal task spec.
    #[must_use]
    pub fn new(task_name: impl Into<String>) -> Self {
        Self {
            task_name: task_name.into(),
            args: Vec::new(),
            cwd: None,
            env: Vec::new(),
            timeout_secs: None,
        }
    }

    /// Forward positional args to the task.
    #[must_use]
    pub fn with_args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args = args.into_iter().map(Into::into).collect();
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

    /// Validate task fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.task_name.trim().is_empty() {
            return Err(Error::Invalid("task_name must not be empty".to_string()));
        }
        for a in &self.args {
            if a.trim().is_empty() {
                return Err(Error::Invalid("task args must not be empty".to_string()));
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

    /// Render the `mise run <task> [args...]` CLI invocation.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when the task name is empty.
    pub fn rendered_command(&self) -> Result<String, Error> {
        build_mise_run_command(&self.task_name, &self.args)
    }
}

/// Result of one `mise run` task execution.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MiseTaskOutcome {
    /// mise task name.
    pub task_name: String,
    /// Logical toolchain environment id.
    pub env_id: String,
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

impl MiseTaskOutcome {
    /// True when the task exited successfully.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

/// Aggregated report of an N-way parallel CoW task fanout.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MiseFanoutReport {
    /// Merkle CoW checkpoint id every branch was forked from.
    pub checkpoint_id: String,
    /// Per-branch task outcomes (sorted by branch order).
    pub outcomes: Vec<MiseTaskOutcome>,
    /// Count of tasks with exit code 0.
    pub passed: usize,
    /// Count of tasks with non-zero exit code.
    pub failed: usize,
}

impl MiseFanoutReport {
    /// True when every branch task passed.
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

/// Handle for one open mise toolchain environment.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MiseToolchain {
    /// Logical environment id.
    pub env_id: String,
    /// Concrete ChronoVM sandbox id.
    pub sandbox_id: String,
    /// Template the environment was created from.
    pub template: String,
    /// Working directory inside the microVM.
    pub workdir: String,
    /// vCPU count the environment was created with.
    pub vcpus: u32,
    /// Memory (MiB) the environment was created with.
    pub mem_mib: u32,
    /// Tool pins rendered into `mise.toml`.
    pub tools: Vec<(String, String)>,
    /// POSIX environment variables from the spec, applied to every task.
    pub env_vars: Vec<(String, String)>,
    /// Guest path of the synced `mise.toml`.
    pub mise_toml_path: String,
    /// Whether the toolchain is currently frozen at `$0/hr`.
    pub frozen: bool,
}

impl MiseToolchain {
    /// True when the toolchain is live and ready for exec or snapshot.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        !self.frozen
    }

    /// Toolchain-level env pairs borrowed for shell rendering.
    #[must_use]
    pub fn env_pairs(&self) -> Vec<(&str, &str)> {
        self.env_vars
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect()
    }
}

/// The mise toolchain & task orchestration runner backend.
#[async_trait]
pub trait MiseKvmRunner: Send + Sync {
    /// Stable identifier for this runner implementation.
    fn runner_name(&self) -> &'static str;

    /// Provision an isolated KVM microVM toolchain for a mise project.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn provision_toolchain(&self, spec: &MiseToolchainSpec)
        -> Result<MiseToolchain, Error>;

    /// Sync (write) the rendered `mise.toml` into the toolchain.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn sync_mise_toml(&self, env_id: &str, spec: &MiseToolchainSpec) -> Result<(), Error>;

    /// Read a workspace file back out (base64 transport).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn read_workspace_file(&self, env_id: &str, guest_path: &str) -> Result<Vec<u8>, Error>;

    /// Run one `mise run <task>` honoring cwd and POSIX `export` env.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn run_mise_task(&self, env_id: &str, task: &MiseTaskSpec)
        -> Result<MiseTaskOutcome, Error>;

    /// Snapshot the warm toolchain (Merkle CoW checkpoint).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn snapshot_toolchain(
        &self,
        env_id: &str,
        cache_key: &str,
    ) -> Result<MiseToolchainSnapshot, Error>;

    /// Fan out N-way parallel CoW task execution from a snapshot using
    /// isolated engine clones, registering each branch on the parent engine
    /// AND the parent domain tracker map.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when the fanout width exceeds
    /// [`MAX_FANOUT_WIDTH`] or no branch can be forked.
    async fn fanout_tasks_cow(
        &self,
        env_id: &str,
        snap: &MiseToolchainSnapshot,
        tasks: &[MiseTaskSpec],
    ) -> Result<MiseFanoutReport, Error>;

    /// Freeze an idle toolchain at `$0/hr`.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn freeze_toolchain(&self, env_id: &str) -> Result<(), Error>;

    /// Wake a frozen toolchain.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn wake_toolchain(&self, env_id: &str) -> Result<(), Error>;

    /// Destroy a toolchain idempotently.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn destroy_toolchain(&self, env_id: &str) -> Result<(), Error>;

    /// Destroy all tracked toolchains; returns the first error, if any.
    ///
    /// # Errors
    /// Returns the first destroy error encountered.
    async fn destroy_all(&self) -> Result<(), Error>;
}

/// A Merkle CoW snapshot captured from a warm toolchain.
///
/// `cache_key` is a deterministic content key that lets orchestrators
/// deduplicate identical snapshots and hit warm CoW forks.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MiseToolchainSnapshot {
    /// Logical toolchain environment id the snapshot was captured from.
    pub env_id: String,
    /// ChronoVM Merkle CoW checkpoint id.
    pub checkpoint_id: String,
    /// Deterministic content/cache key for deduplication.
    pub cache_key: String,
}

impl MiseToolchainSnapshot {
    /// Build a snapshot record.
    #[must_use]
    pub fn new(
        env_id: impl Into<String>,
        checkpoint_id: impl Into<String>,
        cache_key: impl Into<String>,
    ) -> Self {
        Self {
            env_id: env_id.into(),
            checkpoint_id: checkpoint_id.into(),
            cache_key: cache_key.into(),
        }
    }

    /// Validate snapshot fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.env_id.trim().is_empty() {
            return Err(Error::Invalid("env_id must not be empty".to_string()));
        }
        if self.checkpoint_id.trim().is_empty() {
            return Err(Error::Invalid(
                "checkpoint_id must not be empty".to_string(),
            ));
        }
        if self.cache_key.trim().is_empty() {
            return Err(Error::Invalid(
                "cache_key must not be empty".to_string(),
            ));
        }
        Ok(())
    }
}

/// Shared, `Arc`-able state for [`ChronoVmMiseRunner`].
#[derive(Debug)]
struct RunnerState {
    engine: ChronoVmEngine,
    toolchains: RwLock<HashMap<String, MiseToolchain>>,
    snapshots: RwLock<HashMap<String, MiseToolchainSnapshot>>,
}

/// Concrete mise toolchain & task runner backed by ChronoVM.
#[derive(Debug, Clone)]
pub struct ChronoVmMiseRunner {
    state: Arc<RunnerState>,
}

impl ChronoVmMiseRunner {
    /// Build from engine.
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self {
            state: Arc::new(RunnerState {
                engine,
                toolchains: RwLock::new(HashMap::new()),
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

    /// Track a toolchain.
    async fn track_toolchain(&self, tc: &MiseToolchain) {
        self.state
            .toolchains
            .write()
            .await
            .insert(tc.env_id.clone(), tc.clone());
    }

    /// Retrieve a tracked toolchain.
    #[must_use]
    pub async fn get_toolchain(&self, env_id: &str) -> Option<MiseToolchain> {
        self.state.toolchains.read().await.get(env_id).cloned()
    }

    /// Number of tracked toolchains.
    #[must_use]
    pub async fn tracked_toolchain_count(&self) -> usize {
        self.state.toolchains.read().await.len()
    }

    /// Store a snapshot in the domain tracker.
    pub async fn track_snapshot(&self, snap: &MiseToolchainSnapshot) {
        self.state
            .snapshots
            .write()
            .await
            .insert(snap.cache_key.clone(), snap.clone());
    }

    /// Retrieve a tracked snapshot by cache key.
    #[must_use]
    pub async fn get_snapshot(&self, cache_key: &str) -> Option<MiseToolchainSnapshot> {
        self.state.snapshots.read().await.get(cache_key).cloned()
    }

    /// Number of tracked snapshots.
    #[must_use]
    pub async fn tracked_snapshot_count(&self) -> usize {
        self.state.snapshots.read().await.len()
    }

    /// Look up a tracked toolchain or fail with a state error.
    async fn require_toolchain(&self, env_id: &str) -> Result<MiseToolchain, Error> {
        self.get_toolchain(env_id).await.ok_or_else(|| {
            Error::State(format!(
                "unknown toolchain {} (create it with provision_toolchain first)",
                env_id
            ))
        })
    }

    /// Mutate a tracked toolchain's frozen flag.
    async fn set_frozen(&self, env_id: &str, frozen: bool) {
        if let Some(tc) = self.state.toolchains.write().await.get_mut(env_id) {
            tc.frozen = frozen;
        }
    }

    /// Resolve the sandbox id backing a toolchain or logical name.
    async fn resolve_sandbox(&self, env_id: &str) -> Result<String, Error> {
        let tc = self.get_toolchain(env_id).await;
        match tc {
            Some(tc) => Ok(tc.sandbox_id),
            None => {
                let resolved = self.state.engine.resolve_sandbox_id(env_id).await;
                if resolved == env_id {
                    Err(Error::State(format!(
                        "unknown toolchain {} (create it with provision_toolchain first)",
                        env_id
                    )))
                } else {
                    Ok(resolved)
                }
            }
        }
    }

    /// Merge toolchain-level and task-level env; task wins.
    fn merge_env(env_level: &[(String, String)], task: &MiseTaskSpec) -> Vec<(String, String)> {
        let mut merged = env_level.to_vec();
        merged.extend(task.env.iter().cloned());
        merged
    }

    /// Render and exec a prepared task against a sandbox.
    async fn exec_task_in_sandbox(
        engine: &ChronoVmEngine,
        sandbox_id: &str,
        env_id: &str,
        task: &MiseTaskSpec,
        merged_env: &[(String, String)],
        default_workdir: &str,
    ) -> Result<MiseTaskOutcome, Error> {
        let env_pairs: Vec<(&str, &str)> = merged_env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();

        let mise_cmd = task.rendered_command()?;

        // Default cwd to the toolchain workdir when unset.
        let default_cwd = default_workdir.trim();
        let cwd = task
            .cwd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| (!default_cwd.is_empty()).then_some(default_cwd));
        let cwd = cwd.filter(|s| !s.is_empty());
        let prepared = build_env_and_cwd_command(&mise_cmd, cwd, &env_pairs);

        let started = Instant::now();
        let out = engine
            .exec_in(sandbox_id, &prepared, None, task.timeout_secs)
            .await?;
        Ok(MiseTaskOutcome {
            task_name: task.task_name.clone(),
            env_id: env_id.to_string(),
            sandbox_id: sandbox_id.to_string(),
            exit_code: out.exit_code,
            stdout: out.stdout,
            stderr: out.stderr,
            duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        })
    }
}

#[async_trait]
impl MiseKvmRunner for ChronoVmMiseRunner {
    fn runner_name(&self) -> &'static str {
        "chronovm-mise-runner"
    }

    async fn provision_toolchain(
        &self,
        spec: &MiseToolchainSpec,
    ) -> Result<MiseToolchain, Error> {
        spec.validate()?;
        let sandbox_id = self
            .state
            .engine
            .create_registered_sandbox(
                &spec.env_id,
                &spec.template,
                spec.vcpus,
                spec.mem_mib,
            )
            .await?;
        let tc = MiseToolchain {
            env_id: spec.env_id.clone(),
            sandbox_id,
            template: spec.template.clone(),
            workdir: spec.workdir.clone(),
            vcpus: spec.vcpus,
            mem_mib: spec.mem_mib,
            tools: spec.tools.clone(),
            env_vars: spec.env_vars.clone(),
            mise_toml_path: spec.mise_toml_path(),
            frozen: false,
        };
        self.track_toolchain(&tc).await;
        tracing::info!(
            "provisioned mise toolchain {} on {}",
            tc.env_id,
            tc.sandbox_id
        );
        Ok(tc)
    }

    async fn sync_mise_toml(&self, env_id: &str, spec: &MiseToolchainSpec) -> Result<(), Error> {
        if env_id.trim().is_empty() {
            return Err(Error::Invalid("env_id must not be empty".to_string()));
        }
        spec.validate()?;
        let sandbox_id = self.resolve_sandbox(env_id).await?;
        let content = spec.render_mise_toml().into_bytes();
        self.state
            .engine
            .write_file_bytes(&sandbox_id, &spec.mise_toml_path(), &content, None)
            .await?;
        // Keep the tracked toolchain in sync.
        if let Some(tc) = self.state.toolchains.write().await.get_mut(env_id) {
            tc.tools = spec.tools.clone();
            tc.env_vars = spec.env_vars.clone();
            tc.mise_toml_path = spec.mise_toml_path();
        }
        tracing::debug!("synced mise.toml into toolchain {env_id}");
        Ok(())
    }

    async fn read_workspace_file(&self, env_id: &str, guest_path: &str) -> Result<Vec<u8>, Error> {
        if env_id.trim().is_empty() {
            return Err(Error::Invalid("env_id must not be empty".to_string()));
        }
        if guest_path.trim().is_empty() {
            return Err(Error::Invalid("guest_path must not be empty".to_string()));
        }
        let sandbox_id = self.resolve_sandbox(env_id).await?;
        self.state
            .engine
            .read_file_bytes(&sandbox_id, guest_path, None)
            .await
    }

    async fn run_mise_task(
        &self,
        env_id: &str,
        task: &MiseTaskSpec,
    ) -> Result<MiseTaskOutcome, Error> {
        if env_id.trim().is_empty() {
            return Err(Error::Invalid("env_id must not be empty".to_string()));
        }
        task.validate()?;
        let tc = self.require_toolchain(env_id).await?;

        let merged = Self::merge_env(&tc.env_vars, task);
        Self::exec_task_in_sandbox(
            &self.state.engine,
            &tc.sandbox_id,
            env_id,
            task,
            &merged,
            &tc.workdir,
        )
        .await
    }

    async fn snapshot_toolchain(
        &self,
        env_id: &str,
        cache_key: &str,
    ) -> Result<MiseToolchainSnapshot, Error> {
        if env_id.trim().is_empty() {
            return Err(Error::Invalid("env_id must not be empty".to_string()));
        }
        if cache_key.trim().is_empty() {
            return Err(Error::Invalid(
                "cache_key must not be empty".to_string(),
            ));
        }
        // Deterministic snapshot content key: toolchain identity + the
        // caller-supplied cache key. Callers with identical inputs dedup on
        // the same key.
        let full_cache_key = format!("mise:{env_id}:{cache_key}");
        let sandbox_id = self.resolve_sandbox(env_id).await?;
        let checkpoint_id = self.state.engine.checkpoint_sandbox(&sandbox_id).await?;
        let snap = MiseToolchainSnapshot::new(env_id, checkpoint_id.clone(), full_cache_key);
        snap.validate()?;
        self.track_snapshot(&snap).await;
        tracing::debug!(
            "snapshotted toolchain {env_id} as {checkpoint_id} (cache_key {})",
            snap.cache_key
        );
        Ok(snap)
    }

    async fn fanout_tasks_cow(
        &self,
        env_id: &str,
        snap: &MiseToolchainSnapshot,
        tasks: &[MiseTaskSpec],
    ) -> Result<MiseFanoutReport, Error> {
        if env_id.trim().is_empty() {
            return Err(Error::Invalid("env_id must not be empty".to_string()));
        }
        snap.validate()?;
        if tasks.is_empty() {
            return Err(Error::Invalid(
                "fanout tasks must not be empty".to_string(),
            ));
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

        // Ensure the parent toolchain exists; branches are registered on
        // the PARENT engine AND tracked in the parent domain map so later
        // exec/read/destroy calls on forked branches resolve cleanly.
        let parent = self.require_toolchain(env_id).await?;
        if snap.env_id != env_id {
            return Err(Error::Invalid(format!(
                "snapshot belongs to toolchain {} but fanout targets {}",
                snap.env_id, env_id
            )));
        }

        let mut outcomes = Vec::with_capacity(tasks.len());
        let mut first_err: Option<Error> = None;

        for (branch_idx, task) in tasks.iter().enumerate() {
            let branch_id = format!("{env_id}-fanout-{branch_idx}");
            let engine = self.state.engine.clone_for_parallel();
            let sandbox_id = engine
                .fork_registered_sandbox(
                    &snap.checkpoint_id,
                    &branch_id,
                    parent.vcpus,
                    parent.mem_mib,
                )
                .await;
            match sandbox_id {
                Ok(id) => {
                    // Register the forked branch on BOTH the parent engine
                    // registry and the parent domain tracker map.
                    self.state
                        .engine
                        .register_sandbox(&branch_id, id.clone())
                        .await;
                    let branch_tc = MiseToolchain {
                        env_id: branch_id.clone(),
                        sandbox_id: id.clone(),
                        template: parent.template.clone(),
                        workdir: parent.workdir.clone(),
                        vcpus: parent.vcpus,
                        mem_mib: parent.mem_mib,
                        tools: parent.tools.clone(),
                        env_vars: parent.env_vars.clone(),
                        mise_toml_path: parent.mise_toml_path.clone(),
                        frozen: false,
                    };
                    self.track_toolchain(&branch_tc).await;

                    let merged = Self::merge_env(&branch_tc.env_vars, task);
                    let task_result = Self::exec_task_in_sandbox(
                        &self.state.engine,
                        &id,
                        env_id,
                        task,
                        &merged,
                        &branch_tc.workdir,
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

        let mut report = MiseFanoutReport {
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

    async fn freeze_toolchain(&self, env_id: &str) -> Result<(), Error> {
        let sandbox_id = self.resolve_sandbox(env_id).await?;
        self.state.engine.sleep_sandbox(&sandbox_id).await?;
        self.set_frozen(env_id, true).await;
        tracing::debug!("froze toolchain {env_id} at $0/hr");
        Ok(())
    }

    async fn wake_toolchain(&self, env_id: &str) -> Result<(), Error> {
        let sandbox_id = self.resolve_sandbox(env_id).await?;
        self.state.engine.wake_sandbox(&sandbox_id).await?;
        self.set_frozen(env_id, false).await;
        tracing::debug!("woke toolchain {env_id}");
        Ok(())
    }

    async fn destroy_toolchain(&self, env_id: &str) -> Result<(), Error> {
        self.state
            .engine
            .destroy_registered_sandbox(env_id)
            .await?;
        self.state.toolchains.write().await.remove(env_id);
        tracing::debug!("destroyed toolchain {env_id}");
        Ok(())
    }

    async fn destroy_all(&self) -> Result<(), Error> {
        self.state.engine.destroy_all_sandboxes().await?;
        self.state.toolchains.write().await.clear();
        self.state.snapshots.write().await.clear();
        Ok(())
    }
}

/// Derive a deterministic content cache key for a set of imported file
/// payloads (path + bytes). Handy for CoW dedup: identical inputs produce the
/// same key and can reuse a warm snapshot.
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

/// Default mise workdir inside the microVM.
pub const DEFAULT_MISE_WORKDIR: &str = "/workspace";