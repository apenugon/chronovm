//! Zellij pane domain abstractions, state machine, split plans, and the
//! [`ChronoVmZellijManager`] provider implementation.

use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::client::{
    build_env_prefix, ChronoVmConfig, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
};
use crate::engine::ChronoVmEngine;
use crate::error::Error;

/// Lifecycle state of a Zellij pane backed by a ChronoVM microVM.
///
/// Transitions:
///
/// ```text
/// Active ──detach_pane_freeze──▶ Frozen ──attach_pane_wake──▶ Active
///    │                                                                      │
///    └──────────────────close_pane────────────────────▶ Closed ◀────────────┘
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaneState {
    /// Pane is live and billing normally.
    Active,
    /// Pane is frozen at `$0/hr` (sleeping); wake before running commands.
    Frozen,
    /// Pane's microVM is destroyed. Terminal state.
    Closed,
}

impl PaneState {
    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Frozen => "frozen",
            Self::Closed => "closed",
        }
    }

    /// Whether commands may run in this state.
    #[must_use]
    pub const fn is_runnable(self) -> bool {
        matches!(self, Self::Active)
    }

    /// Whether this state can transition to `Active` via wake.
    #[must_use]
    pub const fn can_wake(self) -> bool {
        matches!(self, Self::Frozen)
    }

    /// Whether this state can be closed.
    #[must_use]
    pub const fn can_close(self) -> bool {
        matches!(self, Self::Active | Self::Frozen)
    }

    /// Validate a state transition to `target`.
    ///
    /// Allowed edges: `Active→Frozen`, `Frozen→Active`, `Active→Closed`,
    /// `Frozen→Closed`. Anything else (including self-transitions) is rejected.
    ///
    /// # Errors
    /// Returns [`Error::State`] on a disallowed transition.
    pub fn transition_to(self, target: Self) -> Result<(), Error> {
        let allowed = matches!(
            (self, target),
            (Self::Active, Self::Frozen)
                | (Self::Frozen, Self::Active)
                | (Self::Active, Self::Closed)
                | (Self::Frozen, Self::Closed)
        );
        if allowed {
            Ok(())
        } else {
            Err(Error::State(format!(
                "cannot transition pane state {} -> {}",
                self.as_str(),
                target.as_str()
            )))
        }
    }
}

/// Spec for opening a Zellij pane backed by an isolated Linux 6.12 KVM microVM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PaneSpec {
    /// Unique logical pane id (used as the registry key).
    pub pane_id: String,
    /// Zellij tab name hosting the pane.
    pub tab_name: String,
    /// ChronoVM template id (must be non-empty).
    pub template: String,
    /// Working directory inside the pane microVM (`None` uses the VM default).
    pub cwd: Option<String>,
    /// Extra environment variables exported before pane commands run.
    pub env: Vec<(String, String)>,
    /// vCPU count (must be > 0).
    pub vcpus: u32,
    /// Memory in MiB (must be > 0).
    pub mem_mib: u32,
}

impl PaneSpec {
    /// Build a spec with ChronoVM defaults.
    #[must_use]
    pub fn new(pane_id: impl Into<String>) -> Self {
        Self {
            pane_id: pane_id.into(),
            tab_name: "chronovm".to_string(),
            template: DEFAULT_TEMPLATE.to_string(),
            cwd: None,
            env: Vec::new(),
            vcpus: DEFAULT_VCPUS,
            mem_mib: DEFAULT_MEM_MIB,
        }
    }

    /// Set the tab name (builder).
    #[must_use]
    pub fn with_tab_name(mut self, tab: impl Into<String>) -> Self {
        self.tab_name = tab.into();
        self
    }

    /// Set the template (builder).
    #[must_use]
    pub fn with_template(mut self, template: impl Into<String>) -> Self {
        self.template = template.into();
        self
    }

    /// Set the working directory (builder).
    #[must_use]
    pub fn with_cwd(mut self, cwd: impl Into<String>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    /// Add one environment variable (builder).
    #[must_use]
    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// Set vCPUs (builder).
    #[must_use]
    pub fn with_vcpus(mut self, v: u32) -> Self {
        self.vcpus = v;
        self
    }

    /// Set memory in MiB (builder).
    #[must_use]
    pub fn with_mem_mib(mut self, mib: u32) -> Self {
        self.mem_mib = mib;
        self
    }

    /// Validate spec fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.pane_id.trim().is_empty() {
            return Err(Error::Invalid("pane_id must not be empty".to_string()));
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

    /// Build the shell prelude (cwd `cd` + `export`s) applied to commands
    /// executed in this pane. Empty string when the spec sets neither.
    #[must_use]
    pub fn command_prelude(&self) -> String {
        let env_prefix = build_env_prefix(&self.env);
        match self.cwd.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(dir) => format!("{env_prefix}cd {} && ", crate::client::shell_quote(dir)),
            None => env_prefix,
        }
    }
}

/// Result of a command executed inside a pane.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PaneRunReceipt {
    /// Logical pane id.
    pub pane_id: String,
    /// Underlying sandbox id.
    pub sandbox_id: String,
    /// Process exit code (sentinel-extracted).
    pub exit_code: i32,
    /// Clean stdout (sentinels stripped).
    pub stdout: String,
    /// Raw stderr.
    pub stderr: String,
}

impl PaneRunReceipt {
    /// True when the command exited 0.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

/// Handle for a live pane: bookkeeping returned by [`ChronoVmZellijManager::open_pane`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PaneHandle {
    /// Logical pane id.
    pub pane_id: String,
    /// Zellij tab name hosting the pane.
    pub tab_name: String,
    /// Underlying ChronoVM sandbox id.
    pub sandbox_id: String,
    /// Current lifecycle state.
    pub state: PaneState,
}

impl PaneHandle {
    /// Convenience: build an active handle.
    #[must_use]
    pub fn active(pane_id: impl Into<String>, tab_name: impl Into<String>, sandbox_id: impl Into<String>) -> Self {
        Self {
            pane_id: pane_id.into(),
            tab_name: tab_name.into(),
            sandbox_id: sandbox_id.into(),
            state: PaneState::Active,
        }
    }

    /// Whether this handle can currently run commands.
    #[must_use]
    pub fn is_runnable(&self) -> bool {
        self.state.is_runnable()
    }
}

/// Plan for splitting a pane into N parallel CoW clones from one snapshot.
///
/// The manager executes the plan by checkpointing the source pane once, then
/// forking N sibling panes from that single checkpoint (1-call Merkle CoW).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PaneSplitPlan {
    /// Source pane whose state is snapshotted once.
    pub source_pane_id: String,
    /// Names for the N sibling panes (must be non-empty and unique).
    pub fork_names: Vec<String>,
    /// vCPUs per fork.
    pub vcpus: u32,
    /// Memory (MiB) per fork.
    pub mem_mib: u32,
}

impl PaneSplitPlan {
    /// Build a plan.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when there are no fork names, any name is
    /// blank, names are duplicated, or resources are zero.
    pub fn new(
        source_pane_id: impl Into<String>,
        fork_names: Vec<String>,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<Self, Error> {
        let plan = Self {
            source_pane_id: source_pane_id.into(),
            fork_names,
            vcpus,
            mem_mib,
        };
        plan.validate()?;
        Ok(plan)
    }

    /// Number of sibling panes the split would produce.
    #[must_use]
    pub fn fork_count(&self) -> usize {
        self.fork_names.len()
    }

    /// Validate plan fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.source_pane_id.trim().is_empty() {
            return Err(Error::Invalid("source pane id must not be empty".to_string()));
        }
        if self.fork_names.is_empty() {
            return Err(Error::Invalid("split plan needs at least one fork name".to_string()));
        }
        let mut seen: Vec<&str> = Vec::with_capacity(self.fork_names.len());
        for name in &self.fork_names {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                return Err(Error::Invalid("fork names must not be empty".to_string()));
            }
            if seen.contains(&trimmed) {
                return Err(Error::Invalid(format!("duplicate fork name {trimmed}")));
            }
            seen.push(trimmed);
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

/// Trait for Zellij pane providers backed by ChronoVM microVMs.
#[async_trait]
pub trait ChronoVmPaneProvider: Send + Sync {
    /// Open a pane: create a microVM sandbox and register it.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn open_pane(&self, spec: &PaneSpec) -> Result<PaneHandle, Error>;

    /// Sync a file into the pane's microVM via base64.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn sync_file_to_pane(
        &self,
        pane_id: &str,
        path: &str,
        bytes: &[u8],
    ) -> Result<(), Error>;

    /// Read a file back from the pane's microVM via base64.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn read_file_from_pane(
        &self,
        pane_id: &str,
        path: &str,
    ) -> Result<Vec<u8>, Error>;

    /// Run a command inside the pane.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn run_in_pane(
        &self,
        pane_id: &str,
        command: &str,
        timeout_secs: Option<u64>,
    ) -> Result<PaneRunReceipt, Error>;

    /// Snapshot a pane (Merkle CoW checkpoint); returns the checkpoint id.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn snapshot_pane(&self, pane_id: &str) -> Result<String, Error>;

    /// 1-call CoW split: snapshot once, fork N sibling panes.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn split_pane_cow(&self, plan: &PaneSplitPlan) -> Result<Vec<PaneHandle>, Error>;

    /// Freeze a pane at `$0/hr` (sleep on detach).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn detach_pane_freeze(&self, pane_id: &str) -> Result<(), Error>;

    /// Wake a frozen pane.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn attach_pane_wake(&self, pane_id: &str) -> Result<(), Error>;

    /// Close a pane's microVM idempotently.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn close_pane(&self, pane_id: &str) -> Result<(), Error>;

    /// Close all tracked panes.
    ///
    /// # Errors
    /// Returns first cleanup error encountered.
    async fn close_all_panes(&self) -> Result<(), Error>;
}

/// Concrete ChronoVM-backed Zellij pane manager.
#[derive(Debug)]
pub struct ChronoVmZellijManager {
    engine: Arc<ChronoVmEngine>,
    specs: Arc<tokio::sync::RwLock<std::collections::HashMap<String, PaneSpec>>>,
}

impl ChronoVmZellijManager {
    /// Build from an engine.
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self {
            engine: Arc::new(engine),
            specs: Arc::new(tokio::sync::RwLock::new(std::collections::HashMap::new())),
        }
    }

    /// Build Arc-wrapped.
    #[must_use]
    pub fn arc(engine: ChronoVmEngine) -> Arc<Self> {
        Arc::new(Self::new(engine))
    }

    /// Build from an API key with default base URL.
    ///
    /// # Errors
    /// Propagates engine build errors.
    pub fn from_api_key(api_key: impl Into<String>) -> Result<Self, Error> {
        Ok(Self::new(ChronoVmEngine::from_api_key(api_key)?))
    }

    /// Build from env (`CHRONOVM_API_KEY`, optional `CHRONOVM_BASE_URL`).
    ///
    /// # Errors
    /// Propagates config and engine build errors.
    pub fn from_env() -> Result<Self, Error> {
        Ok(Self::new(ChronoVmEngine::from_env()?))
    }

    /// Borrow the underlying engine.
    #[must_use]
    pub fn engine(&self) -> &ChronoVmEngine {
        &self.engine
    }

    /// Resolved config view (template/vCPU/memory defaults).
    #[must_use]
    pub fn config(&self) -> &ChronoVmConfig {
        self.engine.config()
    }

    /// Number of tracked panes.
    #[must_use]
    pub async fn open_pane_count(&self) -> usize {
        self.engine.tracked_sandbox_count().await
    }

    /// List tracked pane ids (sorted).
    #[must_use]
    pub async fn open_pane_ids(&self) -> Vec<String> {
        self.engine.tracked_sandbox_names().await
    }

    /// Build a command for `run_in_pane` honoring the pane's cwd/env prelude.
    #[must_use]
    pub fn compose_command(spec: &PaneSpec, command: &str) -> String {
        format!("{}{command}", spec.command_prelude())
    }

    /// Build a run receipt from engine output.
    #[must_use]
    pub fn build_receipt(
        pane_id: &str,
        sandbox_id: &str,
        out: crate::client::ExecOutcome,
    ) -> PaneRunReceipt {
        PaneRunReceipt {
            pane_id: pane_id.to_string(),
            sandbox_id: sandbox_id.to_string(),
            exit_code: out.exit_code,
            stdout: out.stdout,
            stderr: out.stderr,
        }
    }
}

#[async_trait]
impl ChronoVmPaneProvider for ChronoVmZellijManager {
    async fn open_pane(&self, spec: &PaneSpec) -> Result<PaneHandle, Error> {
        spec.validate()?;
        if self.engine.tracked_sandbox_names().await.contains(&spec.pane_id) {
            return Err(Error::State(format!(
                "pane {} is already open",
                spec.pane_id
            )));
        }
        let template = if spec.template.trim().is_empty() {
            self.config().template.clone()
        } else {
            spec.template.clone()
        };
        let sandbox_id = self
            .engine
            .create_registered_sandbox(&spec.pane_id, &template, spec.vcpus, spec.mem_mib)
            .await?;
        self.specs
            .write()
            .await
            .insert(spec.pane_id.clone(), spec.clone());
        tracing::info!(
            "opened pane {} in tab {} (sandbox {sandbox_id})",
            spec.pane_id,
            spec.tab_name
        );
        Ok(PaneHandle::active(
            spec.pane_id.clone(),
            spec.tab_name.clone(),
            sandbox_id,
        ))
    }

    async fn sync_file_to_pane(
        &self,
        pane_id: &str,
        path: &str,
        bytes: &[u8],
    ) -> Result<(), Error> {
        if path.trim().is_empty() {
            return Err(Error::Invalid("file path must not be empty".to_string()));
        }
        let sandbox_id = self.engine.resolve_sandbox_id(pane_id).await;
        self.engine.write_file_bytes(&sandbox_id, path, bytes, None).await
    }

    async fn read_file_from_pane(
        &self,
        pane_id: &str,
        path: &str,
    ) -> Result<Vec<u8>, Error> {
        if path.trim().is_empty() {
            return Err(Error::Invalid("file path must not be empty".to_string()));
        }
        let sandbox_id = self.engine.resolve_sandbox_id(pane_id).await;
        self.engine.read_file_bytes(&sandbox_id, path, None).await
    }

    async fn run_in_pane(
        &self,
        pane_id: &str,
        command: &str,
        timeout_secs: Option<u64>,
    ) -> Result<PaneRunReceipt, Error> {
        if command.trim().is_empty() {
            return Err(Error::Invalid("command must not be empty".to_string()));
        }
        let sandbox_id = self.engine.resolve_sandbox_id(pane_id).await;
        let effective_cmd = {
            let guard = self.specs.read().await;
            guard
                .get(pane_id)
                .map_or_else(|| command.to_string(), |s| Self::compose_command(s, command))
        };
        let out = self
            .engine
            .exec_in(&sandbox_id, &effective_cmd, None, timeout_secs)
            .await?;
        Ok(Self::build_receipt(pane_id, &sandbox_id, out))
    }

    async fn snapshot_pane(&self, pane_id: &str) -> Result<String, Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(pane_id).await;
        let ckpt_id = self.engine.checkpoint_sandbox(&sandbox_id).await?;
        tracing::debug!("snapshot pane {pane_id} as {ckpt_id}");
        Ok(ckpt_id)
    }

    async fn split_pane_cow(&self, plan: &PaneSplitPlan) -> Result<Vec<PaneHandle>, Error> {
        plan.validate()?;
        let ckpt_id = self.snapshot_pane(&plan.source_pane_id).await?;
        let source_spec = self.specs.read().await.get(&plan.source_pane_id).cloned();
        let mut handles = Vec::with_capacity(plan.fork_count());
        for name in &plan.fork_names {
            let sandbox_id = self
                .engine
                .fork_registered_sandbox(&ckpt_id, name, plan.vcpus, plan.mem_mib)
                .await?;
            if let Some(mut forked_spec) = source_spec.clone() {
                forked_spec.pane_id = name.clone();
                forked_spec.vcpus = plan.vcpus;
                forked_spec.mem_mib = plan.mem_mib;
                self.specs.write().await.insert(name.clone(), forked_spec);
            }
            handles.push(PaneHandle::active(name, "chronovm-split", sandbox_id));
        }
        tracing::info!(
            "CoW split {} into {} panes from {ckpt_id}",
            plan.source_pane_id,
            plan.fork_count()
        );
        Ok(handles)
    }

    async fn detach_pane_freeze(&self, pane_id: &str) -> Result<(), Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(pane_id).await;
        self.engine.sleep_sandbox(&sandbox_id).await?;
        tracing::debug!("froze pane {pane_id} at $0/hr");
        Ok(())
    }

    async fn attach_pane_wake(&self, pane_id: &str) -> Result<(), Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(pane_id).await;
        self.engine.wake_sandbox(&sandbox_id).await?;
        tracing::debug!("woke pane {pane_id}");
        Ok(())
    }

    async fn close_pane(&self, pane_id: &str) -> Result<(), Error> {
        self.engine.destroy_registered_sandbox(pane_id).await?;
        self.specs.write().await.remove(pane_id);
        tracing::debug!("closed pane {pane_id}");
        Ok(())
    }

    async fn close_all_panes(&self) -> Result<(), Error> {
        self.engine.destroy_all_sandboxes().await?;
        self.specs.write().await.clear();
        tracing::debug!("closed all panes");
        Ok(())
    }
}