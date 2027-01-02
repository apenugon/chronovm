//! OpenHuman skill isolation policy, offload decisions, sandbox lifecycle,
//! structured skill run outcomes, and parallel Merkle CoW fanout.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use crate::client::{DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS};
use crate::engine::ChronoVmEngine;
use crate::error::Error;

/// Where an OpenHuman skill executes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillExecutionLocation {
    /// Run inline on the lightweight OpenHuman VPS host.
    #[serde(rename = "local_vps")]
    LocalVps,
    /// Offload into a hardware-isolated ChronoVM Linux 6.12 KVM microVM.
    #[serde(rename = "chronovm_kvm")]
    ChronoVmKvm,
}

impl SkillExecutionLocation {
    /// Whether this location runs on a KVM microVM.
    #[must_use]
    pub const fn is_microvm(self) -> bool {
        matches!(self, Self::ChronoVmKvm)
    }

    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LocalVps => "local_vps",
            Self::ChronoVmKvm => "chronovm_kvm",
        }
    }
}

/// Why a skill was offloaded (or kept) by the isolation policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OffloadReason {
    /// Skill declares it requires KVM hardware isolation.
    RequiresIsolation,
    /// Skill is untrusted or of lower trust tier than the policy threshold.
    UntrustedSkill,
    /// Burst build / parallel compile fanout.
    BurstBuild,
    /// Headless browser automation task.
    BrowserTask,
    /// Estimated runtime exceeded the local time budget.
    RuntimeExceeded,
    /// vCPU demand exceeded the local ceiling.
    ExplicitPolicy,
    /// Explicit offload override.
    OperatorOverride,
    /// Skill stays local (no offload reason).
    StaysLocal,
}

impl OffloadReason {
    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RequiresIsolation => "requires_isolation",
            Self::UntrustedSkill => "untrusted_skill",
            Self::BurstBuild => "burst_build",
            Self::BrowserTask => "browser_task",
            Self::RuntimeExceeded => "runtime_exceeded",
            Self::ExplicitPolicy => "explicit_policy",
            Self::OperatorOverride => "operator_override",
            Self::StaysLocal => "stays_local",
        }
    }
}

/// A single OpenHuman skill to route.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SkillDescriptor {
    /// Logical skill name.
    pub name: String,
    /// Skill trust tier: 0 (fully trusted, first-party) .. 100 (untrusted).
    pub trust_tier: u8,
    /// Whether the skill needs KVM hardware isolation.
    pub requires_isolation: bool,
    /// Whether the skill is a burst build / parallel compile fanout.
    pub is_burst_build: bool,
    /// Whether the skill drives a headless browser.
    pub is_browser_task: bool,
    /// Estimated wall-clock runtime in seconds on the local VPS.
    pub estimated_runtime_secs: u64,
    /// Minimum vCPUs the skill needs.
    pub min_vcpus: u32,
    /// Minimum memory (MiB) the skill needs.
    pub min_mem_mib: u32,
}

impl SkillDescriptor {
    /// Build a minimal descriptor for a trusted, lightweight skill.
    #[must_use]
    pub fn lightweight(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            trust_tier: 0,
            requires_isolation: false,
            is_burst_build: false,
            is_browser_task: false,
            estimated_runtime_secs: 1,
            min_vcpus: 1,
            min_mem_mib: 512,
        }
    }
}

/// Policy governing whether an OpenHuman skill runs locally or offloads.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SkillIsolationPolicy {
    /// Offload skills whose trust tier is `>=` this threshold (0..=100).
    pub offload_at_or_above_trust_tier: u8,
    /// Always offload skills flagged `requires_isolation`.
    pub offload_isolation_required: bool,
    /// Always offload burst builds.
    pub offload_burst_builds: bool,
    /// Always offload browser tasks.
    pub offload_browser_tasks: bool,
    /// Offload skills whose estimated runtime exceeds this budget (seconds).
    pub max_local_runtime_secs: u64,
    /// Hard-offload any skill needing more than this many vCPUs (0 disables).
    pub max_local_vcpus: u32,
}

impl Default for SkillIsolationPolicy {
    /// Conservative default: offload anything not first-party-trusted, plus
    /// isolation/browser/burst/multi-vCPU skills.
    fn default() -> Self {
        Self {
            offload_at_or_above_trust_tier: 50,
            offload_isolation_required: true,
            offload_burst_builds: true,
            offload_browser_tasks: true,
            max_local_runtime_secs: 30,
            max_local_vcpus: 2,
        }
    }
}

impl SkillIsolationPolicy {
    /// Policy that keeps every skill on the local VPS.
    #[must_use]
    pub const fn never_offload() -> Self {
        Self {
            offload_at_or_above_trust_tier: u8::MAX,
            offload_isolation_required: false,
            offload_burst_builds: false,
            offload_browser_tasks: false,
            max_local_runtime_secs: u64::MAX,
            max_local_vcpus: 0,
        }
    }

    /// Policy that offloads every skill regardless of traits.
    #[must_use]
    pub const fn always_offload() -> Self {
        Self {
            offload_at_or_above_trust_tier: 0,
            offload_isolation_required: true,
            offload_burst_builds: true,
            offload_browser_tasks: true,
            max_local_runtime_secs: 0,
            max_local_vcpus: 0,
        }
    }

    /// Pure deterministic router: decide whether a skill runs locally or
    /// offloads to ChronoVM, with the exact [`OffloadReason`].
    ///
    /// Reason priority (first match wins):
    /// 1. `requires_isolation` flag (when enabled in policy)
    /// 2. trust tier at/above threshold (untrusted skill)
    /// 3. burst build
    /// 4. browser task
    /// 5. vCPU demand beyond `max_local_vcpus` (when the ceiling is nonzero)
    /// 6. estimated runtime beyond `max_local_runtime_secs`
    #[must_use]
    pub fn decide(&self, skill: &SkillDescriptor) -> OffloadDecision {
        if self.offload_isolation_required && skill.requires_isolation {
            return OffloadDecision::offload(OffloadReason::RequiresIsolation, skill);
        }
        if skill.trust_tier >= self.offload_at_or_above_trust_tier {
            return OffloadDecision::offload(OffloadReason::UntrustedSkill, skill);
        }
        if self.offload_burst_builds && skill.is_burst_build {
            return OffloadDecision::offload(OffloadReason::BurstBuild, skill);
        }
        if self.offload_browser_tasks && skill.is_browser_task {
            return OffloadDecision::offload(OffloadReason::BrowserTask, skill);
        }
        if self.max_local_vcpus > 0 && skill.min_vcpus > self.max_local_vcpus {
            return OffloadDecision::offload(OffloadReason::ExplicitPolicy, skill);
        }
        if skill.estimated_runtime_secs > self.max_local_runtime_secs {
            return OffloadDecision::offload(OffloadReason::RuntimeExceeded, skill);
        }
        OffloadDecision::local(skill)
    }
}

/// Result of routing a skill against a [`SkillIsolationPolicy`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct OffloadDecision {
    /// Chosen execution location.
    pub location: SkillExecutionLocation,
    /// Why this decision was made.
    pub reason: OffloadReason,
    /// vCPUs to request when offloaded.
    pub vcpus: u32,
    /// Memory (MiB) to request when offloaded.
    pub mem_mib: u32,
}

impl OffloadDecision {
    /// Clamp skill-declared resource minimums into sane offload sizing.
    fn sizing_for(skill: &SkillDescriptor) -> (u32, u32) {
        let vcpus = skill.min_vcpus.max(1);
        let mem_mib = skill.min_mem_mib.max(512);
        (vcpus, mem_mib)
    }

    fn offload(reason: OffloadReason, skill: &SkillDescriptor) -> Self {
        let (vcpus, mem_mib) = Self::sizing_for(skill);
        Self {
            location: SkillExecutionLocation::ChronoVmKvm,
            reason,
            vcpus,
            mem_mib,
        }
    }

    fn local(skill: &SkillDescriptor) -> Self {
        let (vcpus, mem_mib) = Self::sizing_for(skill);
        Self {
            location: SkillExecutionLocation::LocalVps,
            reason: OffloadReason::StaysLocal,
            vcpus,
            mem_mib,
        }
    }

    /// True when the skill should run on ChronoVM.
    #[must_use]
    pub fn should_offload(&self) -> bool {
        self.location.is_microvm()
    }
}

/// Spec for provisioning a skill sandbox.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SkillSandboxSpec {
    /// Logical trial name.
    pub name: String,
    /// Template id (must not be blank).
    pub template: String,
    /// vCPU count.
    pub vcpus: u32,
    /// Memory (MiB).
    pub mem_mib: u32,
    /// Reason for offloading.
    pub reason: OffloadReason,
}

impl SkillSandboxSpec {
    /// Build a spec from an offload decision and a trial name.
    #[must_use]
    pub fn from_decision(name: impl Into<String>, decision: &OffloadDecision) -> Self {
        Self {
            name: name.into(),
            template: DEFAULT_TEMPLATE.to_string(),
            vcpus: decision.vcpus,
            mem_mib: decision.mem_mib,
            reason: decision.reason,
        }
    }

    /// Validate spec fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.name.trim().is_empty() {
            return Err(Error::Invalid("sandbox name must not be empty".to_string()));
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
        Ok(())
    }
}

/// Structured outcome of one offloaded skill run.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SkillRunOutcome {
    /// Logical trial name.
    pub trial_name: String,
    /// Concrete sandbox id.
    pub sandbox_id: String,
    /// Offload reason recorded at provisioning.
    pub reason: OffloadReason,
    /// Process exit code.
    pub exit_code: i32,
    /// Clean stdout.
    pub stdout: String,
    /// Raw stderr.
    pub stderr: String,
    /// Checkpoint id captured after a successful run, if any.
    pub checkpoint_id: Option<String>,
}

impl SkillRunOutcome {
    /// True when the skill exited successfully.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }

    /// Non-empty stdout lines, each `.trim()`ed, joined with `\n`.
    ///
    /// Useful for assertions that never flake on trailing whitespace.
    #[must_use]
    pub fn trimmed_stdout_lines(&self) -> String {
        self.stdout
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Trait for OpenHuman skill-sandbox providers.
#[async_trait]
pub trait OpenHumanSandbox: Send + Sync {
    /// Create + provision + register a skill sandbox for a trial.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn create_skill_sandbox(&self, spec: &SkillSandboxSpec) -> Result<String, Error>;

    /// Upload bytes into the skill sandbox.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn upload_file(&self, trial_name: &str, path: &str, bytes: &[u8]) -> Result<(), Error>;

    /// Download bytes from the skill sandbox.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn download_file(&self, trial_name: &str, path: &str) -> Result<Vec<u8>, Error>;

    /// Execute a skill command, capturing a structured [`SkillRunOutcome`].
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn run_skill(
        &self,
        trial_name: &str,
        command: &str,
        cwd: Option<&str>,
        timeout_secs: Option<u64>,
    ) -> Result<SkillRunOutcome, Error>;

    /// Checkpoint the skill sandbox (Merkle CoW).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn checkpoint(&self, trial_name: &str) -> Result<String, Error>;

    /// Fork a new trial from a checkpoint (Merkle CoW fanout).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn fork_from_checkpoint(
        &self,
        ckpt_id: &str,
        new_trial_name: &str,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<String, Error>;

    /// Sleep an idle skill sandbox at `$0/hr`.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn sleep(&self, trial_name: &str) -> Result<(), Error>;

    /// Wake a sleeping skill sandbox.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn wake(&self, trial_name: &str) -> Result<(), Error>;

    /// Destroy a skill sandbox idempotently.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn destroy(&self, trial_name: &str) -> Result<(), Error>;
}

/// Outcome of one branch of a parallel CoW fanout.
#[derive(Debug)]
pub struct FanoutBranchOutcome {
    /// Trial name of the forked sandbox.
    pub trial_name: String,
    /// Sandbox id of the fork, if the fork itself succeeded.
    pub sandbox_id: Option<String>,
    /// Structured run outcome, if execution succeeded.
    pub outcome: Option<SkillRunOutcome>,
    /// Error from fork or exec, if any.
    pub error: Option<Error>,
}

impl FanoutBranchOutcome {
    /// True when the whole fork+run branch succeeded.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.outcome.as_ref().is_some_and(|o| o.is_success())
    }
}

/// Shared, `Arc`-able state for [`ChronoVmOpenHumanSandbox`] so fanout
/// branches can run each trial on its own engine clone with an isolated
/// registry.
#[derive(Debug)]
struct SandboxState {
    engine: ChronoVmEngine,
    checkpoints: RwLock<HashMap<String, String>>,
}

/// Concrete OpenHuman skill sandbox implementation backed by ChronoVM.
#[derive(Debug, Clone)]
pub struct ChronoVmOpenHumanSandbox {
    state: Arc<SandboxState>,
}

impl ChronoVmOpenHumanSandbox {
    /// Build from engine.
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self {
            state: Arc::new(SandboxState {
                engine,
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

    /// Most recent checkpoint id captured for a trial, if any.
    #[must_use]
    pub async fn last_checkpoint_id(&self, trial_name: &str) -> Option<String> {
        self.state.checkpoints.read().await.get(trial_name).cloned()
    }

    async fn remember_checkpoint(&self, trial_name: &str, ckpt_id: &str) {
        self.state
            .checkpoints
            .write()
            .await
            .insert(trial_name.to_string(), ckpt_id.to_string());
    }

    /// Convenience: full single-trial lifecycle — create, run, optionally
    /// checkpoint on success. Returns the structured outcome.
    ///
    /// # Errors
    /// Propagates provider errors.
    pub async fn run_skill_trial(
        &self,
        spec: &SkillSandboxSpec,
        command: &str,
        cwd: Option<&str>,
        timeout_secs: Option<u64>,
        capture_checkpoint: bool,
    ) -> Result<SkillRunOutcome, Error> {
        self.create_skill_sandbox(spec).await?;
        let mut outcome = self.run_skill(&spec.name, command, cwd, timeout_secs).await?;
        if capture_checkpoint && outcome.is_success() {
            let ckpt = self.checkpoint(&spec.name).await?;
            outcome.checkpoint_id = Some(ckpt);
        }
        Ok(outcome)
    }

    /// Convenience: destroy every trial sandbox tracked by the engine.
    ///
    /// # Errors
    /// Propagates the first destroy error, if any.
    pub async fn teardown_all(&self) -> Result<(), Error> {
        self.state.engine.destroy_all_sandboxes().await
    }

    /// Fan out N parallel skill-trial executions from one checkpoint, each on
    /// its own Merkle CoW fork with an isolated trial registry. Branch-level
    /// failures are reported per branch and never abort the whole fanout.
    ///
    /// `vcpus`/`mem_mib` of 0 fall back to the crate defaults. Collect the
    /// returned `JoinSet` to obtain one [`FanoutBranchOutcome`] per branch.
    #[must_use]
    pub fn fanout_parallel(
        &self,
        ckpt_id: &str,
        trial_names: &[String],
        command: &str,
        vcpus: u32,
        mem_mib: u32,
        timeout_secs: Option<u64>,
    ) -> tokio::task::JoinSet<FanoutBranchOutcome> {
        let vcpus = if vcpus == 0 { DEFAULT_VCPUS } else { vcpus };
        let mem_mib = if mem_mib == 0 { DEFAULT_MEM_MIB } else { mem_mib };
        let mut set = tokio::task::JoinSet::new();
        for trial_name in trial_names {
            let sandbox =
                ChronoVmOpenHumanSandbox::new(self.state.engine.clone_for_parallel());
            let ckpt = ckpt_id.to_string();
            let trial = trial_name.clone();
            let cmd = command.to_string();
            set.spawn(async move {
                let forked = sandbox
                    .fork_from_checkpoint(&ckpt, &trial, vcpus, mem_mib)
                    .await;
                let sandbox_id = match forked {
                    Ok(id) => Some(id),
                    Err(e) => {
                        return FanoutBranchOutcome {
                            trial_name: trial,
                            sandbox_id: None,
                            outcome: None,
                            error: Some(e),
                        };
                    }
                };
                match sandbox.run_skill(&trial, &cmd, None, timeout_secs).await {
                    Ok(outcome) => FanoutBranchOutcome {
                        trial_name: trial,
                        sandbox_id,
                        outcome: Some(outcome),
                        error: None,
                    },
                    Err(e) => FanoutBranchOutcome {
                        trial_name: trial,
                        sandbox_id,
                        outcome: None,
                        error: Some(e),
                    },
                }
            });
        }
        set
    }
}

#[async_trait]
impl OpenHumanSandbox for ChronoVmOpenHumanSandbox {
    async fn create_skill_sandbox(&self, spec: &SkillSandboxSpec) -> Result<String, Error> {
        spec.validate()?;
        let template = self.state.engine.config().template.clone();
        let sandbox_id = self
            .state
            .engine
            .create_registered_sandbox(&spec.name, &template, spec.vcpus, spec.mem_mib)
            .await?;
        tracing::info!(
            "provisioned skill sandbox {} for trial {} (reason: {})",
            sandbox_id,
            spec.name,
            spec.reason.as_str()
        );
        Ok(sandbox_id)
    }

    async fn upload_file(&self, trial_name: &str, path: &str, bytes: &[u8]) -> Result<(), Error> {
        if path.trim().is_empty() {
            return Err(Error::Invalid("upload path must not be empty".to_string()));
        }
        let sandbox_id = self.state.engine.resolve_sandbox_id(trial_name).await;
        self.state
            .engine
            .write_file_bytes(&sandbox_id, path, bytes, None)
            .await
    }

    async fn download_file(&self, trial_name: &str, path: &str) -> Result<Vec<u8>, Error> {
        if path.trim().is_empty() {
            return Err(Error::Invalid("download path must not be empty".to_string()));
        }
        let sandbox_id = self.state.engine.resolve_sandbox_id(trial_name).await;
        self.state.engine.read_file_bytes(&sandbox_id, path, None).await
    }

    async fn run_skill(
        &self,
        trial_name: &str,
        command: &str,
        cwd: Option<&str>,
        timeout_secs: Option<u64>,
    ) -> Result<SkillRunOutcome, Error> {
        if command.trim().is_empty() {
            return Err(Error::Invalid("skill command must not be empty".to_string()));
        }
        let sandbox_id = self.state.engine.resolve_sandbox_id(trial_name).await;
        let out = self
            .state
            .engine
            .exec_in(&sandbox_id, command, cwd, timeout_secs)
            .await?;
        Ok(SkillRunOutcome {
            trial_name: trial_name.to_string(),
            sandbox_id,
            reason: OffloadReason::ExplicitPolicy,
            exit_code: out.exit_code,
            stdout: out.stdout,
            stderr: out.stderr,
            checkpoint_id: None,
        })
    }

    async fn checkpoint(&self, trial_name: &str) -> Result<String, Error> {
        let sandbox_id = self.state.engine.resolve_sandbox_id(trial_name).await;
        let ckpt_id = self.state.engine.checkpoint_sandbox(&sandbox_id).await?;
        self.remember_checkpoint(trial_name, &ckpt_id).await;
        tracing::debug!("checkpointed skill sandbox {trial_name} as {ckpt_id}");
        Ok(ckpt_id)
    }

    async fn fork_from_checkpoint(
        &self,
        ckpt_id: &str,
        new_trial_name: &str,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<String, Error> {
        if ckpt_id.trim().is_empty() {
            return Err(Error::Invalid("checkpoint id must not be empty".to_string()));
        }
        if new_trial_name.trim().is_empty() {
            return Err(Error::Invalid("new trial name must not be empty".to_string()));
        }
        if vcpus == 0 || mem_mib == 0 {
            return Err(Error::Invalid("vcpus and mem_mib must be > 0".to_string()));
        }
        let sandbox_id = self
            .state
            .engine
            .fork_registered_sandbox(ckpt_id, new_trial_name, vcpus, mem_mib)
            .await?;
        tracing::info!("forked skill sandbox from {ckpt_id} as {new_trial_name}");
        Ok(sandbox_id)
    }

    async fn sleep(&self, trial_name: &str) -> Result<(), Error> {
        let sandbox_id = self.state.engine.resolve_sandbox_id(trial_name).await;
        self.state.engine.sleep_sandbox(&sandbox_id).await?;
        tracing::debug!("slept skill sandbox {trial_name} at $0/hr");
        Ok(())
    }

    async fn wake(&self, trial_name: &str) -> Result<(), Error> {
        let sandbox_id = self.state.engine.resolve_sandbox_id(trial_name).await;
        self.state.engine.wake_sandbox(&sandbox_id).await?;
        tracing::debug!("woke skill sandbox {trial_name}");
        Ok(())
    }

    async fn destroy(&self, trial_name: &str) -> Result<(), Error> {
        self.state.engine.destroy_registered_sandbox(trial_name).await?;
        self.state.checkpoints.write().await.remove(trial_name);
        tracing::debug!("destroyed skill sandbox {trial_name}");
        Ok(())
    }
}