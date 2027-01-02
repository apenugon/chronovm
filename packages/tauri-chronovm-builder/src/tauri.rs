//! Tauri builder abstractions and the ChronoVM builder backend.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use crate::client::{
    build_env_and_cwd_command, encode_base64, shell_quote, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE,
    DEFAULT_VCPUS, MAX_FANOUT_WIDTH,
};
use crate::engine::ChronoVmEngine;
use crate::error::Error;

/// Why a Tauri build/E2E environment runs inside a ChronoVM microVM rather
/// than a local shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TauriEnvReason {
    /// Build/bundle/E2E shards are speculative and branchable via CoW fanout.
    ParallelCoWFanout,
    /// Tauri needs native WebKitGTK toolchain and full Linux syscalls.
    NativeToolchainRequired,
    /// Untrusted PR branches and contributor apps must be isolated.
    UntrustedPullRequests,
    /// Idle warm build caches should cost nothing between matrix runs.
    IdleCostFreeze,
    /// Explicit operator override.
    ExplicitPolicyOverride,
}

impl TauriEnvReason {
    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ParallelCoWFanout => "parallel_cow_fanout",
            Self::NativeToolchainRequired => "native_toolchain_required",
            Self::UntrustedPullRequests => "untrusted_pull_requests",
            Self::IdleCostFreeze => "idle_cost_freeze",
            Self::ExplicitPolicyOverride => "explicit_policy_override",
        }
    }
}

/// Tauri bundle target for `cargo tauri build`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TauriBundleTarget {
    /// Debian package.
    Deb,
    /// Red Hat package.
    Rpm,
    /// AppImage bundle.
    AppImage,
    /// Windows NSIS installer.
    Nsis,
    /// Every bundle format the platform supports.
    All,
}

impl TauriBundleTarget {
    /// Coerce into the `--bundles` CLI flag value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Deb => "deb",
            Self::Rpm => "rpm",
            Self::AppImage => "appimage",
            Self::Nsis => "nsis",
            Self::All => "all",
        }
    }
}

/// Specification of a Tauri builder workspace microVM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TauriWorkspaceSpec {
    /// Logical workspace id (Tauri-side handle).
    pub workspace_id: String,
    /// Absolute working directory inside the microVM (the Tauri app root).
    pub workdir: String,
    /// Sandbox template id.
    pub template: String,
    /// vCPU count.
    pub vcpus: u32,
    /// Memory (MiB).
    pub mem_mib: u32,
    /// POSIX environment variables applied to every build invocation.
    pub env_vars: Vec<(String, String)>,
}

impl TauriWorkspaceSpec {
    /// Build a spec with defaults from a workspace id and workdir.
    #[must_use]
    pub fn new(workspace_id: impl Into<String>, workdir: impl Into<String>) -> Self {
        Self {
            workspace_id: workspace_id.into(),
            workdir: workdir.into(),
            template: DEFAULT_TEMPLATE.to_string(),
            vcpus: DEFAULT_VCPUS,
            mem_mib: DEFAULT_MEM_MIB,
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
        self.mem_mib = mib_sanitize(mem_mib);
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
        if self.workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if !self.workdir.trim().starts_with('/') {
            return Err(Error::Invalid("workdir must be an absolute path".to_string()));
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
        for (k, _) in &self.env_vars {
            if k.trim().is_empty() {
                return Err(Error::Invalid("env var keys must not be empty".to_string()));
            }
        }
        Ok(())
    }

    /// Guest path of the synced `tauri.conf.json` inside the microVM.
    #[must_use]
    pub fn tauri_config_path(&self) -> String {
        let dir = self.workdir.trim_end_matches('/');
        format!("{dir}/tauri.conf.json")
    }
}

/// Clamp a mem_mib value to a sane positive range.
fn mib_sanitize(mem_mib: u32) -> u32 {
    if mem_mib == 0 { 1 } else { mem_mib }
}

/// One Tauri build job executed inside a workspace: a `cargo tauri build`
/// bundle matrix leg, a WebDriver E2E run, or a target-triple build.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TauriBuildSpec {
    /// Stable job id (used to correlate fanout branches).
    pub job_id: String,
    /// Runner command invoked inside the microVM.
    pub runner_cmd: String,
    /// Bundle target the job renders.
    pub bundle_target: TauriBundleTarget,
    /// Build in debug mode (skips the release profile).
    pub debug: bool,
    /// Cargo feature flags.
    pub features: Vec<String>,
    /// Optional Rust target triple override.
    pub target_triple: Option<String>,
    /// Optional inline `tauri.conf.json` override fragment.
    pub config_override: Option<String>,
    /// Optional working directory (defaults to the workspace workdir).
    pub cwd: Option<String>,
    /// POSIX environment variables for this invocation only.
    pub env: Vec<(String, String)>,
    /// Optional wall-clock timeout in seconds.
    pub timeout_secs: Option<u64>,
}

impl TauriBuildSpec {
    /// Build a minimal release-build spec.
    #[must_use]
    pub fn new(job_id: impl Into<String>, runner_cmd: impl Into<String>) -> Self {
        Self {
            job_id: job_id.into(),
            runner_cmd: runner_cmd.into(),
            bundle_target: TauriBundleTarget::All,
            debug: false,
            features: Vec::new(),
            target_triple: None,
            config_override: None,
            cwd: None,
            env: Vec::new(),
            timeout_secs: None,
        }
    }

    /// Set the bundle target.
    #[must_use]
    pub fn with_bundle_target(mut self, target: TauriBundleTarget) -> Self {
        self.bundle_target = target;
        self
    }

    /// Toggle the debug profile.
    #[must_use]
    pub fn with_debug(mut self, debug: bool) -> Self {
        self.debug = debug;
        self
    }

    /// Attach a cargo feature flag.
    #[must_use]
    pub fn with_feature(mut self, feature: impl Into<String>) -> Self {
        self.features.push(feature.into());
        self
    }

    /// Attach a Rust target triple.
    #[must_use]
    pub fn with_target_triple(mut self, triple: impl Into<String>) -> Self {
        self.target_triple = Some(triple.into());
        self
    }

    /// Attach an inline `tauri.conf.json` override fragment.
    #[must_use]
    pub fn with_config_override(mut self, fragment: impl Into<String>) -> Self {
        self.config_override = Some(fragment.into());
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

    /// Validate build spec fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.job_id.trim().is_empty() {
            return Err(Error::Invalid("job_id must not be empty".to_string()));
        }
        if self.runner_cmd.trim().is_empty() {
            return Err(Error::Invalid("runner_cmd must not be empty".to_string()));
        }
        if let Some(triple) = self.target_triple.as_deref() {
            if triple.trim().is_empty() {
                return Err(Error::Invalid("target_triple must not be blank".to_string()));
            }
        }
        if let Some(fragment) = self.config_override.as_deref() {
            if fragment.trim().is_empty() {
                return Err(Error::Invalid("config_override must not be blank".to_string()));
            }
        }
        for f in &self.features {
            if f.trim().is_empty() {
                return Err(Error::Invalid("feature flags must not be blank".to_string()));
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

    /// Render the `cargo tauri build` CLI invocation with safe POSIX quoting.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when the runner command is blank.
    pub fn rendered_command(&self) -> Result<String, Error> {
        build_tauri_command(self)
    }
}

/// Render the `cargo tauri build` CLI invocation from a spec with safe POSIX
/// quoting.
///
/// The rendered command is `<runner_cmd> build [--debug] [--target <triple>]
/// --bundles <bundle> [--features <f1,f2>] [--config <fragment>]`. Every
/// token that can contain spaces or quotes is POSIX-quoted so spaces, quotes,
/// and `$` pass through literally.
///
/// # Errors
/// Returns [`Error::Invalid`] when `spec.runner_cmd` is blank.
#[must_use = "the rendered command should be executed or inspected"]
pub fn build_tauri_command(spec: &TauriBuildSpec) -> Result<String, Error> {
    let runner = spec.runner_cmd.trim();
    if runner.is_empty() {
        return Err(Error::Invalid(
            "tauri build requires a non-empty runner command".to_string(),
        ));
    }
    let mut parts: Vec<String> = vec![shell_quote(runner), "build".to_string()];
    if spec.debug {
        parts.push("--debug".to_string());
    }
    if let Some(triple) = spec.target_triple.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        parts.push("--target".to_string());
        parts.push(shell_quote(triple));
    }
    parts.push("--bundles".to_string());
    parts.push(spec.bundle_target.as_str().to_string());
    if !spec.features.is_empty() {
        let joined = spec.features.join(",");
        parts.push("--features".to_string());
        parts.push(shell_quote(&joined));
    }
    if let Some(fragment) = spec.config_override.as_deref().map(str::trim).filter(|s| !s.is_empty())
    {
        parts.push("--config".to_string());
        parts.push(shell_quote(fragment));
    }
    Ok(parts.join(" "))
}

/// Result of one Tauri build job execution.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TauriBuildOutcome {
    /// Job id this outcome belongs to.
    pub job_id: String,
    /// Bundle target the job rendered.
    pub bundle_target: TauriBundleTarget,
    /// Logical workspace id.
    pub workspace_id: String,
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

impl TauriBuildOutcome {
    /// True when the build exited successfully.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

/// Aggregated report of an N-way parallel CoW build-matrix fanout.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TauriMatrixReport {
    /// Merkle CoW checkpoint id every branch was forked from.
    pub checkpoint_id: String,
    /// Per-branch build outcomes (sorted by branch order).
    pub outcomes: Vec<TauriBuildOutcome>,
    /// Count of builds with exit code 0.
    pub passed: usize,
    /// Count of builds with non-zero exit code.
    pub failed: usize,
}

impl TauriMatrixReport {
    /// True when every branch passed.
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

/// Handle for one open Tauri builder workspace.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TauriWorkspace {
    /// Logical workspace id.
    pub workspace_id: String,
    /// Concrete ChronoVM sandbox id.
    pub sandbox_id: String,
    /// Template the workspace was created from.
    pub template: String,
    /// Working directory inside the microVM (the Tauri app root).
    pub workdir: String,
    /// vCPU count the workspace was created with.
    pub vcpus: u32,
    /// Memory (MiB) the workspace was created with.
    pub mem_mib: u32,
    /// POSIX environment variables from the spec, applied to every build.
    pub env_vars: Vec<(String, String)>,
    /// Guest path of the synced `tauri.conf.json`.
    pub tauri_config_path: String,
    /// Whether the workspace is currently frozen at `$0/hr`.
    pub frozen: bool,
}

impl TauriWorkspace {
    /// True when the workspace is live and ready for exec or snapshot.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        !self.frozen
    }

    /// Workspace-level env pairs borrowed for shell rendering.
    #[must_use]
    pub fn env_pairs(&self) -> Vec<(&str, &str)> {
        self.env_vars
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect()
    }
}

/// A Merkle CoW snapshot of a warm Tauri build cache.
///
/// `cache_key` is a deterministic content key that lets orchestrators
/// deduplicate identical snapshots and hit warm CoW forks.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TauriWorkspaceSnapshot {
    /// Logical workspace id the snapshot was captured from.
    pub workspace_id: String,
    /// ChronoVM Merkle CoW checkpoint id.
    pub checkpoint_id: String,
    /// Deterministic content/cache key for deduplication.
    pub cache_key: String,
}

impl TauriWorkspaceSnapshot {
    /// Build a snapshot record.
    #[must_use]
    pub fn new(
        workspace_id: impl Into<String>,
        checkpoint_id: impl Into<String>,
        cache_key: impl Into<String>,
    ) -> Self {
        Self {
            workspace_id: workspace_id.into(),
            checkpoint_id: checkpoint_id.into(),
            cache_key: cache_key.into(),
        }
    }

    /// Validate snapshot fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if self.checkpoint_id.trim().is_empty() {
            return Err(Error::Invalid("checkpoint_id must not be empty".to_string()));
        }
        if self.cache_key.trim().is_empty() {
            return Err(Error::Invalid("cache_key must not be empty".to_string()));
        }
        Ok(())
    }
}

/// The Tauri builder backend.
#[async_trait]
pub trait TauriKvmBuilder: Send + Sync {
    /// Stable identifier for this builder implementation.
    fn builder_name(&self) -> &'static str;

    /// Provision an isolated KVM microVM workspace for Tauri builds.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn provision_workspace(&self, spec: &TauriWorkspaceSpec) -> Result<TauriWorkspace, Error>;

    /// Sync raw `tauri.conf.json` into the workspace.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn sync_tauri_config(&self, workspace_id: &str, tauri_conf_json: &str)
        -> Result<(), Error>;

    /// Read a workspace artifact file back out (base64 transport).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn read_artifact_file(&self, workspace_id: &str, guest_path: &str)
        -> Result<Vec<u8>, Error>;

    /// Run one Tauri build job honoring cwd and POSIX `export` env.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn run_build(&self, workspace_id: &str, build: &TauriBuildSpec)
        -> Result<TauriBuildOutcome, Error>;

    /// Snapshot the warm build cache (Merkle CoW checkpoint).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn snapshot_build_cache(&self, workspace_id: &str, cache_key: &str)
        -> Result<TauriWorkspaceSnapshot, Error>;

    /// Fan out N-way parallel CoW build-matrix execution from a snapshot using
    /// isolated engine clones, registering each branch on the parent engine
    /// AND the parent domain tracker map.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when the fanout width exceeds
    /// [`MAX_FANOUT_WIDTH`] or no branch can be forked.
    async fn fanout_matrix_cow(
        &self,
        workspace_id: &str,
        snap: &TauriWorkspaceSnapshot,
        builds: &[TauriBuildSpec],
    ) -> Result<TauriMatrixReport, Error>;

    /// Freeze an idle workspace at `$0/hr`.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn freeze_workspace(&self, workspace_id: &str) -> Result<(), Error>;

    /// Wake a frozen workspace.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn wake_workspace(&self, workspace_id: &str) -> Result<(), Error>;

    /// Destroy a workspace idempotently.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn destroy_workspace(&self, workspace_id: &str) -> Result<(), Error>;

    /// Destroy all tracked workspaces; returns the first error, if any.
    ///
    /// # Errors
    /// Returns the first destroy error encountered.
    async fn destroy_all(&self) -> Result<(), Error>;
}

/// Shared, `Arc`-able state for [`ChronoVmTauriBuilder`].
#[derive(Debug)]
struct BuilderState {
    engine: ChronoVmEngine,
    workspaces: RwLock<HashMap<String, TauriWorkspace>>,
    snapshots: RwLock<HashMap<String, TauriWorkspaceSnapshot>>,
}

/// Concrete Tauri builder backed by ChronoVM.
#[derive(Debug, Clone)]
pub struct ChronoVmTauriBuilder {
    state: Arc<BuilderState>,
}

impl ChronoVmTauriBuilder {
    /// Build from engine.
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self {
            state: Arc::new(BuilderState {
                engine,
                workspaces: RwLock::new(HashMap::new()),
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

    /// Track a workspace.
    async fn track_workspace(&self, ws: &TauriWorkspace) {
        self.state
            .workspaces
            .write()
            .await
            .insert(ws.workspace_id.clone(), ws.clone());
    }

    /// Retrieve a tracked workspace.
    #[must_use]
    pub async fn get_workspace(&self, workspace_id: &str) -> Option<TauriWorkspace> {
        self.state.workspaces.read().await.get(workspace_id).cloned()
    }

    /// Number of tracked workspaces.
    #[must_use]
    pub async fn tracked_workspace_count(&self) -> usize {
        self.state.workspaces.read().await.len()
    }

    /// Store a snapshot in the domain tracker.
    pub async fn track_snapshot(&self, snap: &TauriWorkspaceSnapshot) {
        self.state
            .snapshots
            .write()
            .await
            .insert(snap.cache_key.clone(), snap.clone());
    }

    /// Retrieve a tracked snapshot by cache key.
    #[must_use]
    pub async fn get_snapshot(&self, cache_key: &str) -> Option<TauriWorkspaceSnapshot> {
        self.state.snapshots.read().await.get(cache_key).cloned()
    }

    /// Number of tracked snapshots.
    #[must_use]
    pub async fn tracked_snapshot_count(&self) -> usize {
        self.state.snapshots.read().await.len()
    }

    /// Look up a tracked workspace or fail with a state error.
    async fn require_workspace(&self, workspace_id: &str) -> Result<TauriWorkspace, Error> {
        self.get_workspace(workspace_id).await.ok_or_else(|| {
            Error::State(format!(
                "unknown workspace {} (create it with provision_workspace first)",
                workspace_id
            ))
        })
    }

    /// Mutate a tracked workspace's frozen flag.
    async fn set_frozen(&self, workspace_id: &str, frozen: bool) {
        if let Some(ws) = self.state.workspaces.write().await.get_mut(workspace_id) {
            ws.frozen = frozen;
        }
    }

    /// Resolve the sandbox id backing a workspace or logical name.
    async fn resolve_sandbox(&self, workspace_id: &str) -> Result<String, Error> {
        let ws = self.get_workspace(workspace_id).await;
        match ws {
            Some(ws) => Ok(ws.sandbox_id),
            None => {
                let resolved = self.state.engine.resolve_sandbox_id(workspace_id).await;
                if resolved == workspace_id {
                    Err(Error::State(format!(
                        "unknown workspace {} (create it with provision_workspace first)",
                        workspace_id
                    )))
                } else {
                    Ok(resolved)
                }
            }
        }
    }

    /// Merge workspace-level and build-level env; build wins.
    fn merge_env(env_level: &[(String, String)], build: &TauriBuildSpec) -> Vec<(String, String)> {
        let mut merged = env_level.to_vec();
        merged.extend(build.env.iter().cloned());
        merged
    }

    /// Render and exec a prepared build against a sandbox.
    async fn exec_build_in_sandbox(
        engine: &ChronoVmEngine,
        sandbox_id: &str,
        workspace_id: &str,
        build: &TauriBuildSpec,
        merged_env: &[(String, String)],
        default_workdir: &str,
    ) -> Result<TauriBuildOutcome, Error> {
        let env_pairs: Vec<(&str, &str)> = merged_env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();

        let tauri_cmd = build.rendered_command()?;

        // Default cwd to the workspace workdir when unset.
        let default_cwd = default_workdir.trim();
        let cwd = build
            .cwd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| (!default_cwd.is_empty()).then_some(default_cwd));
        let cwd = cwd.filter(|s| !s.is_empty());
        let prepared = build_env_and_cwd_command(&tauri_cmd, cwd, &env_pairs);

        let started = Instant::now();
        let out = engine
            .exec_in(sandbox_id, &prepared, None, build.timeout_secs)
            .await?;
        Ok(TauriBuildOutcome {
            job_id: build.job_id.clone(),
            bundle_target: build.bundle_target,
            workspace_id: workspace_id.to_string(),
            sandbox_id: sandbox_id.to_string(),
            exit_code: out.exit_code,
            stdout: out.stdout,
            stderr: out.stderr,
            duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        })
    }
}

#[async_trait]
impl TauriKvmBuilder for ChronoVmTauriBuilder {
    fn builder_name(&self) -> &'static str {
        "chronovm-tauri-builder"
    }

    async fn provision_workspace(&self, spec: &TauriWorkspaceSpec) -> Result<TauriWorkspace, Error> {
        spec.validate()?;
        let sandbox_id = self
            .state
            .engine
            .create_registered_sandbox(&spec.workspace_id, &spec.template, spec.vcpus, spec.mem_mib)
            .await?;
        let ws = TauriWorkspace {
            workspace_id: spec.workspace_id.clone(),
            sandbox_id,
            template: spec.template.clone(),
            workdir: spec.workdir.clone(),
            vcpus: spec.vcpus,
            mem_mib: spec.mem_mib,
            env_vars: spec.env_vars.clone(),
            tauri_config_path: spec.tauri_config_path(),
            frozen: false,
        };
        self.track_workspace(&ws).await;
        tracing::info!(
            "provisioned tauri workspace {} on {}",
            ws.workspace_id,
            ws.sandbox_id
        );
        Ok(ws)
    }

    async fn sync_tauri_config(
        &self,
        workspace_id: &str,
        tauri_conf_json: &str,
    ) -> Result<(), Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if tauri_conf_json.trim().is_empty() {
            return Err(Error::Invalid(
                "tauri.conf.json content must not be empty".to_string(),
            ));
        }
        let ws = self.require_workspace(workspace_id).await?;
        self.state
            .engine
            .write_file_bytes(
                &ws.sandbox_id,
                &ws.tauri_config_path,
                tauri_conf_json.as_bytes(),
                None,
            )
            .await?;
        tracing::debug!("synced tauri config into workspace {workspace_id}");
        Ok(())
    }

    async fn read_artifact_file(
        &self,
        workspace_id: &str,
        guest_path: &str,
    ) -> Result<Vec<u8>, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if guest_path.trim().is_empty() {
            return Err(Error::Invalid("guest_path must not be empty".to_string()));
        }
        let sandbox_id = self.resolve_sandbox(workspace_id).await?;
        self.state
            .engine
            .read_file_bytes(&sandbox_id, guest_path, None)
            .await
    }

    async fn run_build(
        &self,
        workspace_id: &str,
        build: &TauriBuildSpec,
    ) -> Result<TauriBuildOutcome, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        build.validate()?;
        let ws = self.require_workspace(workspace_id).await?;

        let merged = Self::merge_env(&ws.env_vars, build);
        Self::exec_build_in_sandbox(
            &self.state.engine,
            &ws.sandbox_id,
            workspace_id,
            build,
            &merged,
            &ws.workdir,
        )
        .await
    }

    async fn snapshot_build_cache(
        &self,
        workspace_id: &str,
        cache_key: &str,
    ) -> Result<TauriWorkspaceSnapshot, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if cache_key.trim().is_empty() {
            return Err(Error::Invalid("cache_key must not be empty".to_string()));
        }
        // Deterministic snapshot content key: workspace identity + the
        // caller-supplied cache key. Callers with identical inputs dedup on
        // the same key.
        let full_cache_key = format!("tauri:{workspace_id}:{cache_key}");
        let sandbox_id = self.resolve_sandbox(workspace_id).await?;
        let checkpoint_id = self.state.engine.checkpoint_sandbox(&sandbox_id).await?;
        let snap = TauriWorkspaceSnapshot::new(workspace_id, checkpoint_id.clone(), full_cache_key);
        snap.validate()?;
        self.track_snapshot(&snap).await;
        tracing::debug!(
            "snapshotted workspace {workspace_id} as {checkpoint_id} (cache_key {})",
            snap.cache_key
        );
        Ok(snap)
    }

    async fn fanout_matrix_cow(
        &self,
        workspace_id: &str,
        snap: &TauriWorkspaceSnapshot,
        builds: &[TauriBuildSpec],
    ) -> Result<TauriMatrixReport, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        snap.validate()?;
        if builds.is_empty() {
            return Err(Error::Invalid("fanout builds must not be empty".to_string()));
        }
        if builds.len() > MAX_FANOUT_WIDTH {
            return Err(Error::Invalid(format!(
                "fanout width {} exceeds max {MAX_FANOUT_WIDTH}",
                builds.len()
            )));
        }
        for build in builds {
            build.validate()?;
        }

        // Ensure the parent workspace exists; branches are registered on the
        // PARENT engine AND tracked in the parent domain map so later
        // exec/read/destroy calls on forked branches resolve cleanly.
        let parent = self.require_workspace(workspace_id).await?;
        if snap.workspace_id != workspace_id {
            return Err(Error::Invalid(format!(
                "snapshot belongs to workspace {} but fanout targets {}",
                snap.workspace_id, workspace_id
            )));
        }

        let mut outcomes = Vec::with_capacity(builds.len());
        let mut first_err: Option<Error> = None;

        for (branch_idx, build) in builds.iter().enumerate() {
            let branch_id = format!("{workspace_id}-fanout-{branch_idx}");
            let engine = self.state.engine.clone_for_parallel();
            let sandbox_id = engine
                .fork_registered_sandbox(&snap.checkpoint_id, &branch_id, parent.vcpus, parent.mem_mib)
                .await;
            match sandbox_id {
                Ok(id) => {
                    // Register the forked branch on BOTH the parent engine
                    // registry and the parent domain tracker map.
                    self.state.engine.register_sandbox(&branch_id, id.clone()).await;
                    let branch_ws = TauriWorkspace {
                        workspace_id: branch_id.clone(),
                        sandbox_id: id.clone(),
                        template: parent.template.clone(),
                        workdir: parent.workdir.clone(),
                        vcpus: parent.vcpus,
                        mem_mib: parent.mem_mib,
                        env_vars: parent.env_vars.clone(),
                        tauri_config_path: parent.tauri_config_path.clone(),
                        frozen: false,
                    };
                    self.track_workspace(&branch_ws).await;

                    let merged = Self::merge_env(&branch_ws.env_vars, build);
                    let build_result = Self::exec_build_in_sandbox(
                        &self.state.engine,
                        &id,
                        workspace_id,
                        build,
                        &merged,
                        &branch_ws.workdir,
                    )
                    .await;
                    match build_result {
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

        let mut report = TauriMatrixReport {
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

    async fn freeze_workspace(&self, workspace_id: &str) -> Result<(), Error> {
        let sandbox_id = self.resolve_sandbox(workspace_id).await?;
        self.state.engine.sleep_sandbox(&sandbox_id).await?;
        self.set_frozen(workspace_id, true).await;
        tracing::debug!("froze workspace {workspace_id} at $0/hr");
        Ok(())
    }

    async fn wake_workspace(&self, workspace_id: &str) -> Result<(), Error> {
        let sandbox_id = self.resolve_sandbox(workspace_id).await?;
        self.state.engine.wake_sandbox(&sandbox_id).await?;
        self.set_frozen(workspace_id, false).await;
        tracing::debug!("woke workspace {workspace_id}");
        Ok(())
    }

    async fn destroy_workspace(&self, workspace_id: &str) -> Result<(), Error> {
        self.state
            .engine
            .destroy_registered_sandbox(workspace_id)
            .await?;
        self.state.workspaces.write().await.remove(workspace_id);
        tracing::debug!("destroyed workspace {workspace_id}");
        Ok(())
    }

    async fn destroy_all(&self) -> Result<(), Error> {
        self.state.engine.destroy_all_sandboxes().await?;
        self.state.workspaces.write().await.clear();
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

/// Default Tauri workspace workdir inside the microVM.
pub const DEFAULT_TAURI_WORKDIR: &str = "/workspace";