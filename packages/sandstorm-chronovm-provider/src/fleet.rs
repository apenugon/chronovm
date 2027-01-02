//! Sandstorm fleet provider: quotas, placement routing, instances, and lifecycle.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use crate::client::{DEFAULT_MEM_MIB, DEFAULT_VCPUS};
use crate::engine::ChronoVmEngine;
use crate::error::Error;

/// Resource quota for a Sandstorm fleet instance.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SandboxQuota {
    /// vCPU count.
    pub vcpus: u32,
    /// Memory in MiB.
    pub mem_mib: u32,
    /// Wall-clock timeout in seconds.
    pub timeout_secs: u64,
    /// Maximum parallel CoW forks from this instance.
    pub max_concurrent_forks: u32,
}

impl SandboxQuota {
    /// Conservative default: 2 vCPUs, 2 GiB, 60s timeout, 8 forks.
    #[must_use]
    pub const fn default() -> Self {
        Self {
            vcpus: DEFAULT_VCPUS,
            mem_mib: DEFAULT_MEM_MIB,
            timeout_secs: 60,
            max_concurrent_forks: 8,
        }
    }

    /// Validate quota fields.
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
        if self.timeout_secs == 0 {
            return Err(Error::Invalid("timeout_secs must be > 0".to_string()));
        }
        if self.max_concurrent_forks == 0 {
            return Err(Error::Invalid("max_concurrent_forks must be > 0".to_string()));
        }
        Ok(())
    }
}

/// Where a Sandstorm instance runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FleetPlacement {
    /// Run on the local host or a trusted VPS.
    #[serde(rename = "local_host")]
    LocalHost,
    /// Offload into a hardware-isolated ChronoVM Linux 6.12 KVM microVM.
    #[serde(rename = "chronovm_burst")]
    ChronoVmBurst,
}

impl FleetPlacement {
    /// Whether this placement runs on a KVM microVM.
    #[must_use]
    pub const fn is_microvm(self) -> bool {
        matches!(self, Self::ChronoVmBurst)
    }

    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LocalHost => "local_host",
            Self::ChronoVmBurst => "chronovm_burst",
        }
    }
}

/// Why an instance was placed on a particular fleet location.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlacementReason {
    /// Instance is untrusted or sandboxed.
    UntrustedWorkload,
    /// Burst build / parallel compile fanout.
    BurstWorkload,
    /// Headless browser automation.
    BrowserAutomation,
    /// vCPU demand beyond local ceiling.
    VcpuCeilingExceeded,
    /// Memory demand beyond local ceiling.
    MemoryCeilingExceeded,
    /// Explicit override.
    OperatorOverride,
    /// Instance stays local (no offload reason).
    StaysLocal,
}

impl PlacementReason {
    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UntrustedWorkload => "untrusted_workload",
            Self::BurstWorkload => "burst_workload",
            Self::BrowserAutomation => "browser_automation",
            Self::VcpuCeilingExceeded => "vcpu_ceiling_exceeded",
            Self::MemoryCeilingExceeded => "memory_ceiling_exceeded",
            Self::OperatorOverride => "operator_override",
            Self::StaysLocal => "stays_local",
        }
    }
}

/// Configuration for the deterministic fleet placement router.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PlacementRouter {
    /// Offload instances whose trust tier is `>=` this threshold (0..=100).
    pub offload_at_or_above_trust_tier: u8,
    /// Always offload instances flagged `requires_isolation`.
    pub offload_isolation_required: bool,
    /// Always offload burst builds.
    pub offload_burst_builds: bool,
    /// Always offload browser automation.
    pub offload_browser_tasks: bool,
    /// Hard-offload any instance needing more than this many vCPUs (0 disables).
    pub max_local_vcpus: u32,
    /// Hard-offload any instance needing more than this many MiB (0 disables).
    pub max_local_mem_mib: u32,
}

impl Default for PlacementRouter {
    /// Conservative default: offload untrusted, burst, browser, multi-vCPU/mem workloads.
    fn default() -> Self {
        Self {
            offload_at_or_above_trust_tier: 50,
            offload_isolation_required: true,
            offload_burst_builds: true,
            offload_browser_tasks: true,
            max_local_vcpus: 2,
            max_local_mem_mib: 4096,
        }
    }
}

impl PlacementRouter {
    /// Policy that keeps every instance local.
    #[must_use]
    pub const fn never_offload() -> Self {
        Self {
            offload_at_or_above_trust_tier: u8::MAX,
            offload_isolation_required: false,
            offload_burst_builds: false,
            offload_browser_tasks: false,
            max_local_vcpus: 0,
            max_local_mem_mib: 0,
        }
    }

    /// Policy that offloads every instance.
    #[must_use]
    pub const fn always_offload() -> Self {
        Self {
            offload_at_or_above_trust_tier: 0,
            offload_isolation_required: true,
            offload_burst_builds: true,
            offload_browser_tasks: true,
            max_local_vcpus: 0,
            max_local_mem_mib: 0,
        }
    }

    /// Deterministic router: decide where an instance runs, with exact reason.
    ///
    /// Priority (first match wins):
    /// 1. `requires_isolation` flag (when enabled)
    /// 2. trust tier at/above threshold
    /// 3. burst build
    /// 4. browser task
    /// 5. vCPU demand beyond ceiling (when nonzero)
    /// 6. memory demand beyond ceiling (when nonzero)
    #[must_use]
    pub fn decide(&self, instance: &InstanceDescriptor) -> PlacementDecision {
        if self.offload_isolation_required && instance.requires_isolation {
            return PlacementDecision::offload(PlacementReason::UntrustedWorkload, instance);
        }
        if instance.trust_tier >= self.offload_at_or_above_trust_tier {
            return PlacementDecision::offload(PlacementReason::UntrustedWorkload, instance);
        }
        if self.offload_burst_builds && instance.is_burst_build {
            return PlacementDecision::offload(PlacementReason::BurstWorkload, instance);
        }
        if self.offload_browser_tasks && instance.is_browser_task {
            return PlacementDecision::offload(PlacementReason::BrowserAutomation, instance);
        }
        if self.max_local_vcpus > 0 && instance.min_vcpus > self.max_local_vcpus {
            return PlacementDecision::offload(PlacementReason::VcpuCeilingExceeded, instance);
        }
        if self.max_local_mem_mib > 0 && instance.min_mem_mib > self.max_local_mem_mib {
            return PlacementDecision::offload(PlacementReason::MemoryCeilingExceeded, instance);
        }
        PlacementDecision::local(instance)
    }
}

/// A single Sandstorm instance to route.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct InstanceDescriptor {
    /// Logical instance name.
    pub name: String,
    /// Trust tier: 0 (fully trusted, first-party) .. 100 (untrusted).
    pub trust_tier: u8,
    /// Whether the instance needs KVM hardware isolation.
    pub requires_isolation: bool,
    /// Whether the instance is a burst build / parallel compile fanout.
    pub is_burst_build: bool,
    /// Whether the instance drives a headless browser.
    pub is_browser_task: bool,
    /// Minimum vCPUs the instance needs.
    pub min_vcpus: u32,
    /// Minimum memory (MiB) the instance needs.
    pub min_mem_mib: u32,
}

impl InstanceDescriptor {
    /// Build a minimal descriptor for a trusted, lightweight instance.
    #[must_use]
    pub fn lightweight(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            trust_tier: 0,
            requires_isolation: false,
            is_burst_build: false,
            is_browser_task: false,
            min_vcpus: 1,
            min_mem_mib: 512,
        }
    }
}

/// Result of routing an instance against a [`PlacementRouter`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PlacementDecision {
    /// Chosen execution location.
    pub location: FleetPlacement,
    /// Why this decision was made.
    pub reason: PlacementReason,
    /// vCPUs to request when offloaded.
    pub vcpus: u32,
    /// Memory (MiB) to request when offloaded.
    pub mem_mib: u32,
}

impl PlacementDecision {
    /// Clamp instance-declared resource minimums into sane sizing.
    fn sizing_for(instance: &InstanceDescriptor) -> (u32, u32) {
        let vcpus = instance.min_vcpus.max(1);
        let mem_mib = instance.min_mem_mib.max(512);
        (vcpus, mem_mib)
    }

    fn offload(reason: PlacementReason, instance: &InstanceDescriptor) -> Self {
        let (vcpus, mem_mib) = Self::sizing_for(instance);
        Self {
            location: FleetPlacement::ChronoVmBurst,
            reason,
            vcpus,
            mem_mib,
        }
    }

    fn local(instance: &InstanceDescriptor) -> Self {
        let (vcpus, mem_mib) = Self::sizing_for(instance);
        Self {
            location: FleetPlacement::LocalHost,
            reason: PlacementReason::StaysLocal,
            vcpus,
            mem_mib,
        }
    }

    /// True when the instance should run on ChronoVM.
    #[must_use]
    pub fn should_offload(&self) -> bool {
        self.location.is_microvm()
    }
}

/// State of a Sandstorm instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstanceState {
    /// Instance is provisioned and ready.
    #[serde(rename = "ready")]
    Ready,
    /// Instance is idle at `$0/hr`.
    #[serde(rename = "hibernated")]
    Hibernated,
    /// Instance is being terminated.
    #[serde(rename = "terminating")]
    Terminating,
    /// Instance has been terminated.
    #[serde(rename = "terminated")]
    Terminated,
}

impl InstanceState {
    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Hibernated => "hibernated",
            Self::Terminating => "terminating",
            Self::Terminated => "terminated",
        }
    }
}

/// A provisioned Sandstorm instance on ChronoVM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SandstormInstance {
    /// Logical instance id.
    pub instance_id: String,
    /// Concrete ChronoVM sandbox id.
    pub sandbox_id: String,
    /// Template or checkpoint id.
    pub template: String,
    /// Current state.
    pub state: InstanceState,
}

impl SandstormInstance {
    /// True when the instance is ready for exec or snapshot.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        matches!(self.state, InstanceState::Ready)
    }

    /// True when the instance is hibernated and can be resumed.
    #[must_use]
    pub fn is_hibernated(&self) -> bool {
        matches!(self.state, InstanceState::Hibernated)
    }
}

/// Trait for Sandstorm fleet providers.
#[async_trait]
pub trait SandstormProvider: Send + Sync {
    /// Provision a fleet instance and return its concrete sandbox id.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn provision(&self, instance_id: &str, quota: &SandboxQuota) -> Result<String, Error>;

    /// Execute a command on an instance, returning clean stdout and exit code.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn exec(&self, instance_id: &str, command: &str) -> Result<String, Error>;

    /// Upload bytes into the instance.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn put_artifact(&self, instance_id: &str, path: &str, bytes: &[u8]) -> Result<(), Error>;

    /// Download bytes from the instance.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn get_artifact(&self, instance_id: &str, path: &str) -> Result<Vec<u8>, Error>;

    /// Snapshot the instance (Merkle CoW) and return the checkpoint id.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn snapshot_instance(&self, instance_id: &str) -> Result<String, Error>;

    /// Clone N parallel fleet members from a checkpoint (Merkle CoW).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn clone_fleet_cow(
        &self,
        ckpt_id: &str,
        instance_ids: &[String],
        quota: &SandboxQuota,
    ) -> Result<Vec<String>, Error>;

    /// Hibernate an instance at `$0/hr`.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn hibernate(&self, instance_id: &str) -> Result<(), Error>;

    /// Resume a hibernated instance.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn resume(&self, instance_id: &str) -> Result<(), Error>;

    /// Terminate an instance idempotently.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn terminate(&self, instance_id: &str) -> Result<(), Error>;

    /// Terminate all tracked instances; returns the first error, if any.
    ///
    /// # Errors
    /// Returns the first terminate error encountered.
    async fn terminate_all(&self) -> Result<(), Error>;
}

/// Shared, `Arc`-able state for [`ChronoVmSandstormProvider`].
#[derive(Debug)]
struct ProviderState {
    engine: ChronoVmEngine,
    instances: RwLock<HashMap<String, SandstormInstance>>,
    snapshots: RwLock<HashMap<String, String>>,
}

/// Concrete Sandstorm fleet provider backed by ChronoVM.
#[derive(Debug, Clone)]
pub struct ChronoVmSandstormProvider {
    state: Arc<ProviderState>,
}

impl ChronoVmSandstormProvider {
    /// Build from engine.
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self {
            state: Arc::new(ProviderState {
                engine,
                instances: RwLock::new(HashMap::new()),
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

    /// Track an instance with a given state.
    async fn track_instance(&self, instance_id: &str, sandbox_id: &str, template: &str, state: InstanceState) {
        let inst = SandstormInstance {
            instance_id: instance_id.to_string(),
            sandbox_id: sandbox_id.to_string(),
            template: template.to_string(),
            state,
        };
        self.state.instances.write().await.insert(instance_id.to_string(), inst);
    }

    /// Retrieve a tracked instance.
    #[must_use]
    pub async fn get_instance(&self, instance_id: &str) -> Option<SandstormInstance> {
        self.state.instances.read().await.get(instance_id).cloned()
    }

    /// Most recent snapshot id for an instance, if any.
    #[must_use]
    pub async fn last_snapshot_id(&self, instance_id: &str) -> Option<String> {
        self.state.snapshots.read().await.get(instance_id).cloned()
    }

    async fn remember_snapshot(&self, instance_id: &str, ckpt_id: &str) {
        self.state
            .snapshots
            .write()
            .await
            .insert(instance_id.to_string(), ckpt_id.to_string());
    }
}

#[async_trait]
impl SandstormProvider for ChronoVmSandstormProvider {
    async fn provision(&self, instance_id: &str, quota: &SandboxQuota) -> Result<String, Error> {
        quota.validate()?;
        if instance_id.trim().is_empty() {
            return Err(Error::Invalid("instance_id must not be empty".to_string()));
        }
        let template = self.state.engine.config().template.clone();
        let sandbox_id = self
            .state
            .engine
            .create_registered_sandbox(instance_id, &template, quota.vcpus, quota.mem_mib)
            .await?;
        self.track_instance(instance_id, &sandbox_id, &template, InstanceState::Ready)
            .await;
        tracing::info!("provisioned Sandstorm instance {instance_id} on {sandbox_id}");
        Ok(sandbox_id)
    }

    async fn exec(&self, instance_id: &str, command: &str) -> Result<String, Error> {
        if command.trim().is_empty() {
            return Err(Error::Invalid("command must not be empty".to_string()));
        }
        let sandbox_id = self.state.engine.resolve_sandbox_id(instance_id).await;
        let out = self.state.engine.exec_raw(&sandbox_id, command).await?;
        if out.exit_code != 0 {
            return Err(Error::Process(format!(
                "exec exited {}: {}",
                out.exit_code,
                out.stderr.trim()
            )));
        }
        Ok(out.stdout.trim().to_string())
    }

    async fn put_artifact(&self, instance_id: &str, path: &str, bytes: &[u8]) -> Result<(), Error> {
        if path.trim().is_empty() {
            return Err(Error::Invalid("path must not be empty".to_string()));
        }
        let sandbox_id = self.state.engine.resolve_sandbox_id(instance_id).await;
        self.state
            .engine
            .write_file_bytes(&sandbox_id, path, bytes, None)
            .await
    }

    async fn get_artifact(&self, instance_id: &str, path: &str) -> Result<Vec<u8>, Error> {
        if path.trim().is_empty() {
            return Err(Error::Invalid("path must not be empty".to_string()));
        }
        let sandbox_id = self.state.engine.resolve_sandbox_id(instance_id).await;
        self.state.engine.read_file_bytes(&sandbox_id, path, None).await
    }

    async fn snapshot_instance(&self, instance_id: &str) -> Result<String, Error> {
        let sandbox_id = self.state.engine.resolve_sandbox_id(instance_id).await;
        let ckpt_id = self.state.engine.checkpoint_sandbox(&sandbox_id).await?;
        self.remember_snapshot(instance_id, &ckpt_id).await;
        tracing::debug!("snapshotted instance {instance_id} as {ckpt_id}");
        Ok(ckpt_id)
    }

    async fn clone_fleet_cow(
        &self,
        ckpt_id: &str,
        instance_ids: &[String],
        quota: &SandboxQuota,
    ) -> Result<Vec<String>, Error> {
        quota.validate()?;
        if ckpt_id.trim().is_empty() {
            return Err(Error::Invalid("checkpoint id must not be empty".to_string()));
        }
        if instance_ids.is_empty() {
            return Err(Error::Invalid("instance_ids must not be empty".to_string()));
        }
        let template = self.state.engine.config().template.clone();
        let mut results = Vec::with_capacity(instance_ids.len());
        let mut first_err: Option<Error> = None;

        for instance_id in instance_ids {
            let engine = self.state.engine.clone_for_parallel();
            let sandbox_id = engine
                .fork_registered_sandbox(ckpt_id, instance_id, quota.vcpus, quota.mem_mib)
                .await;
            match sandbox_id {
                Ok(id) => {
                    let provider = Self::new(engine);
                    provider
                        .track_instance(instance_id, &id, &template, InstanceState::Ready)
                        .await;
                    results.push(id);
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

    async fn hibernate(&self, instance_id: &str) -> Result<(), Error> {
        let sandbox_id = self.state.engine.resolve_sandbox_id(instance_id).await;
        self.state.engine.sleep_sandbox(&sandbox_id).await?;
        if let Some(inst) = self.state.instances.write().await.get_mut(instance_id) {
            inst.state = InstanceState::Hibernated;
        }
        tracing::debug!("hibernated instance {instance_id} at $0/hr");
        Ok(())
    }

    async fn resume(&self, instance_id: &str) -> Result<(), Error> {
        let sandbox_id = self.state.engine.resolve_sandbox_id(instance_id).await;
        self.state.engine.wake_sandbox(&sandbox_id).await?;
        if let Some(inst) = self.state.instances.write().await.get_mut(instance_id) {
            inst.state = InstanceState::Ready;
        }
        tracing::debug!("resumed instance {instance_id}");
        Ok(())
    }

    async fn terminate(&self, instance_id: &str) -> Result<(), Error> {
        self.state.engine.destroy_registered_sandbox(instance_id).await?;
        if let Some(inst) = self.state.instances.write().await.get_mut(instance_id) {
            inst.state = InstanceState::Terminated;
        }
        self.state.snapshots.write().await.remove(instance_id);
        tracing::debug!("terminated instance {instance_id}");
        Ok(())
    }

    async fn terminate_all(&self) -> Result<(), Error> {
        self.state.engine.destroy_all_sandboxes().await?;
        let mut instances = self.state.instances.write().await;
        for inst in instances.values_mut() {
            inst.state = InstanceState::Terminated;
        }
        self.state.snapshots.write().await.clear();
        Ok(())
    }
}