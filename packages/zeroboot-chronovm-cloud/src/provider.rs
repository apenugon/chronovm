//! Zeroboot cloud overflow provider: trait implementation and lifecycle.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use tokio::sync::RwLock;

use crate::engine::ChronoVmEngine;
use crate::error::Error;
use crate::sandbox::{
    CowBranchResult, CowForkBatch, ZerobootCloudProvider, ZerobootInstance, ZerobootInstanceState,
    ZerobootVmSpec,
};

/// Shared, `Arc`-able state for [`ChronoVmZerobootCloud`].
#[derive(Debug)]
struct ProviderState {
    engine: ChronoVmEngine,
    instances: RwLock<HashMap<String, ZerobootInstance>>,
    specs: RwLock<HashMap<String, ZerobootVmSpec>>,
    checkpoints: RwLock<HashMap<String, String>>,
}

/// Concrete Zeroboot cloud overflow provider backed by ChronoVM.
#[derive(Debug, Clone)]
pub struct ChronoVmZerobootCloud {
    state: Arc<ProviderState>,
}

impl ChronoVmZerobootCloud {
    /// Build from engine.
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self {
            state: Arc::new(ProviderState {
                engine,
                instances: RwLock::new(HashMap::new()),
                specs: RwLock::new(HashMap::new()),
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

    /// Track an instance with a given state.
    async fn track_instance(
        &self,
        instance_id: &str,
        sandbox_id: &str,
        template: &str,
        state: ZerobootInstanceState,
    ) {
        let inst = ZerobootInstance {
            instance_id: instance_id.to_string(),
            sandbox_id: sandbox_id.to_string(),
            template: template.to_string(),
            state,
        };
        self.state
            .instances
            .write()
            .await
            .insert(instance_id.to_string(), inst);
    }

    /// Retrieve a tracked instance.
    #[must_use]
    pub async fn get_instance(&self, instance_id: &str) -> Option<ZerobootInstance> {
        self.state.instances.read().await.get(instance_id).cloned()
    }

    /// Most recent checkpoint id for an instance, if any.
    #[must_use]
    pub async fn last_checkpoint_id(&self, instance_id: &str) -> Option<String> {
        self.state.checkpoints.read().await.get(instance_id).cloned()
    }

    async fn remember_checkpoint(&self, instance_id: &str, ckpt_id: &str) {
        self.state
            .checkpoints
            .write()
            .await
            .insert(instance_id.to_string(), ckpt_id.to_string());
    }
}

#[async_trait]
impl ZerobootCloudProvider for ChronoVmZerobootCloud {
    async fn boot_template(&self, spec: &ZerobootVmSpec) -> Result<String, Error> {
        spec.validate()?;
        let sandbox_id = self
            .state
            .engine
            .create_registered_sandbox(&spec.name, &spec.template, spec.vcpus, spec.mem_mib)
            .await?;
        self.track_instance(&spec.name, &sandbox_id, &spec.template, ZerobootInstanceState::Ready)
            .await;
        self.state
            .specs
            .write()
            .await
            .insert(spec.name.clone(), spec.clone());
        tracing::info!("booted Zeroboot instance {} on {}", spec.name, sandbox_id);
        Ok(sandbox_id)
    }

    async fn exec_in_vm(&self, instance_id: &str, command: &str) -> Result<String, Error> {
        if command.trim().is_empty() {
            return Err(Error::Invalid("command must not be empty".to_string()));
        }
        let exists = self.state.instances.read().await.contains_key(instance_id);
        if !exists {
            return Err(Error::Invalid(format!("unknown instance: {instance_id}")));
        }
        let spec = self.state.specs.read().await.get(instance_id).cloned();

        let sandbox_id = self.state.engine.resolve_sandbox_id(instance_id).await;
        let cwd = spec.as_ref().map(|s| s.cwd.as_str());
        let env = spec.as_ref().filter(|s| !s.env.is_empty()).map(|s| &s.env);
        let out = self
            .state
            .engine
            .exec_in(&sandbox_id, command, cwd, env, None)
            .await?;
        if out.exit_code != 0 {
            return Err(Error::Process(format!(
                "exec exited {}: {}",
                out.exit_code,
                out.stderr.trim()
            )));
        }
        Ok(out.stdout.trim().to_string())
    }

    async fn upload_file(&self, instance_id: &str, path: &str, bytes: &[u8]) -> Result<(), Error> {
        if path.trim().is_empty() {
            return Err(Error::Invalid("path must not be empty".to_string()));
        }
        let sandbox_id = self.state.engine.resolve_sandbox_id(instance_id).await;
        self.state
            .engine
            .write_file_bytes(&sandbox_id, path, bytes, None)
            .await
    }

    async fn download_file(&self, instance_id: &str, path: &str) -> Result<Vec<u8>, Error> {
        if path.trim().is_empty() {
            return Err(Error::Invalid("path must not be empty".to_string()));
        }
        let sandbox_id = self.state.engine.resolve_sandbox_id(instance_id).await;
        self.state.engine.read_file_bytes(&sandbox_id, path, None).await
    }

    async fn capture_cow_base(&self, instance_id: &str) -> Result<String, Error> {
        let sandbox_id = self.state.engine.resolve_sandbox_id(instance_id).await;
        let ckpt_id = self.state.engine.checkpoint_sandbox(&sandbox_id).await?;
        self.remember_checkpoint(instance_id, &ckpt_id).await;
        tracing::debug!("checkpointed instance {instance_id} as {ckpt_id}");
        Ok(ckpt_id)
    }

    async fn fork_cow_batch(&self, batch: &CowForkBatch) -> Result<Vec<CowBranchResult>, Error> {
        batch.validate()?;

        let mut results = Vec::with_capacity(batch.fork_names.len());
        let mut first_err: Option<Error> = None;

        for name in &batch.fork_names {
            let engine = self.state.engine.clone_for_parallel();
            let sandbox_id = engine
                .fork_registered_sandbox(&batch.checkpoint_id, name, batch.vcpus, batch.mem_mib)
                .await;
            match sandbox_id {
                Ok(id) => {
                    self.state.engine.register_sandbox(name, id.clone()).await;
                    self.track_instance(name, &id, &batch.checkpoint_id, ZerobootInstanceState::Ready)
                        .await;
                    results.push(CowBranchResult::ok(name, id));
                }
                Err(e) => {
                    let msg = e.to_string();
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                    results.push(CowBranchResult::err(name, msg));
                }
            }
        }

        match first_err {
            Some(e) if results.iter().all(|r| !r.success) => Err(Error::ForkBatch(e.to_string())),
            _ => Ok(results),
        }
    }

    async fn freeze_idle(&self, instance_id: &str) -> Result<(), Error> {
        let sandbox_id = self.state.engine.resolve_sandbox_id(instance_id).await;
        self.state.engine.sleep_sandbox(&sandbox_id).await?;
        if let Some(inst) = self.state.instances.write().await.get_mut(instance_id) {
            inst.state = ZerobootInstanceState::Frozen;
        }
        tracing::debug!("froze instance {instance_id} at $0/hr");
        Ok(())
    }

    async fn thaw_vm(&self, instance_id: &str) -> Result<(), Error> {
        let sandbox_id = self.state.engine.resolve_sandbox_id(instance_id).await;
        self.state.engine.wake_sandbox(&sandbox_id).await?;
        if let Some(inst) = self.state.instances.write().await.get_mut(instance_id) {
            inst.state = ZerobootInstanceState::Ready;
        }
        tracing::debug!("thawed instance {instance_id}");
        Ok(())
    }

    async fn destroy_vm(&self, instance_id: &str) -> Result<(), Error> {
        self.state.engine.destroy_registered_sandbox(instance_id).await?;
        if let Some(inst) = self.state.instances.write().await.get_mut(instance_id) {
            inst.state = ZerobootInstanceState::Terminated;
        }
        self.state.checkpoints.write().await.remove(instance_id);
        self.state.specs.write().await.remove(instance_id);
        tracing::debug!("destroyed instance {instance_id}");
        Ok(())
    }

    async fn destroy_all(&self) -> Result<(), Error> {
        self.state.engine.destroy_all_sandboxes().await?;
        let mut instances = self.state.instances.write().await;
        for inst in instances.values_mut() {
            inst.state = ZerobootInstanceState::Terminated;
        }
        self.state.checkpoints.write().await.clear();
        self.state.specs.write().await.clear();
        Ok(())
    }
}