//! Dagger pipeline & agent-environment abstractions and the ChronoVM engine backend.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use crate::client::{
    build_env_and_cwd_command, encode_base64, MAX_FANOUT_WIDTH, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE,
    DEFAULT_VCPUS,
};
use crate::engine::ChronoVmEngine;
use crate::error::Error;

/// Why a Dagger pipeline or agent environment runs inside a ChronoVM microVM
/// rather than a local shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DaggerEnvReason {
    /// Steps are speculative and should be branchable via CoW fanout.
    ParallelCoWFanout,
    /// Pipeline steps need native toolchains and full Linux syscalls.
    NativeToolchainRequired,
    /// Untrusted container-use code must be hardware-isolated.
    UntrustedContainerUse,
    /// Idle environments should cost nothing until resumed.
    IdleCostFreeze,
    /// Explicit operator override.
    ExplicitPolicyOverride,
}

impl DaggerEnvReason {
    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ParallelCoWFanout => "parallel_cow_fanout",
            Self::NativeToolchainRequired => "native_toolchain_required",
            Self::UntrustedContainerUse => "untrusted_container_use",
            Self::IdleCostFreeze => "idle_cost_freeze",
            Self::ExplicitPolicyOverride => "explicit_policy_override",
        }
    }
}

/// Specification of a Dagger pipeline or agent-environment microVM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DaggerEnvSpec {
    /// Logical environment id (Dagger-side handle).
    pub env_id: String,
    /// Sandbox template id.
    pub base_template: String,
    /// Absolute working directory inside the microVM.
    pub workdir: String,
    /// vCPU count.
    pub vcpus: u32,
    /// Memory (MiB).
    pub mem_mib: u32,
    /// POSIX environment variables applied to every pipeline step.
    pub env_vars: Vec<(String, String)>,
    /// Why the environment is hosted remotely.
    pub reason: DaggerEnvReason,
}

impl DaggerEnvSpec {
    /// Build a spec with defaults from an env id and workdir.
    #[must_use]
    pub fn new(env_id: impl Into<String>, workdir: impl Into<String>) -> Self {
        Self {
            env_id: env_id.into(),
            base_template: DEFAULT_TEMPLATE.to_string(),
            workdir: workdir.into(),
            vcpus: DEFAULT_VCPUS,
            mem_mib: DEFAULT_MEM_MIB,
            env_vars: Vec::new(),
            reason: DaggerEnvReason::NativeToolchainRequired,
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
    pub fn with_reason(mut self, reason: DaggerEnvReason) -> Self {
        self.reason = reason;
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

/// One Dagger pipeline step executed inside an environment.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PipelineStep {
    /// Logical step name.
    pub name: String,
    /// Shell command to run.
    pub command: String,
    /// Optional working directory (defaults to the environment workdir).
    pub cwd: Option<String>,
    /// POSIX environment variables for this step only.
    pub env: Vec<(String, String)>,
    /// Optional wall-clock timeout in seconds.
    pub timeout_secs: Option<u64>,
}

impl PipelineStep {
    /// Build a minimal step.
    #[must_use]
    pub fn new(name: impl Into<String>, command: impl Into<String>) -> Self {
        Self {
            name: name.into(),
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

    /// Validate step fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.name.trim().is_empty() {
            return Err(Error::Invalid("step name must not be empty".to_string()));
        }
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

/// A Merkle CoW layer checkpoint captured from an environment.
///
/// `cache_key` is a deterministic content key (caller-supplied or derived from
/// the environment state) that lets pipeline orchestrators deduplicate
/// identical checkpoints and hit warm CoW forks.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LayerCheckpoint {
    /// Logical environment id the checkpoint was captured from.
    pub env_id: String,
    /// ChronoVM Merkle CoW checkpoint id.
    pub checkpoint_id: String,
    /// Deterministic content/cache key for deduplication.
    pub cache_key: String,
}

impl LayerCheckpoint {
    /// Build a checkpoint record.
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

    /// Validate checkpoint fields.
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

/// Result of one Dagger pipeline step execution.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StepResult {
    /// Logical step name.
    pub step_name: String,
    /// Logical environment id.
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

impl StepResult {
    /// True when the step exited successfully.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

/// Aggregated report of an N-way parallel CoW fanout.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PipelineFanoutReport {
    /// Merkle CoW checkpoint id every branch was forked from.
    pub checkpoint_id: String,
    /// Per-branch step results (sorted by branch order).
    pub results: Vec<StepResult>,
    /// Count of steps with exit code 0.
    pub passed: usize,
    /// Count of steps with non-zero exit code.
    pub failed: usize,
}

impl PipelineFanoutReport {
    /// True when every branch step passed.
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

/// Handle for one open Dagger pipeline or agent environment.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DaggerEnv {
    /// Logical environment id.
    pub env_id: String,
    /// Concrete ChronoVM sandbox id.
    pub sandbox_id: String,
    /// Template the environment was created from.
    pub base_template: String,
    /// Working directory inside the microVM.
    pub workdir: String,
    /// vCPU count the environment was created with.
    pub vcpus: u32,
    /// Memory (MiB) the environment was created with.
    pub mem_mib: u32,
    /// Why the environment is hosted remotely.
    pub reason: DaggerEnvReason,
    /// POSIX environment variables from the spec, applied to every step.
    pub env_vars: Vec<(String, String)>,
    /// Whether the environment is currently frozen at `$0/hr`.
    pub paused: bool,
}

impl DaggerEnv {
    /// True when the environment is live and ready for exec or checkpoint.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        !self.paused
    }

    /// Environment-level env pairs borrowed for shell rendering.
    #[must_use]
    pub fn env_pairs(&self) -> Vec<(&str, &str)> {
        self.env_vars
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect()
    }
}


/// The Dagger pipeline & agent-environment engine backend.
#[async_trait]
pub trait DaggerKvmEngine: Send + Sync {
    /// Stable identifier for this engine implementation.
    fn engine_name(&self) -> &'static str;

    /// Create an isolated KVM microVM environment for a Dagger pipeline.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn create_env(&self, spec: &DaggerEnvSpec) -> Result<DaggerEnv, Error>;

    /// Import bytes into the environment (base64 transport).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn import_file(
        &self,
        env_id: &str,
        guest_path: &str,
        bytes: &[u8],
    ) -> Result<(), Error>;

    /// Export bytes out of the environment (base64 transport).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn export_file(&self, env_id: &str, guest_path: &str) -> Result<Vec<u8>, Error>;

    /// Run one pipeline step honoring cwd and POSIX `export` env.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn run_step(&self, env_id: &str, step: &PipelineStep) -> Result<StepResult, Error>;

    /// Checkpoint the environment (Merkle CoW) with a dedup cache key.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn checkpoint_layer(
        &self,
        env_id: &str,
        cache_key: &str,
    ) -> Result<LayerCheckpoint, Error>;

    /// Fan out N-way parallel CoW step execution from a checkpoint using
    /// isolated engine clones, registering each branch on the parent engine
    /// AND the parent domain tracker map.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when the fanout width exceeds
    /// [`MAX_FANOUT_WIDTH`] or no branch can be forked.
    async fn fanout_steps_cow(
        &self,
        env_id: &str,
        ckpt: &LayerCheckpoint,
        steps: &[PipelineStep],
    ) -> Result<PipelineFanoutReport, Error>;

    /// Pause an idle environment at `$0/hr`.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn pause_env(&self, env_id: &str) -> Result<(), Error>;

    /// Resume a paused environment.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn resume_env(&self, env_id: &str) -> Result<(), Error>;

    /// Destroy an environment idempotently.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn destroy_env(&self, env_id: &str) -> Result<(), Error>;

    /// Destroy all tracked environments; returns the first error, if any.
    ///
    /// # Errors
    /// Returns the first destroy error encountered.
    async fn destroy_all(&self) -> Result<(), Error>;
}

/// Shared, `Arc`-able state for [`ChronoVmDaggerEngine`].
#[derive(Debug)]
struct EngineState {
    engine: ChronoVmEngine,
    envs: RwLock<HashMap<String, DaggerEnv>>,
    checkpoints: RwLock<HashMap<String, LayerCheckpoint>>,
}

/// Concrete Dagger pipeline & agent-environment engine backed by ChronoVM.
#[derive(Debug, Clone)]
pub struct ChronoVmDaggerEngine {
    state: Arc<EngineState>,
}

impl ChronoVmDaggerEngine {
    /// Build from engine.
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self {
            state: Arc::new(EngineState {
                engine,
                envs: RwLock::new(HashMap::new()),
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

    /// Track an environment.
    async fn track_env(&self, env: &DaggerEnv) {
        self.state
            .envs
            .write()
            .await
            .insert(env.env_id.clone(), env.clone());
    }

    /// Retrieve a tracked environment.
    #[must_use]
    pub async fn get_env(&self, env_id: &str) -> Option<DaggerEnv> {
        self.state.envs.read().await.get(env_id).cloned()
    }

    /// Number of tracked environments.
    #[must_use]
    pub async fn tracked_env_count(&self) -> usize {
        self.state.envs.read().await.len()
    }

    /// Store a layer checkpoint in the domain tracker.
    pub async fn track_checkpoint(&self, ckpt: &LayerCheckpoint) {
        self.state
            .checkpoints
            .write()
            .await
            .insert(ckpt.cache_key.clone(), ckpt.clone());
    }

    /// Retrieve a tracked layer checkpoint by cache key.
    #[must_use]
    pub async fn get_checkpoint(&self, cache_key: &str) -> Option<LayerCheckpoint> {
        self.state.checkpoints.read().await.get(cache_key).cloned()
    }

    /// Number of tracked checkpoints.
    #[must_use]
    pub async fn tracked_checkpoint_count(&self) -> usize {
        self.state.checkpoints.read().await.len()
    }

    /// Look up a tracked environment or fail with a state error.
    async fn require_env(&self, env_id: &str) -> Result<DaggerEnv, Error> {
        self.get_env(env_id).await.ok_or_else(|| {
            Error::State(format!(
                "unknown environment {} (create it with create_env first)",
                env_id
            ))
        })
    }

    /// Mutate a tracked environment's paused flag.
    async fn set_paused(&self, env_id: &str, paused: bool) {
        if let Some(env) = self.state.envs.write().await.get_mut(env_id) {
            env.paused = paused;
        }
    }

    /// Resolve the sandbox id backing an environment or logical name.
    async fn resolve_sandbox(&self, env_id: &str) -> Result<String, Error> {
        let env = self.get_env(env_id).await;
        match env {
            Some(env) => Ok(env.sandbox_id),
            None => {
                let resolved = self.state.engine.resolve_sandbox_id(env_id).await;
                if resolved == env_id {
                    Err(Error::State(format!(
                        "unknown environment {} (create it with create_env first)",
                        env_id
                    )))
                } else {
                    Ok(resolved)
                }
            }
        }
    }

    /// Merge environment-level and step-level env; step wins.
    fn merge_env(env_level: &[(String, String)], step: &PipelineStep) -> Vec<(String, String)> {
        let mut merged = env_level.to_vec();
        merged.extend(step.env.iter().cloned());
        merged
    }

    /// Render and exec a prepared step against a sandbox.
    async fn exec_step_in_sandbox(
        engine: &ChronoVmEngine,
        sandbox_id: &str,
        env_id: &str,
        step: &PipelineStep,
        merged_env: &[(String, String)],
        default_workdir: &str,
    ) -> Result<StepResult, Error> {
        let env_pairs: Vec<(&str, &str)> = merged_env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();

        // Default cwd to the environment workdir when unset.
        let default_cwd = default_workdir.trim();
        let cwd = step
            .cwd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| (!default_cwd.is_empty()).then_some(default_cwd));
        let cwd = cwd.filter(|s| !s.is_empty());
        let prepared = build_env_and_cwd_command(&step.command, cwd, &env_pairs);

        let started = Instant::now();
        let out = engine
            .exec_in(sandbox_id, &prepared, None, step.timeout_secs)
            .await?;
        Ok(StepResult {
            step_name: step.name.clone(),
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
impl DaggerKvmEngine for ChronoVmDaggerEngine {
    fn engine_name(&self) -> &'static str {
        "chronovm-dagger-engine"
    }

    async fn create_env(&self, spec: &DaggerEnvSpec) -> Result<DaggerEnv, Error> {
        spec.validate()?;
        let sandbox_id = self
            .state
            .engine
            .create_registered_sandbox(
                &spec.env_id,
                &spec.base_template,
                spec.vcpus,
                spec.mem_mib,
            )
            .await?;
        let env = DaggerEnv {
            env_id: spec.env_id.clone(),
            sandbox_id,
            base_template: spec.base_template.clone(),
            workdir: spec.workdir.clone(),
            vcpus: spec.vcpus,
            mem_mib: spec.mem_mib,
            reason: spec.reason,
            env_vars: spec.env_vars.clone(),
            paused: false,
        };
        self.track_env(&env).await;
        tracing::info!(
            "created Dagger environment {} on {} (reason: {})",
            env.env_id,
            env.sandbox_id,
            env.reason.as_str()
        );
        Ok(env)
    }

    async fn import_file(
        &self,
        env_id: &str,
        guest_path: &str,
        bytes: &[u8],
    ) -> Result<(), Error> {
        if env_id.trim().is_empty() {
            return Err(Error::Invalid("env_id must not be empty".to_string()));
        }
        if guest_path.trim().is_empty() {
            return Err(Error::Invalid("guest_path must not be empty".to_string()));
        }
        let sandbox_id = self.resolve_sandbox(env_id).await?;
        self.state
            .engine
            .write_file_bytes(&sandbox_id, guest_path, bytes, None)
            .await
    }

    async fn export_file(&self, env_id: &str, guest_path: &str) -> Result<Vec<u8>, Error> {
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

    async fn run_step(&self, env_id: &str, step: &PipelineStep) -> Result<StepResult, Error> {
        if env_id.trim().is_empty() {
            return Err(Error::Invalid("env_id must not be empty".to_string()));
        }
        step.validate()?;
        let env = self.require_env(env_id).await?;

        let merged = Self::merge_env(&env.env_vars, step);
        Self::exec_step_in_sandbox(
            &self.state.engine,
            &env.sandbox_id,
            env_id,
            step,
            &merged,
            &env.workdir,
        )
        .await
    }

    async fn checkpoint_layer(
        &self,
        env_id: &str,
        cache_key: &str,
    ) -> Result<LayerCheckpoint, Error> {
        if env_id.trim().is_empty() {
            return Err(Error::Invalid("env_id must not be empty".to_string()));
        }
        if cache_key.trim().is_empty() {
            return Err(Error::Invalid(
                "cache_key must not be empty".to_string(),
            ));
        }
        // Deterministic checkpoint content key: environment identity + the
        // caller-supplied cache key. Callers with identical inputs dedup on
        // the same key.
        let full_cache_key = format!("dagger:{env_id}:{cache_key}");
        let sandbox_id = self.resolve_sandbox(env_id).await?;
        let checkpoint_id = self.state.engine.checkpoint_sandbox(&sandbox_id).await?;
        let ckpt = LayerCheckpoint::new(env_id, checkpoint_id.clone(), full_cache_key);
        ckpt.validate()?;
        self.track_checkpoint(&ckpt).await;
        tracing::debug!(
            "layer-checkpointed environment {env_id} as {checkpoint_id} (cache_key {})",
            ckpt.cache_key
        );
        Ok(ckpt)
    }

    async fn fanout_steps_cow(
        &self,
        env_id: &str,
        ckpt: &LayerCheckpoint,
        steps: &[PipelineStep],
    ) -> Result<PipelineFanoutReport, Error> {
        if env_id.trim().is_empty() {
            return Err(Error::Invalid("env_id must not be empty".to_string()));
        }
        ckpt.validate()?;
        if steps.is_empty() {
            return Err(Error::Invalid(
                "fanout steps must not be empty".to_string(),
            ));
        }
        if steps.len() > MAX_FANOUT_WIDTH {
            return Err(Error::Invalid(format!(
                "fanout width {} exceeds max {MAX_FANOUT_WIDTH}",
                steps.len()
            )));
        }
        for step in steps {
            step.validate()?;
        }

        // Ensure the parent environment exists; branches are registered on
        // the PARENT engine AND tracked in the parent domain map so later
        // exec/read/destroy calls on forked branches resolve cleanly.
        let parent = self.require_env(env_id).await?;
        if ckpt.env_id != env_id {
            return Err(Error::Invalid(format!(
                "checkpoint belongs to environment {} but fanout targets {}",
                ckpt.env_id, env_id
            )));
        }

        let mut results = Vec::with_capacity(steps.len());
        let mut first_err: Option<Error> = None;

        for (branch_idx, step) in steps.iter().enumerate() {
            let branch_id = format!("{env_id}-fanout-{branch_idx}");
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
                    let branch_env = DaggerEnv {
                        env_id: branch_id.clone(),
                        sandbox_id: id.clone(),
                        base_template: parent.base_template.clone(),
                        workdir: parent.workdir.clone(),
                        vcpus: parent.vcpus,
                        mem_mib: parent.mem_mib,
                        reason: DaggerEnvReason::ParallelCoWFanout,
                        env_vars: parent.env_vars.clone(),
                        paused: false,
                    };
                    self.track_env(&branch_env).await;

                    let merged = Self::merge_env(&branch_env.env_vars, step);
                    let step_result = Self::exec_step_in_sandbox(
                        &self.state.engine,
                        &id,
                        env_id,
                        step,
                        &merged,
                        &branch_env.workdir,
                    )
                    .await;
                    match step_result {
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

        let mut report = PipelineFanoutReport {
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

    async fn pause_env(&self, env_id: &str) -> Result<(), Error> {
        let sandbox_id = self.resolve_sandbox(env_id).await?;
        self.state.engine.sleep_sandbox(&sandbox_id).await?;
        self.set_paused(env_id, true).await;
        tracing::debug!("paused environment {env_id} at $0/hr");
        Ok(())
    }

    async fn resume_env(&self, env_id: &str) -> Result<(), Error> {
        let sandbox_id = self.resolve_sandbox(env_id).await?;
        self.state.engine.wake_sandbox(&sandbox_id).await?;
        self.set_paused(env_id, false).await;
        tracing::debug!("resumed environment {env_id}");
        Ok(())
    }

    async fn destroy_env(&self, env_id: &str) -> Result<(), Error> {
        self.state
            .engine
            .destroy_registered_sandbox(env_id)
            .await?;
        self.state.envs.write().await.remove(env_id);
        tracing::debug!("destroyed environment {env_id}");
        Ok(())
    }

    async fn destroy_all(&self) -> Result<(), Error> {
        self.state.engine.destroy_all_sandboxes().await?;
        self.state.envs.write().await.clear();
        self.state.checkpoints.write().await.clear();
        Ok(())
    }
}


/// Derive a deterministic content cache key for a set of imported file
/// payloads (path + bytes). Handy for CoW dedup: identical inputs produce the
/// same key and can reuse a warm checkpoint.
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

pub const DEFAULT_DAGGER_WORKDIR: &str = "/workspace";
