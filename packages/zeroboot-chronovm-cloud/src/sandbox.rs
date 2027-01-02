//! Zeroboot hybrid local/cloud CoW sandbox domain abstractions.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::error::Error;

/// Specification for a Zeroboot CoW VM sandbox (local or cloud).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZerobootVmSpec {
    /// Logical VM name.
    pub name: String,
    /// Template or checkpoint id.
    pub template: String,
    /// vCPU count.
    pub vcpus: u32,
    /// Memory in MiB.
    pub mem_mib: u32,
    /// Working directory inside the VM.
    pub cwd: String,
    /// Environment variables to inject.
    pub env: HashMap<String, String>,
}

impl ZerobootVmSpec {
    /// Build a minimal spec with conservative defaults.
    #[must_use]
    pub fn lightweight(name: impl Into<String>, template: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            template: template.into(),
            vcpus: 1,
            mem_mib: 512,
            cwd: "/workspace".to_string(),
            env: HashMap::new(),
        }
    }

    /// Validate spec fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.name.trim().is_empty() {
            return Err(Error::Invalid("name must not be empty".to_string()));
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
        if self.cwd.trim().is_empty() {
            return Err(Error::Invalid("cwd must not be empty".to_string()));
        }
        Ok(())
    }

    /// Add an environment variable.
    #[must_use]
    pub fn with_env(mut self, key: impl Into<String>, val: impl Into<String>) -> Self {
        self.env.insert(key.into(), val.into());
        self
    }
}

/// Where a Zeroboot CoW sandbox runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverflowDecision {
    /// Run on the local Zeroboot CoW host.
    #[serde(rename = "local_zeroboot")]
    LocalZeroboot,
    /// Offload to ChronoVM cloud burst.
    #[serde(rename = "chronovm_cloud_burst")]
    ChronoVmCloudBurst,
}

impl OverflowDecision {
    /// Whether this decision routes to ChronoVM cloud.
    #[must_use]
    pub const fn is_cloud(self) -> bool {
        matches!(self, Self::ChronoVmCloudBurst)
    }

    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LocalZeroboot => "local_zeroboot",
            Self::ChronoVmCloudBurst => "chronovm_cloud_burst",
        }
    }
}

/// Why a sandbox was routed to a particular location.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverflowReason {
    /// vCPU demand exceeds local host capacity.
    VcpuCapacityExceeded,
    /// Memory demand exceeds local host capacity.
    MemCapacityExceeded,
    /// Parallel CoW fork fanout exceeds local swarm limit.
    SwarmFanoutExceeded,
    /// Explicit burst mode requested.
    BurstModeRequested,
    /// Explicit cloud-only override.
    CloudOnlyOverride,
    /// Stays local (no overflow reason).
    StaysLocal,
}

impl OverflowReason {
    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::VcpuCapacityExceeded => "vcpu_capacity_exceeded",
            Self::MemCapacityExceeded => "mem_capacity_exceeded",
            Self::SwarmFanoutExceeded => "swarm_fanout_exceeded",
            Self::BurstModeRequested => "burst_mode_requested",
            Self::CloudOnlyOverride => "cloud_only_override",
            Self::StaysLocal => "stays_local",
        }
    }
}

/// Policy configuration for the deterministic overflow router.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct OverflowPolicy {
    /// Offload any sandbox requesting more than this many vCPUs (0 disables).
    pub max_local_vcpus: u32,
    /// Offload any sandbox requesting more than this many MiB (0 disables).
    pub max_local_mem_mib: u32,
    /// Offload CoW fork batches with more than this many parallel members (0 disables).
    pub max_local_swarm_fanout: u32,
    /// Always offload when burst mode is explicitly requested.
    pub offload_burst_mode: bool,
    /// Always offload when cloud-only override is set.
    pub offload_cloud_only: bool,
}

impl Default for OverflowPolicy {
    /// Conservative default: offload multi-vCPU, high-memory, large fanout, burst/cloud-only.
    fn default() -> Self {
        Self {
            max_local_vcpus: 4,
            max_local_mem_mib: 8192,
            max_local_swarm_fanout: 8,
            offload_burst_mode: true,
            offload_cloud_only: true,
        }
    }
}

impl OverflowPolicy {
    /// Policy that keeps every sandbox local.
    #[must_use]
    pub const fn never_overflow() -> Self {
        Self {
            max_local_vcpus: 0,
            max_local_mem_mib: 0,
            max_local_swarm_fanout: 0,
            offload_burst_mode: false,
            offload_cloud_only: false,
        }
    }

    /// Policy that offloads every sandbox.
    #[must_use]
    pub const fn always_overflow() -> Self {
        Self {
            max_local_vcpus: 0,
            max_local_mem_mib: 0,
            max_local_swarm_fanout: 0,
            offload_burst_mode: true,
            offload_cloud_only: true,
        }
    }

    /// Deterministic overflow router: decide where a sandbox runs, with exact reason.
    ///
    /// Priority (first match wins):
    /// 1. Cloud-only override (when enabled)
    /// 2. Burst mode requested (when enabled)
    /// 3. Swarm fanout exceeds local limit (when nonzero)
    /// 4. vCPU demand exceeds local ceiling (when nonzero)
    /// 5. Memory demand exceeds local ceiling (when nonzero)
    #[must_use]
    pub fn decide(
        &self,
        spec: &ZerobootVmSpec,
        burst_mode: bool,
        cloud_only: bool,
        swarm_fanout: Option<usize>,
    ) -> OverflowDecisionResult {
        if self.offload_cloud_only && cloud_only {
            return OverflowDecisionResult::cloud(OverflowReason::CloudOnlyOverride);
        }
        if self.offload_burst_mode && burst_mode {
            return OverflowDecisionResult::cloud(OverflowReason::BurstModeRequested);
        }
        if self.max_local_swarm_fanout > 0 {
            if let Some(fanout) = swarm_fanout {
                if fanout > self.max_local_swarm_fanout as usize {
                    return OverflowDecisionResult::cloud(OverflowReason::SwarmFanoutExceeded);
                }
            }
        }
        if self.max_local_vcpus > 0 && spec.vcpus > self.max_local_vcpus {
            return OverflowDecisionResult::cloud(OverflowReason::VcpuCapacityExceeded);
        }
        if self.max_local_mem_mib > 0 && spec.mem_mib > self.max_local_mem_mib {
            return OverflowDecisionResult::cloud(OverflowReason::MemCapacityExceeded);
        }
        OverflowDecisionResult::local(OverflowReason::StaysLocal)
    }
}

/// Result of routing a sandbox against an [`OverflowPolicy`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct OverflowDecisionResult {
    /// Chosen execution location.
    pub decision: OverflowDecision,
    /// Why this decision was made.
    pub reason: OverflowReason,
}

impl OverflowDecisionResult {
    fn cloud(reason: OverflowReason) -> Self {
        Self {
            decision: OverflowDecision::ChronoVmCloudBurst,
            reason,
        }
    }

    fn local(reason: OverflowReason) -> Self {
        Self {
            decision: OverflowDecision::LocalZeroboot,
            reason,
        }
    }

    /// True when the sandbox should run on ChronoVM cloud.
    #[must_use]
    pub fn should_overflow(&self) -> bool {
        self.decision.is_cloud()
    }
}

/// A batch of parallel CoW forks from a checkpoint.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CowForkBatch {
    /// Checkpoint id to fork from.
    pub checkpoint_id: String,
    /// Logical names for the forked VMs.
    pub fork_names: Vec<String>,
    /// vCPU count for each fork.
    pub vcpus: u32,
    /// Memory (MiB) for each fork.
    pub mem_mib: u32,
}

impl CowForkBatch {
    /// Build a fork batch with explicit parameters.
    #[must_use]
    pub fn new(
        checkpoint_id: impl Into<String>,
        fork_names: Vec<String>,
        vcpus: u32,
        mem_mib: u32,
    ) -> Self {
        Self {
            checkpoint_id: checkpoint_id.into(),
            fork_names,
            vcpus,
            mem_mib,
        }
    }

    /// Validate batch fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.checkpoint_id.trim().is_empty() {
            return Err(Error::Invalid("checkpoint_id must not be empty".to_string()));
        }
        if self.fork_names.is_empty() {
            return Err(Error::Invalid("fork_names must not be empty".to_string()));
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

/// Outcome of forking one CoW sandbox from a batch.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CowBranchResult {
    /// Logical VM name.
    pub name: String,
    /// Concrete ChronoVM sandbox id.
    pub sandbox_id: String,
    /// Whether the fork succeeded.
    pub success: bool,
    /// Error message if fork failed.
    pub error: Option<String>,
}

impl CowBranchResult {
    /// Build a successful fork result.
    #[must_use]
    pub fn ok(name: impl Into<String>, sandbox_id: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            sandbox_id: sandbox_id.into(),
            success: true,
            error: None,
        }
    }

    /// Build a failed fork result.
    #[must_use]
    pub fn err(name: impl Into<String>, error: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            sandbox_id: String::new(),
            success: false,
            error: Some(error.into()),
        }
    }
}

/// State of a Zeroboot CoW sandbox on ChronoVM.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZerobootInstanceState {
    /// Instance is provisioned and ready.
    #[serde(rename = "ready")]
    Ready,
    /// Instance is idle at `$0/hr`.
    #[serde(rename = "frozen")]
    Frozen,
    /// Instance has been terminated.
    #[serde(rename = "terminated")]
    Terminated,
}

impl ZerobootInstanceState {
    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Frozen => "frozen",
            Self::Terminated => "terminated",
        }
    }
}

/// A provisioned Zeroboot CoW sandbox on ChronoVM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ZerobootInstance {
    /// Logical instance id.
    pub instance_id: String,
    /// Concrete ChronoVM sandbox id.
    pub sandbox_id: String,
    /// Template or checkpoint id.
    pub template: String,
    /// Current state.
    pub state: ZerobootInstanceState,
}

impl ZerobootInstance {
    /// True when the instance is ready for exec or fork.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        matches!(self.state, ZerobootInstanceState::Ready)
    }

    /// True when the instance is frozen and can be thawed.
    #[must_use]
    pub fn is_frozen(&self) -> bool {
        matches!(self.state, ZerobootInstanceState::Frozen)
    }
}

/// Trait for Zeroboot cloud overflow providers.
#[async_trait::async_trait]
pub trait ZerobootCloudProvider: Send + Sync {
    /// Boot a VM from a template or checkpoint and return its concrete sandbox id.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn boot_template(&self, spec: &ZerobootVmSpec) -> Result<String, Error>;

    /// Execute a command in a VM, honoring cwd and env, returning clean stdout.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn exec_in_vm(&self, instance_id: &str, command: &str) -> Result<String, Error>;

    /// Upload bytes into a VM.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn upload_file(&self, instance_id: &str, path: &str, bytes: &[u8]) -> Result<(), Error>;

    /// Download bytes from a VM.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn download_file(&self, instance_id: &str, path: &str) -> Result<Vec<u8>, Error>;

    /// Checkpoint a VM (Merkle CoW) and return the checkpoint id.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn capture_cow_base(&self, instance_id: &str) -> Result<String, Error>;

    /// Fork N parallel CoW clones from a checkpoint.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn fork_cow_batch(&self, batch: &CowForkBatch) -> Result<Vec<CowBranchResult>, Error>;

    /// Freeze an idle VM at `$0/hr`.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn freeze_idle(&self, instance_id: &str) -> Result<(), Error>;

    /// Thaw a frozen VM.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn thaw_vm(&self, instance_id: &str) -> Result<(), Error>;

    /// Destroy a VM idempotently.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn destroy_vm(&self, instance_id: &str) -> Result<(), Error>;

    /// Destroy all tracked VMs; returns the first error, if any.
    ///
    /// # Errors
    /// Returns the first destroy error encountered.
    async fn destroy_all(&self) -> Result<(), Error>;
}