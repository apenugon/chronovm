//! Windmill script & AI-agent flow abstractions and the ChronoVM worker backend.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use crate::client::{
    build_env_and_cwd_command, encode_base64, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
    MAX_FANOUT_WIDTH,
};
use crate::engine::ChronoVmEngine;
use crate::error::Error;

/// Windmill script language the job runs in.
///
/// Mirrors the Windmill sandbox languages; each variant renders the POSIX
/// invocation prefix Windmill itself uses for that language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindmillScriptLanguage {
    /// Python 3 script.
    Python,
    /// Bash script.
    Bash,
    /// TypeScript script (run with the guest `deno`/`node` runtime).
    TypeScript,
    /// Rust program.
    Rust,
    /// Go program.
    Go,
}

impl WindmillScriptLanguage {
    /// Stable lowercase identifier as used by Windmill.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Python => "python",
            Self::Bash => "bash",
            Self::TypeScript => "typescript",
            Self::Rust => "rust",
            Self::Go => "go",
        }
    }

    /// POSIX shell invocation prefix for a script body.
    ///
    /// For `Bash` the body is fed to `sh` directly (no interpreter prefix);
    /// for the rest it becomes `<interp> <script-path>`. An empty path means
    /// the script is passed inline (e.g. `python3 -c`).
    #[must_use]
    pub fn interpreter_prefix(self, script_path: &str) -> String {
        let path = script_path.trim();
        match self {
            Self::Bash if path.is_empty() => "sh -c".to_string(),
            Self::Bash => format!("sh {path}"),
            Self::Python if path.is_empty() => "python3 -c".to_string(),
            Self::Python => format!("python3 {path}"),
            Self::TypeScript if path.is_empty() => "deno eval".to_string(),
            Self::TypeScript => format!("deno run {path}"),
            Self::Rust if path.is_empty() => "rustup script -".to_string(),
            Self::Rust => format!("rustup script {path}"),
            Self::Go if path.is_empty() => "go run -".to_string(),
            Self::Go => format!("go run {path}"),
        }
    }
}

impl std::fmt::Display for WindmillScriptLanguage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Why a Windmill script or AI-agent flow step runs inside a ChronoVM microVM
/// rather than a local shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindmillWorkerReason {
    /// Flow steps are speculative and should be branchable via CoW fanout.
    ParallelCoWFanout,
    /// Script jobs need native toolchains and full Linux syscalls.
    NativeToolchainRequired,
    /// Untrusted Windmill script code must be hardware-isolated.
    UntrustedScript,
    /// Idle workers should cost nothing until resumed.
    IdleCostFreeze,
    /// Explicit operator override.
    ExplicitPolicyOverride,
}

impl WindmillWorkerReason {
    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ParallelCoWFanout => "parallel_cow_fanout",
            Self::NativeToolchainRequired => "native_toolchain_required",
            Self::UntrustedScript => "untrusted_script",
            Self::IdleCostFreeze => "idle_cost_freeze",
            Self::ExplicitPolicyOverride => "explicit_policy_override",
        }
    }
}

/// Specification of one Windmill KVM worker microVM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WindmillWorkerSpec {
    /// Logical worker id (Windmill-side handle).
    pub worker_id: String,
    /// Sandbox template id.
    pub base_template: String,
    /// Absolute working directory inside the microVM.
    pub workdir: String,
    /// vCPU count.
    pub vcpus: u32,
    /// Memory (MiB).
    pub mem_mib: u32,
    /// POSIX environment variables applied to every job.
    pub env_vars: Vec<(String, String)>,
    /// Why the worker is hosted remotely.
    pub reason: WindmillWorkerReason,
}

impl WindmillWorkerSpec {
    /// Build a spec with defaults from a worker id and workdir.
    #[must_use]
    pub fn new(worker_id: impl Into<String>, workdir: impl Into<String>) -> Self {
        Self {
            worker_id: worker_id.into(),
            base_template: DEFAULT_TEMPLATE.to_string(),
            workdir: workdir.into(),
            vcpus: DEFAULT_VCPUS,
            mem_mib: DEFAULT_MEM_MIB,
            env_vars: Vec::new(),
            reason: WindmillWorkerReason::UntrustedScript,
        }
    }

    /// Attach a base sandbox template.
    #[must_use]
    pub fn with_base_template(mut self, template: impl Into<String>) -> Self {
        self.base_template = template.into();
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
        self.env_vars.push((key.into(), value.into()));
        self
    }

    /// Attach the hosting reason.
    #[must_use]
    pub fn with_reason(mut self, reason: WindmillWorkerReason) -> Self {
        self.reason = reason;
        self
    }

    /// Validate spec fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.worker_id.trim().is_empty() {
            return Err(Error::Invalid("worker_id must not be empty".to_string()));
        }
        if !self.workdir.trim().starts_with('/') {
            return Err(Error::Invalid(
                "workdir must be an absolute path".to_string(),
            ));
        }
        if self.base_template.trim().is_empty() {
            return Err(Error::Invalid("base_template must not be empty".to_string()));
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
}

/// Specification of one Windmill job to run inside a worker.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WindmillJobSpec {
    /// Logical job id.
    pub job_id: String,
    /// Windmill workspace the job belongs to.
    pub workspace: String,
    /// Script language.
    pub language: WindmillScriptLanguage,
    /// Shell command to run (invoked through the language interpreter).
    pub command: String,
    /// Optional working directory (defaults to the worker workdir).
    pub cwd: Option<String>,
    /// POSIX environment variables for this job only.
    pub env: Vec<(String, String)>,
    /// vCPU count requested for the job.
    pub vcpus: u32,
    /// Memory (MiB) requested for the job.
    pub mem_mib: u32,
    /// Wall-clock timeout in seconds.
    pub timeout_secs: u64,
}

impl WindmillJobSpec {
    /// Build a job spec with defaults from a job id, language, and command.
    ///
    /// Defaults: workspace `main`, worker-default sizing (2 vCPU / 2048 MiB),
    /// 300 s wall-clock timeout, no cwd or env.
    #[must_use]
    pub fn new(
        job_id: impl Into<String>,
        language: WindmillScriptLanguage,
        command: impl Into<String>,
    ) -> Self {
        Self {
            job_id: job_id.into(),
            workspace: "main".to_string(),
            language,
            command: command.into(),
            cwd: None,
            env: Vec::new(),
            vcpus: DEFAULT_VCPUS,
            mem_mib: DEFAULT_MEM_MIB,
            timeout_secs: 300,
        }
    }

    /// Attach a Windmill workspace.
    #[must_use]
    pub fn with_workspace(mut self, workspace: impl Into<String>) -> Self {
        self.workspace = workspace.into();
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

    /// Attach sizing.
    #[must_use]
    pub fn with_sizing(mut self, vcpus: u32, mem_mib: u32) -> Self {
        self.vcpus = vcpus;
        self.mem_mib = mem_mib;
        self
    }

    /// Attach a wall-clock timeout.
    #[must_use]
    pub fn with_timeout(mut self, secs: u64) -> Self {
        self.timeout_secs = secs;
        self
    }

    /// Validate job fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.job_id.trim().is_empty() {
            return Err(Error::Invalid("job_id must not be empty".to_string()));
        }
        if self.workspace.trim().is_empty() {
            return Err(Error::Invalid("workspace must not be empty".to_string()));
        }
        if self.command.trim().is_empty() {
            return Err(Error::Invalid("command must not be empty".to_string()));
        }
        for (k, _) in &self.env {
            if k.trim().is_empty() {
                return Err(Error::Invalid("env keys must not be empty".to_string()));
            }
        }
        if self.vcpus == 0 {
            return Err(Error::Invalid("vcpus must be > 0".to_string()));
        }
        if self.mem_mib == 0 {
            return Err(Error::Invalid("mem_mib must be > 0".to_string()));
        }
        if self.timeout_secs == 0 {
            return Err(Error::Invalid("timeout_secs must be > 0".to_string()));
        }
        Ok(())
    }
}


/// Result of one Windmill job execution.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WindmillJobResult {
    /// Logical job id.
    pub job_id: String,
    /// Concrete sandbox id the job ran in.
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

impl WindmillJobResult {
    /// True when the job exited successfully.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

/// A Merkle CoW flow-state checkpoint captured from a worker.
///
/// `cache_key` is a deterministic content key (worker identity + the
/// caller-supplied key) that lets flow orchestrators deduplicate identical
/// snapshots and hit warm CoW forks.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FlowCheckpoint {
    /// Logical worker id the checkpoint was captured from.
    pub worker_id: String,
    /// ChronoVM Merkle CoW checkpoint id.
    pub checkpoint_id: String,
    /// Deterministic content/cache key for deduplication.
    pub cache_key: String,
}

impl FlowCheckpoint {
    /// Build a checkpoint record.
    #[must_use]
    pub fn new(
        worker_id: impl Into<String>,
        checkpoint_id: impl Into<String>,
        cache_key: impl Into<String>,
    ) -> Self {
        Self {
            worker_id: worker_id.into(),
            checkpoint_id: checkpoint_id.into(),
            cache_key: cache_key.into(),
        }
    }

    /// Validate checkpoint fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.worker_id.trim().is_empty() {
            return Err(Error::Invalid("worker_id must not be empty".to_string()));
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

/// Aggregated report of an N-way parallel CoW flow-branch fanout.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FlowBranchReport {
    /// Merkle CoW checkpoint id every branch was forked from.
    pub checkpoint_id: String,
    /// Per-branch job results (sorted by branch order).
    pub results: Vec<WindmillJobResult>,
    /// Count of branches with exit code 0.
    pub passed: usize,
    /// Count of branches with non-zero exit code.
    pub failed: usize,
}

impl FlowBranchReport {
    /// True when every branch passed.
    #[must_use]
    pub fn all_passed(&self) -> bool {
        self.failed == 0 && !self.results.is_empty()
    }

    /// Re-tally `passed`/`failed` from the result list.
    pub fn retally(&mut self) {
        self.passed = self.results.iter().filter(|r| r.is_success()).count();
        self.failed = self.results.len() - self.passed;
    }
}

/// Handle for one open Windmill KVM worker.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WindmillWorker {
    /// Logical worker id.
    pub worker_id: String,
    /// Concrete ChronoVM sandbox id.
    pub sandbox_id: String,
    /// Template the worker was created from.
    pub base_template: String,
    /// Working directory inside the microVM.
    pub workdir: String,
    /// vCPU count the worker was created with.
    pub vcpus: u32,
    /// Memory (MiB) the worker was created with.
    pub mem_mib: u32,
    /// Why the worker is hosted remotely.
    pub reason: WindmillWorkerReason,
    /// POSIX environment variables from the spec, applied to every job.
    pub env_vars: Vec<(String, String)>,
    /// Whether the worker is currently suspended at `$0/hr`.
    pub suspended: bool,
}

impl WindmillWorker {
    /// True when the worker is live and ready for exec or checkpoint.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        !self.suspended
    }

    /// Worker-level env pairs borrowed for shell rendering.
    #[must_use]
    pub fn env_pairs(&self) -> Vec<(&str, &str)> {
        self.env_vars
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect()
    }
}

/// The Windmill script & AI-agent flow worker backend.
#[async_trait]
pub trait WindmillKvmWorker: Send + Sync {
    /// Stable identifier for this worker implementation.
    fn worker_name(&self) -> &'static str;

    /// Provision an isolated KVM microVM worker.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn provision_worker(&self, spec: &WindmillWorkerSpec) -> Result<WindmillWorker, Error>;

    /// Put a script (or arbitrary artifact bytes) into the worker (base64
    /// transport), optionally under a guest script path for the language.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn put_script(
        &self,
        worker_id: &str,
        script_path: Option<&str>,
        bytes: &[u8],
    ) -> Result<String, Error>;

    /// Get an artifact out of the worker (base64 transport).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn get_artifact(&self, worker_id: &str, guest_path: &str) -> Result<Vec<u8>, Error>;

    /// Execute one Windmill job honoring cwd and POSIX `export` env.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn execute_job(
        &self,
        worker_id: &str,
        job: &WindmillJobSpec,
    ) -> Result<WindmillJobResult, Error>;

    /// Snapshot the worker flow state (Merkle CoW) with a dedup cache key.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn snapshot_flow_state(
        &self,
        worker_id: &str,
        cache_key: &str,
    ) -> Result<FlowCheckpoint, Error>;

    /// Fan out N-way parallel CoW flow steps from a checkpoint using isolated
    /// engine clones, registering each branch on the parent engine AND the
    /// parent domain tracker map.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when the fanout width exceeds
    /// [`MAX_FANOUT_WIDTH`] or no branch can be forked.
    async fn fanout_flow_branches(
        &self,
        worker_id: &str,
        ckpt: &FlowCheckpoint,
        jobs: &[WindmillJobSpec],
    ) -> Result<FlowBranchReport, Error>;

    /// Suspend an idle worker awaiting human approval at `$0/hr`.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn suspend_for_approval(&self, worker_id: &str) -> Result<(), Error>;

    /// Resume a suspended worker after human approval.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn resume_after_approval(&self, worker_id: &str) -> Result<(), Error>;

    /// Tear down a worker idempotently.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn teardown_worker(&self, worker_id: &str) -> Result<(), Error>;

    /// Tear down all tracked workers; returns the first error, if any.
    ///
    /// # Errors
    /// Returns the first teardown error encountered.
    async fn teardown_all(&self) -> Result<(), Error>;
}

/// Shared, `Arc`-able state for [`ChronoVmWindmillWorker`].
#[derive(Debug)]
struct WorkerState {
    engine: ChronoVmEngine,
    workers: RwLock<HashMap<String, WindmillWorker>>,
    checkpoints: RwLock<HashMap<String, FlowCheckpoint>>,
}

/// Concrete Windmill script & AI-agent flow worker backed by ChronoVM.
#[derive(Debug, Clone)]
pub struct ChronoVmWindmillWorker {
    state: Arc<WorkerState>,
}

impl ChronoVmWindmillWorker {
    /// Build from engine.
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self {
            state: Arc::new(WorkerState {
                engine,
                workers: RwLock::new(HashMap::new()),
                checkpoints: RwLock::new(HashMap::new()),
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

    /// Track a worker.
    async fn track_worker(&self, worker: &WindmillWorker) {
        self.state
            .workers
            .write()
            .await
            .insert(worker.worker_id.clone(), worker.clone());
    }

    /// Retrieve a tracked worker.
    #[must_use]
    pub async fn get_worker(&self, worker_id: &str) -> Option<WindmillWorker> {
        self.state.workers.read().await.get(worker_id).cloned()
    }

    /// Number of tracked workers.
    #[must_use]
    pub async fn tracked_worker_count(&self) -> usize {
        self.state.workers.read().await.len()
    }

    /// Store a flow checkpoint in the domain tracker.
    pub async fn track_checkpoint(&self, ckpt: &FlowCheckpoint) {
        self.state
            .checkpoints
            .write()
            .await
            .insert(ckpt.cache_key.clone(), ckpt.clone());
    }

    /// Retrieve a tracked flow checkpoint by cache key.
    #[must_use]
    pub async fn get_checkpoint(&self, cache_key: &str) -> Option<FlowCheckpoint> {
        self.state.checkpoints.read().await.get(cache_key).cloned()
    }

    /// Number of tracked checkpoints.
    #[must_use]
    pub async fn tracked_checkpoint_count(&self) -> usize {
        self.state.checkpoints.read().await.len()
    }

    /// Look up a tracked worker or fail with a state error.
    async fn require_worker(&self, worker_id: &str) -> Result<WindmillWorker, Error> {
        self.get_worker(worker_id).await.ok_or_else(|| {
            Error::State(format!(
                "unknown worker {} (create it with provision_worker first)",
                worker_id
            ))
        })
    }

    /// Mutate a tracked worker's suspended flag.
    async fn set_suspended(&self, worker_id: &str, suspended: bool) {
        if let Some(worker) = self.state.workers.write().await.get_mut(worker_id) {
            worker.suspended = suspended;
        }
    }

    /// Resolve the sandbox id backing a worker or logical name.
    async fn resolve_sandbox(&self, worker_id: &str) -> Result<String, Error> {
        let worker = self.get_worker(worker_id).await;
        match worker {
            Some(worker) => Ok(worker.sandbox_id),
            None => {
                let resolved = self.state.engine.resolve_sandbox_id(worker_id).await;
                if resolved == worker_id {
                    Err(Error::State(format!(
                        "unknown worker {} (create it with provision_worker first)",
                        worker_id
                    )))
                } else {
                    Ok(resolved)
                }
            }
        }
    }

    /// Merge worker-level and job-level env; job wins.
    fn merge_env(worker_level: &[(String, String)], job: &WindmillJobSpec) -> Vec<(String, String)> {
        let mut merged = worker_level.to_vec();
        merged.extend(job.env.iter().cloned());
        merged
    }

    /// Render and exec a prepared job against a sandbox.
    async fn exec_job_in_sandbox(
        engine: &ChronoVmEngine,
        sandbox_id: &str,
        job: &WindmillJobSpec,
        merged_env: &[(String, String)],
        default_workdir: &str,
        script_path: Option<&str>,
    ) -> Result<WindmillJobResult, Error> {
        let env_pairs: Vec<(&str, &str)> = merged_env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();

        // Default cwd to the worker workdir when unset.
        let default_cwd = default_workdir.trim();
        let cwd = job
            .cwd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| (!default_cwd.is_empty()).then_some(default_cwd));
        let cwd = cwd.filter(|s| !s.is_empty());

        let command = match script_path.map(str::trim).filter(|s| !s.is_empty()) {
            Some(path) => {
                let invocation = job.language.interpreter_prefix(path);
                format!("{invocation} {}", crate::client::shell_quote(&job.command))
            }
            None => job.command.clone(),
        };
        let prepared = build_env_and_cwd_command(&command, cwd, &env_pairs);

        let started = Instant::now();
        let out = engine
            .exec_in(sandbox_id, &prepared, None, Some(job.timeout_secs))
            .await?;
        Ok(WindmillJobResult {
            job_id: job.job_id.clone(),
            sandbox_id: sandbox_id.to_string(),
            exit_code: out.exit_code,
            stdout: out.stdout,
            stderr: out.stderr,
            duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        })
    }
}

#[async_trait]
impl WindmillKvmWorker for ChronoVmWindmillWorker {
    fn worker_name(&self) -> &'static str {
        "chronovm-windmill-worker"
    }

    async fn provision_worker(&self, spec: &WindmillWorkerSpec) -> Result<WindmillWorker, Error> {
        spec.validate()?;
        let sandbox_id = self
            .state
            .engine
            .create_registered_sandbox(
                &spec.worker_id,
                &spec.base_template,
                spec.vcpus,
                spec.mem_mib,
            )
            .await?;
        let worker = WindmillWorker {
            worker_id: spec.worker_id.clone(),
            sandbox_id,
            base_template: spec.base_template.clone(),
            workdir: spec.workdir.clone(),
            vcpus: spec.vcpus,
            mem_mib: spec.mem_mib,
            reason: spec.reason,
            env_vars: spec.env_vars.clone(),
            suspended: false,
        };
        self.track_worker(&worker).await;
        tracing::info!(
            "created Windmill worker {} on {} (reason: {})",
            worker.worker_id,
            worker.sandbox_id,
            worker.reason.as_str()
        );
        Ok(worker)
    }

    async fn put_script(
        &self,
        worker_id: &str,
        script_path: Option<&str>,
        bytes: &[u8],
    ) -> Result<String, Error> {
        if worker_id.trim().is_empty() {
            return Err(Error::Invalid("worker_id must not be empty".to_string()));
        }
        let guest_path = match script_path.map(str::trim).filter(|s| !s.is_empty()) {
            Some(path) => path.to_string(),
            None => {
                // Deterministic default: /workspace/scripts/<sha-ish>.<ext>
                let ext = script_extension(bytes);
                let key = derive_cache_key(&[("script", bytes)]);
                format!("/workspace/scripts/{key}{ext}")
            }
        };
        if !guest_path.starts_with('/') {
            return Err(Error::Invalid(
                "script_path must be an absolute path".to_string(),
            ));
        }
        let sandbox_id = self.resolve_sandbox(worker_id).await?;
        self.state
            .engine
            .write_file_bytes(&sandbox_id, &guest_path, bytes, None)
            .await?;
        Ok(guest_path)
    }

    async fn get_artifact(&self, worker_id: &str, guest_path: &str) -> Result<Vec<u8>, Error> {
        if worker_id.trim().is_empty() {
            return Err(Error::Invalid("worker_id must not be empty".to_string()));
        }
        if guest_path.trim().is_empty() {
            return Err(Error::Invalid("guest_path must not be empty".to_string()));
        }
        let sandbox_id = self.resolve_sandbox(worker_id).await?;
        self.state
            .engine
            .read_file_bytes(&sandbox_id, guest_path, None)
            .await
    }

    async fn execute_job(
        &self,
        worker_id: &str,
        job: &WindmillJobSpec,
    ) -> Result<WindmillJobResult, Error> {
        if worker_id.trim().is_empty() {
            return Err(Error::Invalid("worker_id must not be empty".to_string()));
        }
        job.validate()?;
        let worker = self.require_worker(worker_id).await?;

        let merged = Self::merge_env(&worker.env_vars, job);
        let sandbox_id = worker.sandbox_id.clone();
        Self::exec_job_in_sandbox(
            &self.state.engine,
            &sandbox_id,            
            
            job,
            &merged,
            &worker.workdir,
            None,
        )
        .await
    }

    async fn snapshot_flow_state(
        &self,
        worker_id: &str,
        cache_key: &str,
    ) -> Result<FlowCheckpoint, Error> {
        if worker_id.trim().is_empty() {
            return Err(Error::Invalid("worker_id must not be empty".to_string()));
        }
        if cache_key.trim().is_empty() {
            return Err(Error::Invalid(
                "cache_key must not be empty".to_string(),
            ));
        }
        // Deterministic checkpoint content key: worker identity + the
        // caller-supplied cache key. Callers with identical inputs dedup on
        // the same key.
        let full_cache_key = format!("windmill:{worker_id}:{cache_key}");
        let sandbox_id = self.resolve_sandbox(worker_id).await?;
        let checkpoint_id = self.state.engine.checkpoint_sandbox(&sandbox_id).await?;
        let ckpt = FlowCheckpoint::new(worker_id, checkpoint_id.clone(), full_cache_key);
        ckpt.validate()?;
        self.track_checkpoint(&ckpt).await;
        tracing::debug!(
            "flow-checkpointed worker {worker_id} as {checkpoint_id} (cache_key {})",
            ckpt.cache_key
        );
        Ok(ckpt)
    }

    async fn fanout_flow_branches(
        &self,
        worker_id: &str,
        ckpt: &FlowCheckpoint,
        jobs: &[WindmillJobSpec],
    ) -> Result<FlowBranchReport, Error> {
        if worker_id.trim().is_empty() {
            return Err(Error::Invalid("worker_id must not be empty".to_string()));
        }
        ckpt.validate()?;
        if jobs.is_empty() {
            return Err(Error::Invalid(
                "fanout jobs must not be empty".to_string(),
            ));
        }
        if jobs.len() > MAX_FANOUT_WIDTH {
            return Err(Error::Invalid(format!(
                "fanout width {} exceeds max {MAX_FANOUT_WIDTH}",
                jobs.len()
            )));
        }
        for job in jobs {
            job.validate()?;
        }

        // Ensure the parent worker exists; branches are registered on the
        // PARENT engine AND tracked in the parent domain map so later
        // exec/read/destroy calls on forked branches resolve cleanly.
        let parent = self.require_worker(worker_id).await?;
        if ckpt.worker_id != worker_id {
            return Err(Error::Invalid(format!(
                "checkpoint belongs to worker {} but fanout targets {}",
                ckpt.worker_id, worker_id
            )));
        }

        let mut results = Vec::with_capacity(jobs.len());
        let mut first_err: Option<Error> = None;

        for (branch_idx, job) in jobs.iter().enumerate() {
            let branch_id = format!("{worker_id}-fanout-{branch_idx}");
            let engine = self.state.engine.clone_for_parallel();
            let sandbox_id = engine
                .fork_registered_sandbox(
                    &ckpt.checkpoint_id,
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
                    let branch_worker = WindmillWorker {
                        worker_id: branch_id.clone(),
                        sandbox_id: id.clone(),
                        base_template: parent.base_template.clone(),
                        workdir: parent.workdir.clone(),
                        vcpus: parent.vcpus,
                        mem_mib: parent.mem_mib,
                        reason: WindmillWorkerReason::ParallelCoWFanout,
                        env_vars: parent.env_vars.clone(),
                        suspended: false,
                    };
                    self.track_worker(&branch_worker).await;

                    let merged = Self::merge_env(&branch_worker.env_vars, job);
                    let job_result = Self::exec_job_in_sandbox(
                        &self.state.engine,
                        &id,
                        job,
                        &merged,
                        &branch_worker.workdir,
                        None,
                    )
                    .await;
                    match job_result {
                        Ok(r) => results.push(r),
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

        let mut report = FlowBranchReport {
            checkpoint_id: ckpt.checkpoint_id.clone(),
            results,
            passed: 0,
            failed: 0,
        };
        report.retally();

        match first_err {
            Some(e) if report.results.is_empty() => Err(e),
            _ => Ok(report),
        }
    }

    async fn suspend_for_approval(&self, worker_id: &str) -> Result<(), Error> {
        let sandbox_id = self.resolve_sandbox(worker_id).await?;
        self.state.engine.sleep_sandbox(&sandbox_id).await?;
        self.set_suspended(worker_id, true).await;
        tracing::debug!("suspended worker {worker_id} for human approval at $0/hr");
        Ok(())
    }

    async fn resume_after_approval(&self, worker_id: &str) -> Result<(), Error> {
        let sandbox_id = self.resolve_sandbox(worker_id).await?;
        self.state.engine.wake_sandbox(&sandbox_id).await?;
        self.set_suspended(worker_id, false).await;
        tracing::debug!("resumed worker {worker_id} after approval");
        Ok(())
    }

    async fn teardown_worker(&self, worker_id: &str) -> Result<(), Error> {
        self.state
            .engine
            .destroy_registered_sandbox(worker_id)
            .await?;
        self.state.workers.write().await.remove(worker_id);
        tracing::debug!("tore down worker {worker_id}");
        Ok(())
    }

    async fn teardown_all(&self) -> Result<(), Error> {
        self.state.engine.destroy_all_sandboxes().await?;
        self.state.workers.write().await.clear();
        self.state.checkpoints.write().await.clear();
        Ok(())
    }
}

/// Derive a deterministic content cache key for a set of payloads (label +
/// bytes). Handy for CoW dedup: identical inputs produce the same key and can
/// reuse a warm checkpoint.
#[must_use]
pub fn derive_cache_key(files: &[(&str, &[u8])]) -> String {
    let mut parts: Vec<String> = Vec::new();
    for (label, bytes) in files {
        let encoded = encode_base64(bytes);
        parts.push(format!("{label}:{encoded}"));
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

/// Guess a script file extension from a shebang or magic prefix.
fn script_extension(bytes: &[u8]) -> &'static str {
    let text: String = bytes
        .iter()
        .take(64)
        .map(|b| {
            if b.is_ascii_graphic() || *b == b' ' {
                char::from(*b)
            } else {
                '\0'
            }
        })
        .collect();
    if text.starts_with("#!/usr/bin/env python") || text.starts_with("#!python") {
        ".py"
    } else if text.starts_with("#!") && (text.contains("deno") || text.contains("node")) {
        ".ts"
    } else if text.starts_with("#!") {
        ".sh"
    } else if text.starts_with("package ") || text.contains("func main") {
        ".go"
    } else if text.starts_with("fn ") || text.contains("extern crate") {
        ".rs"
    } else {
        ".txt"
    }
}

/// Default Windmill worker workdir.
pub const DEFAULT_WINDMILL_WORKDIR: &str = "/workspace";