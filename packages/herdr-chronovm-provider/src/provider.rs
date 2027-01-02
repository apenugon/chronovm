//! Herdr remote provider implementation backed by ChronoVM.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;
use tracing::{debug, info};

use crate::client::ExecOutcome;
use crate::engine::ChronoVmEngine;
use crate::error::Error;

/// Pane lifecycle status modeled from Herdr upstream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PaneStatus {
    /// Active computation.
    Working,
    /// Waiting on user or external event.
    Blocked,
    /// Awake, no work.
    Idle,
    /// `$0/hr` checkpointed sleep.
    Hibernated,
    /// Destroyed.
    Stopped,
}

impl PaneStatus {
    /// Whether this state can transition to hibernation.
    #[must_use]
    pub fn can_hibernate(&self) -> bool {
        matches!(self, Self::Idle | Self::Blocked | Self::Working)
    }

    /// Whether this state can transition to wake/idle.
    #[must_use]
    pub fn can_resume(&self) -> bool {
        matches!(self, Self::Hibernated)
    }

    /// Whether this state has an active sandbox.
    #[must_use]
    pub fn is_active(&self) -> bool {
        matches!(self, Self::Working | Self::Blocked | Self::Idle | Self::Hibernated)
    }

    /// Coerce into an offline status for tests.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Blocked => "blocked",
            Self::Idle => "idle",
            Self::Hibernated => "hibernated",
            Self::Stopped => "stopped",
        }
    }
}

/// Spec for provisioning a remote pane.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RemoteMachineSpec {
    /// Logical pane name.
    pub name: String,
    /// Template id.
    pub template: String,
    /// vCPU count.
    pub vcpus: u32,
    /// Memory (MiB).
    pub mem_mib: u32,
    /// Absolute workspace directory.
    pub workspace_dir: String,
}

impl RemoteMachineSpec {
    /// Build a default spec with a given pane name.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            template: crate::client::DEFAULT_TEMPLATE.to_string(),
            vcpus: crate::client::DEFAULT_VCPUS,
            mem_mib: crate::client::DEFAULT_MEM_MIB,
            workspace_dir: crate::client::DEFAULT_WORKSPACE_DIR.to_string(),
        }
    }

    /// Validate spec fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.name.trim().is_empty() {
            return Err(Error::Invalid("pane name must not be empty".to_string()));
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
        if !self.workspace_dir.starts_with('/') {
            return Err(Error::Invalid("workspace_dir must be absolute".to_string()));
        }
        Ok(())
    }
}

/// Snapshot receipt for a pane.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PaneSnapshot {
    /// Logical pane name.
    pub pane_name: String,
    /// Sandbox id.
    pub sandbox_id: String,
    /// Checkpoint id.
    pub ckpt_id: String,
    /// Lifecycle status.
    pub status: PaneStatus,
}

/// Handoff result after fork.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HandoffBundle {
    /// Source pane.
    pub from_pane: String,
    /// Destination pane.
    pub to_pane: String,
    /// Checkpoint id used.
    pub ckpt_id: String,
    /// Destination sandbox id.
    pub sandbox_id: String,
    /// Optional note.
    pub note: Option<String>,
}

/// Trait for Herdr remote pane providers.
#[async_trait]
pub trait HerdrRemoteProvider: Send + Sync {
    /// Spawn a pane.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn spawn_pane(&self, spec: &RemoteMachineSpec) -> Result<String, Error>;
    /// Return status.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn pane_status(&self, pane_name: &str) -> Result<PaneStatus, Error>;
    /// Run in pane.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn run_in_pane(
        &self,
        pane_name: &str,
        command: &str,
        cwd: Option<&str>,
        timeout_secs: Option<u64>,
    ) -> Result<ExecOutcome, Error>;
    /// Write file.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn write_pane_file(&self, pane_name: &str, path: &str, bytes: &[u8]) -> Result<(), Error>;
    /// Read file.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn read_pane_file(&self, pane_name: &str, path: &str) -> Result<Vec<u8>, Error>;
    /// Snapshot pane.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn snapshot_pane(&self, pane_name: &str) -> Result<PaneSnapshot, Error>;
    /// Fork pane.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn fork_pane(
        &self,
        from_ckpt: &str,
        new_pane_name: &str,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<HandoffBundle, Error>;
    /// Hibernate pane.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn hibernate_idle_pane(&self, pane_name: &str) -> Result<(), Error>;
    /// Resume pane.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn resume_pane(&self, pane_name: &str) -> Result<(), Error>;
    /// Close pane.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn close_pane(&self, pane_name: &str) -> Result<(), Error>;
}

#[derive(Debug, Clone)]
struct PaneRecord {
    status: PaneStatus,
    sandbox_id: String,
    last_ckpt_id: Option<String>,
}

/// Test-only mirror of the private pane record.
#[derive(Debug, Clone)]
pub struct PaneRecordForTest {
    /// Lifecycle status.
    pub status: PaneStatus,
    /// Sandbox id.
    pub sandbox_id: String,
    /// Latest checkpoint id.
    pub last_ckpt_id: Option<String>,
}

impl From<PaneRecordForTest> for PaneRecord {
    fn from(v: PaneRecordForTest) -> Self {
        Self {
            status: v.status,
            sandbox_id: v.sandbox_id,
            last_ckpt_id: v.last_ckpt_id,
        }
    }
}

/// Concrete provider implementation.
#[derive(Debug)]
pub struct ChronoVmHerdrProvider {
    engine: Arc<ChronoVmEngine>,
    panes: Arc<RwLock<HashMap<String, PaneRecord>>>,
}

impl ChronoVmHerdrProvider {
    /// Build from engine.
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self {
            engine: Arc::new(engine),
            panes: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    /// Build as Arc.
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

    /// Borrow engine.
    #[must_use]
    pub fn engine(&self) -> &ChronoVmEngine {
        &self.engine
    }

    async fn ensure_active(&self, pane_name: &str) -> Result<PaneRecord, Error> {
        let panes = self.panes.read().await;
        panes.get(pane_name).cloned().ok_or_else(|| {
            Error::Unavailable(format!("pane {pane_name} is not registered"))
        })
    }

    async fn put_record(&self, pane_name: &str, record: PaneRecord) {
        self.panes.write().await.insert(pane_name.to_string(), record);
    }

    /// Test helper: install a local pane record without network calls.
    pub async fn put_pane_record_for_test(&self, pane_name: &str, record: PaneRecordForTest) {
        self.put_record(pane_name, record.into()).await;
    }

    async fn take_record(&self, pane_name: &str) -> Option<PaneRecord> {
        self.panes.write().await.remove(pane_name)
    }
}

#[async_trait]
impl HerdrRemoteProvider for ChronoVmHerdrProvider {
    async fn spawn_pane(&self, spec: &RemoteMachineSpec) -> Result<String, Error> {
        spec.validate()?;
        let sandbox_id = self
            .engine
            .create_registered_sandbox(
                &spec.name,
                &spec.template,
                spec.vcpus,
                spec.mem_mib,
            )
            .await?;
        let record = PaneRecord {
            status: PaneStatus::Idle,
            sandbox_id: sandbox_id.clone(),
            last_ckpt_id: None,
        };
        self.put_record(&spec.name, record).await;
        info!("spawned herdr pane {} on sandbox {sandbox_id}", spec.name);
        Ok(sandbox_id)
    }

    async fn pane_status(&self, pane_name: &str) -> Result<PaneStatus, Error> {
        let panes = self.panes.read().await;
        Ok(panes
            .get(pane_name)
            .map(|r| r.status)
            .unwrap_or(PaneStatus::Stopped))
    }

    async fn run_in_pane(
        &self,
        pane_name: &str,
        command: &str,
        cwd: Option<&str>,
        timeout_secs: Option<u64>,
    ) -> Result<ExecOutcome, Error> {
        let record = self.ensure_active(pane_name).await?;
        let out = self
            .engine
            .exec_in(&record.sandbox_id, command, cwd, timeout_secs)
            .await?;
        if out.is_success() {
            let mut panes = self.panes.write().await;
            if let Some(r) = panes.get_mut(pane_name) {
                r.status = PaneStatus::Idle;
            }
        }
        Ok(out)
    }

    async fn write_pane_file(&self, pane_name: &str, path: &str, bytes: &[u8]) -> Result<(), Error> {
        let record = self.ensure_active(pane_name).await?;
        self.engine
            .write_file_bytes(&record.sandbox_id, path, bytes, None)
            .await
    }

    async fn read_pane_file(&self, pane_name: &str, path: &str) -> Result<Vec<u8>, Error> {
        let record = self.ensure_active(pane_name).await?;
        self.engine.read_file_bytes(&record.sandbox_id, path, None).await
    }

    async fn snapshot_pane(&self, pane_name: &str) -> Result<PaneSnapshot, Error> {
        let record = self.ensure_active(pane_name).await?;
        let ckpt_id = self.engine.checkpoint_sandbox(&record.sandbox_id).await?;
        let updated = PaneRecord {
            status: PaneStatus::Idle,
            sandbox_id: record.sandbox_id.clone(),
            last_ckpt_id: Some(ckpt_id.clone()),
        };
        self.put_record(pane_name, updated).await;
        Ok(PaneSnapshot {
            pane_name: pane_name.to_string(),
            sandbox_id: record.sandbox_id,
            ckpt_id,
            status: PaneStatus::Idle,
        })
    }

    async fn fork_pane(
        &self,
        from_ckpt: &str,
        new_pane_name: &str,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<HandoffBundle, Error> {
        if new_pane_name.trim().is_empty() {
            return Err(Error::Invalid("new pane name must not be empty".to_string()));
        }
        if vcpus == 0 || mem_mib == 0 {
            return Err(Error::Invalid("vcpus and mem_mib must be > 0".to_string()));
        }
        let source = self
            .panes
            .read()
            .await
            .values()
            .find(|r| r.last_ckpt_id.as_deref() == Some(from_ckpt))
            .map(|r| r.sandbox_id.clone())
            .unwrap_or_else(|| "unknown".to_string());
        let sandbox_id = self
            .engine
            .fork_registered_sandbox(from_ckpt, new_pane_name, vcpus, mem_mib)
            .await?;
        let record = PaneRecord {
            status: PaneStatus::Idle,
            sandbox_id: sandbox_id.clone(),
            last_ckpt_id: Some(from_ckpt.to_string()),
        };
        self.put_record(new_pane_name, record).await;
        Ok(HandoffBundle {
            from_pane: source,
            to_pane: new_pane_name.to_string(),
            ckpt_id: from_ckpt.to_string(),
            sandbox_id,
            note: None,
        })
    }

    async fn hibernate_idle_pane(&self, pane_name: &str) -> Result<(), Error> {
        let record = self.ensure_active(pane_name).await?;
        if !record.status.can_hibernate() {
            return Err(Error::State(format!(
                "pane {pane_name} in {:?} cannot hibernate",
                record.status
            )));
        }
        self.engine.sleep_sandbox(&record.sandbox_id).await?;
        let updated = PaneRecord {
            status: PaneStatus::Hibernated,
            sandbox_id: record.sandbox_id,
            last_ckpt_id: record.last_ckpt_id,
        };
        self.put_record(pane_name, updated).await;
        debug!("pane {pane_name} hibernated at $0/hr");
        Ok(())
    }

    async fn resume_pane(&self, pane_name: &str) -> Result<(), Error> {
        let record = self.ensure_active(pane_name).await?;
        if !record.status.can_resume() {
            return Err(Error::State(format!(
                "pane {pane_name} in {:?} cannot resume",
                record.status
            )));
        }
        self.engine.wake_sandbox(&record.sandbox_id).await?;
        let updated = PaneRecord {
            status: PaneStatus::Idle,
            sandbox_id: record.sandbox_id,
            last_ckpt_id: record.last_ckpt_id,
        };
        self.put_record(pane_name, updated).await;
        debug!("pane {pane_name} resumed");
        Ok(())
    }

    async fn close_pane(&self, pane_name: &str) -> Result<(), Error> {
        let old = self.take_record(pane_name).await;
        if let Some(record) = old {
            self.engine.destroy_sandbox(&record.sandbox_id).await?;
        } else {
            self.engine.destroy_registered_sandbox(pane_name).await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_helpers() {
        assert!(PaneStatus::Idle.can_hibernate());
        assert!(PaneStatus::Hibernated.can_resume());
        assert!(!PaneStatus::Stopped.can_hibernate());
        assert_eq!(PaneStatus::Blocked.as_str(), "blocked");
    }

    #[test]
    fn spec_validation() {
        let spec = RemoteMachineSpec::new("pane");
        assert!(spec.validate().is_ok());
        let bad = RemoteMachineSpec {
            workspace_dir: "relative".to_string(),
            ..spec
        };
        assert!(matches!(bad.validate(), Err(Error::Invalid(_))));
    }
}