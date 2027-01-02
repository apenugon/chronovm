//! KVM escalation routing, workload capabilities, and provider implementation.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::engine::ChronoVmEngine;
use crate::error::Error;

/// Execution tier for a Wasmer workload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionTier {
    /// Lightweight Wasm execution inside Wasmer runtime.
    Tier0Wasi,
    /// Hardware-isolated Linux KVM microVM escalation.
    Tier1KvmMicroVm,
}

impl ExecutionTier {
    /// Whether this tier runs on KVM microVM.
    #[must_use]
    pub fn is_kvm(&self) -> bool {
        matches!(self, Self::Tier1KvmMicroVm)
    }

    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tier0Wasi => "tier0_wasi",
            Self::Tier1KvmMicroVm => "tier1_kvm_micro_vm",
        }
    }
}

/// Reason to escalate a Wasm workload to KVM.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EscalationReason {
    /// Native binary execution required.
    NativeBinaryRequired,
    /// Linux kernel syscall or process primitive needed.
    KernelSyscallRequired,
    /// Multi-core SMP burst computation.
    MultiCoreSmpBurst,
    /// Persistent filesystem or checkpoint required.
    PersistentFilesystem,
    /// Explicit KVM policy override.
    ExplicitKvmPolicy,
}

impl EscalationReason {
    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NativeBinaryRequired => "native_binary_required",
            Self::KernelSyscallRequired => "kernel_syscall_required",
            Self::MultiCoreSmpBurst => "multi_core_smp_burst",
            Self::PersistentFilesystem => "persistent_filesystem",
            Self::ExplicitKvmPolicy => "explicit_kvm_policy",
        }
    }
}

/// Workload capability descriptor for routing.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WorkloadCapabilities {
    /// Requires native binary execution (not Wasm).
    pub needs_native_binary: bool,
    /// Requires Linux kernel syscall or process primitive.
    pub needs_linux_syscalls: bool,
    /// Minimum vCPU count needed.
    pub min_vcpus: u32,
    /// Minimum memory (MiB) needed.
    pub min_mem_mib: u32,
}

impl WorkloadCapabilities {
    /// Create default lightweight Wasm capabilities.
    #[must_use]
    pub fn lightweight() -> Self {
        Self {
            needs_native_binary: false,
            needs_linux_syscalls: false,
            min_vcpus: 1,
            min_mem_mib: 512,
        }
    }

    /// Pure deterministic tier router.
    ///
    /// Stays [`ExecutionTier::Tier0Wasi`] when lightweight; escalates to
    /// [`ExecutionTier::Tier1KvmMicroVm`] with the exact [`EscalationReason`]
    /// when native binary, Linux syscalls, or `min_vcpus > 1` is needed.
    #[must_use]
    pub fn decide_tier(&self) -> (ExecutionTier, Option<EscalationReason>) {
        // Priority order for escalation reasons:
        // 1. Native binary requirement
        // 2. Linux kernel syscalls
        // 3. Multi-core SMP burst
        if self.needs_native_binary {
            return (ExecutionTier::Tier1KvmMicroVm, Some(EscalationReason::NativeBinaryRequired));
        }
        if self.needs_linux_syscalls {
            return (ExecutionTier::Tier1KvmMicroVm, Some(EscalationReason::KernelSyscallRequired));
        }
        if self.min_vcpus > 1 {
            return (ExecutionTier::Tier1KvmMicroVm, Some(EscalationReason::MultiCoreSmpBurst));
        }
        (ExecutionTier::Tier0Wasi, None)
    }
}

/// Spec for provisioning a KVM microVM escalation.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EscalationSpec {
    /// Logical workload name.
    pub name: String,
    /// Template id (must be "coding-agent").
    pub template: String,
    /// vCPU count.
    pub vcpus: u32,
    /// Memory (MiB).
    pub mem_mib: u32,
    /// Reason for escalation.
    pub reason: EscalationReason,
}

impl EscalationSpec {
    /// Build a default spec with a given workload name.
    #[must_use]
    pub fn new(name: impl Into<String>, reason: EscalationReason) -> Self {
        Self {
            name: name.into(),
            template: crate::client::DEFAULT_TEMPLATE.to_string(),
            vcpus: crate::client::DEFAULT_VCPUS,
            mem_mib: crate::client::DEFAULT_MEM_MIB,
            reason,
        }
    }

    /// Validate spec fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.name.trim().is_empty() {
            return Err(Error::Invalid("workload name must not be empty".to_string()));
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

/// Receipt after executing an escalated workload.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EscalationReceipt {
    /// Logical workload name.
    pub name: String,
    /// Sandbox id.
    pub sandbox_id: String,
    /// Execution tier.
    pub tier: ExecutionTier,
    /// Reason for escalation.
    pub reason: EscalationReason,
    /// Exit code.
    pub exit_code: i32,
    /// Clean stdout.
    pub stdout: String,
    /// Raw stderr.
    pub stderr: String,
}

/// Trait for Wasmer KVM escalation providers.
#[async_trait]
pub trait WasmerKvmEscalator: Send + Sync {
    /// Provision a KVM microVM for escalation.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn provision_kvm(&self, spec: &EscalationSpec) -> Result<String, Error>;

    /// Sync a Wasm artifact into the microVM.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn sync_wasm_artifact(
        &self,
        workload_name: &str,
        path: &str,
        bytes: &[u8],
    ) -> Result<(), Error>;

    /// Read an artifact from the microVM.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn read_artifact(
        &self,
        workload_name: &str,
        path: &str,
    ) -> Result<Vec<u8>, Error>;

    /// Execute an escalated workload.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn execute_escalated(
        &self,
        workload_name: &str,
        command: &str,
        cwd: Option<&str>,
        timeout_secs: Option<u64>,
    ) -> Result<EscalationReceipt, Error>;

    /// Checkpoint the KVM microVM (Merkle CoW).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn checkpoint_kvm(&self, workload_name: &str) -> Result<String, Error>;

    /// Fork from a checkpoint.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn fork_kvm(
        &self,
        ckpt_id: &str,
        new_workload_name: &str,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<String, Error>;

    /// Sleep idle KVM at `$0/hr`.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn sleep_kvm(&self, workload_name: &str) -> Result<(), Error>;

    /// Wake a sleeping KVM.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn wake_kvm(&self, workload_name: &str) -> Result<(), Error>;

    /// Destroy a KVM microVM idempotently.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn destroy_kvm(&self, workload_name: &str) -> Result<(), Error>;
}

/// Concrete Wasmer KVM escalator implementation.
#[derive(Debug)]
pub struct ChronoVmWasmerEscalator {
    engine: std::sync::Arc<ChronoVmEngine>,
}

impl ChronoVmWasmerEscalator {
    /// Build from engine.
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self {
            engine: std::sync::Arc::new(engine),
        }
    }

    /// Build as Arc.
    #[must_use]
    pub fn arc(engine: ChronoVmEngine) -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self::new(engine))
    }

    /// Build from API key.
    ///
    /// # Errors
    /// Propagates engine build errors.
    pub fn from_api_key(api_key: impl Into<String>) -> Result<Self, Error> {
        Ok(Self::new(ChronoVmEngine::from_api_key(api_key)?))
    }

    /// Borrow engine.
    #[must_use]
    pub fn engine(&self) -> &ChronoVmEngine {
        &self.engine
    }
}

#[async_trait]
impl WasmerKvmEscalator for ChronoVmWasmerEscalator {
    async fn provision_kvm(&self, spec: &EscalationSpec) -> Result<String, Error> {
        spec.validate()?;
        let template = self.engine.config().template.clone();
        let sandbox_id = self
            .engine
            .create_registered_sandbox(&spec.name, &template, spec.vcpus, spec.mem_mib)
            .await?;
        tracing::info!(
            "provisioned KVM microVM {} for workload {} (reason: {})",
            sandbox_id,
            spec.name,
            spec.reason.as_str()
        );
        Ok(sandbox_id)
    }

    async fn sync_wasm_artifact(
        &self,
        workload_name: &str,
        path: &str,
        bytes: &[u8],
    ) -> Result<(), Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(workload_name).await;
        self.engine
            .write_file_bytes(&sandbox_id, path, bytes, None)
            .await
    }

    async fn read_artifact(
        &self,
        workload_name: &str,
        path: &str,
    ) -> Result<Vec<u8>, Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(workload_name).await;
        self.engine.read_file_bytes(&sandbox_id, path, None).await
    }

    async fn execute_escalated(
        &self,
        workload_name: &str,
        command: &str,
        cwd: Option<&str>,
        timeout_secs: Option<u64>,
    ) -> Result<EscalationReceipt, Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(workload_name).await;
        let out = self
            .engine
            .exec_in(&sandbox_id, command, cwd, timeout_secs)
            .await?;

        let (tier, reason) = WorkloadCapabilities {
            needs_native_binary: true,
            needs_linux_syscalls: false,
            min_vcpus: 1,
            min_mem_mib: 512,
        }
        .decide_tier();

        Ok(EscalationReceipt {
            name: workload_name.to_string(),
            sandbox_id,
            tier,
            reason: reason.unwrap_or(EscalationReason::ExplicitKvmPolicy),
            exit_code: out.exit_code,
            stdout: out.stdout,
            stderr: out.stderr,
        })
    }

    async fn checkpoint_kvm(&self, workload_name: &str) -> Result<String, Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(workload_name).await;
        let ckpt_id = self.engine.checkpoint_sandbox(&sandbox_id).await?;
        tracing::debug!("checkpointed KVM microVM {workload_name} as {ckpt_id}");
        Ok(ckpt_id)
    }

    async fn fork_kvm(
        &self,
        ckpt_id: &str,
        new_workload_name: &str,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<String, Error> {
        if new_workload_name.trim().is_empty() {
            return Err(Error::Invalid("new workload name must not be empty".to_string()));
        }
        if vcpus == 0 || mem_mib == 0 {
            return Err(Error::Invalid("vcpus and mem_mib must be > 0".to_string()));
        }
        let sandbox_id = self
            .engine
            .fork_registered_sandbox(ckpt_id, new_workload_name, vcpus, mem_mib)
            .await?;
        tracing::info!(
            "forked KVM microVM from {ckpt_id} as {new_workload_name}"
        );
        Ok(sandbox_id)
    }

    async fn sleep_kvm(&self, workload_name: &str) -> Result<(), Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(workload_name).await;
        self.engine.sleep_sandbox(&sandbox_id).await?;
        tracing::debug!("slept KVM microVM {workload_name} at $0/hr");
        Ok(())
    }

    async fn wake_kvm(&self, workload_name: &str) -> Result<(), Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(workload_name).await;
        self.engine.wake_sandbox(&sandbox_id).await?;
        tracing::debug!("woke KVM microVM {workload_name}");
        Ok(())
    }

    async fn destroy_kvm(&self, workload_name: &str) -> Result<(), Error> {
        self.engine.destroy_registered_sandbox(workload_name).await?;
        tracing::debug!("destroyed KVM microVM {workload_name}");
        Ok(())
    }
}