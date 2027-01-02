//! Leptos builder abstractions and the ChronoVM builder backend.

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

/// Why a Leptos build/test/end-to-end environment runs inside a ChronoVM
/// microVM rather than a local shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeptosEnvReason {
    /// Build/test/e2e shards are speculative and branchable via CoW fanout.
    ParallelCoWFanout,
    /// Leptos needs the native `wasm32-unknown-unknown` target and `cargo-leptos`
    /// for feature-matrix builds.
    WasmToolchainRequired,
    /// End-to-end legs need a headless browser and full Linux syscalls.
    HeadlessBrowserRequired,
    /// Untrusted PR branches and contributor apps must be isolated.
    UntrustedPullRequests,
    /// Idle warm build caches should cost nothing between matrix runs.
    IdleCostFreeze,
    /// Explicit operator override.
    ExplicitPolicyOverride,
}

impl LeptosEnvReason {
    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ParallelCoWFanout => "parallel_cow_fanout",
            Self::WasmToolchainRequired => "wasm_toolchain_required",
            Self::HeadlessBrowserRequired => "headless_browser_required",
            Self::UntrustedPullRequests => "untrusted_pull_requests",
            Self::IdleCostFreeze => "idle_cost_freeze",
            Self::ExplicitPolicyOverride => "explicit_policy_override",
        }
    }
}

/// `cargo-leptos` subcommand a Leptos job invokes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeptosSubcommand {
    /// `cargo leptos build` — compile the app (SSR + client) into `target/`.
    Build,
    /// `cargo leptos test` — run the WASM + SSR test suites.
    Test,
    /// `cargo leptos end-to-end` — run the end-to-end (headless browser) suite.
    EndToEnd,
    /// `cargo leptos watch` once — a single watch rebuild pass without the
    /// dev server loop.
    WatchOnce,
}

impl LeptosSubcommand {
    /// Coerce into the CLI subcommand value passed to `cargo leptos`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Build => "build",
            Self::Test => "test",
            Self::EndToEnd => "end-to-end",
            Self::WatchOnce => "watch",
        }
    }
}

/// Specification of a Leptos builder workspace microVM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LeptosWorkspaceSpec {
    /// Logical workspace id (Leptos-side handle).
    pub workspace_id: String,
    /// Absolute working directory inside the microVM (the Leptos app root).
    pub workdir: String,
    /// Sandbox template id.
    pub template: String,
    /// vCPU count.
    pub vcpus: u32,
    /// Memory (MiB).
    pub mem_mib: u32,
    /// POSIX environment variables applied to every job invocation.
    pub env_vars: Vec<(String, String)>,
}

impl LeptosWorkspaceSpec {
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

    /// Guest path of the synced `Cargo.toml` inside the microVM.
    #[must_use]
    pub fn cargo_toml_path(&self) -> String {
        let dir = self.workdir.trim_end_matches('/');
        format!("{dir}/Cargo.toml")
    }
}

/// Clamp a mem_mib value to a sane positive range.
fn mib_sanitize(mem_mib: u32) -> u32 {
    if mem_mib == 0 { 1 } else { mem_mib }
}

/// One Leptos job executed inside a workspace: a `cargo leptos build`,
/// `cargo leptos test`, `cargo leptos end-to-end`, or single-pass `watch` leg.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LeptosJobSpec {
    /// Stable job id (used to correlate fanout branches).
    pub job_id: String,
    /// `cargo-leptos` subcommand the job invokes.
    pub subcommand: LeptosSubcommand,
    /// Runner command invoked inside the microVM (typically `cargo`).
    pub runner_cmd: String,
    /// Build in release mode (`--release`); debug otherwise.
    pub release: bool,
    /// Run the split (bin/lib) build/test variant.
    pub split: bool,
    /// Optional project selector (`-p`).
    pub project: Option<String>,
    /// Cargo feature flags applied to the client binary package.
    pub bin_features: Vec<String>,
    /// Cargo feature flags applied to the SSR/library package.
    pub lib_features: Vec<String>,
    /// Optional working directory (defaults to the workspace workdir).
    pub cwd: Option<String>,
    /// POSIX environment variables for this invocation only.
    pub env: Vec<(String, String)>,
    /// Optional wall-clock timeout in seconds.
    pub timeout_secs: Option<u64>,
}

impl LeptosJobSpec {
    /// Build a minimal debug build-job spec.
    #[must_use]
    pub fn new(job_id: impl Into<String>, subcommand: LeptosSubcommand, runner_cmd: impl Into<String>) -> Self {
        Self {
            job_id: job_id.into(),
            subcommand,
            runner_cmd: runner_cmd.into(),
            release: false,
            split: false,
            project: None,
            bin_features: Vec::new(),
            lib_features: Vec::new(),
            cwd: None,
            env: Vec::new(),
            timeout_secs: None,
        }
    }

    /// Override the runner command (e.g. `/usr/local/bin/cargo-leptos`).
    #[must_use]
    pub fn with_runner(mut self, runner_cmd: impl Into<String>) -> Self {
        self.runner_cmd = runner_cmd.into();
        self
    }

    /// Toggle the release profile.
    #[must_use]
    pub fn with_release(mut self, release: bool) -> Self {
        self.release = release;
        self
    }

    /// Toggle the split (bin/lib) variant.
    #[must_use]
    pub fn with_split(mut self, split: bool) -> Self {
        self.split = split;
        self
    }

    /// Attach a project selector.
    #[must_use]
    pub fn with_project(mut self, project: impl Into<String>) -> Self {
        self.project = Some(project.into());
        self
    }

    /// Attach a client-bin cargo feature flag.
    #[must_use]
    pub fn with_bin_feature(mut self, feature: impl Into<String>) -> Self {
        self.bin_features.push(feature.into());
        self
    }

    /// Attach an SSR/lib cargo feature flag.
    #[must_use]
    pub fn with_lib_feature(mut self, feature: impl Into<String>) -> Self {
        self.lib_features.push(feature.into());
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

    /// Validate job spec fields.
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
        if let Some(project) = self.project.as_deref() {
            if project.trim().is_empty() {
                return Err(Error::Invalid("project must not be blank".to_string()));
            }
        }
        for f in &self.bin_features {
            if f.trim().is_empty() {
                return Err(Error::Invalid("bin feature flags must not be blank".to_string()));
            }
        }
        for f in &self.lib_features {
            if f.trim().is_empty() {
                return Err(Error::Invalid("lib feature flags must not be blank".to_string()));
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

    /// Render the `cargo leptos <subcommand>` CLI invocation with safe POSIX quoting.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when the runner command is blank.
    pub fn rendered_command(&self) -> Result<String, Error> {
        build_leptos_command(self)
    }
}

/// Render the `cargo leptos <subcommand>` CLI invocation from a spec with safe
/// POSIX quoting.
///
/// The rendered command is
/// `<runner_cmd> leptos <subcommand> [--release] [--split] [--project <p>]
/// [--bin-features <f1,f2>] [--lib-features <f1,f2>]`.
/// Every token that can contain spaces or quotes is POSIX-quoted so spaces,
/// quotes, and `$` pass through literally.
///
/// # Errors
/// Returns [`Error::Invalid`] when `spec.runner_cmd` is blank.
#[must_use = "the rendered command should be executed or inspected"]
pub fn build_leptos_command(spec: &LeptosJobSpec) -> Result<String, Error> {
    let runner = spec.runner_cmd.trim();
    if runner.is_empty() {
        return Err(Error::Invalid(
            "leptos job requires a non-empty runner command".to_string(),
        ));
    }
    let mut parts: Vec<String> = vec![shell_quote(runner), "leptos".to_string()];
    parts.push(shell_quote(spec.subcommand.as_str()));
    if spec.release {
        parts.push("--release".to_string());
    }
    if spec.split {
        parts.push("--split".to_string());
    }
    if let Some(project) = spec.project.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        parts.push("--project".to_string());
        parts.push(shell_quote(project));
    }
    if !spec.bin_features.is_empty() {
        let joined = spec.bin_features.join(",");
        parts.push("--bin-features".to_string());
        parts.push(shell_quote(&joined));
    }
    if !spec.lib_features.is_empty() {
        let joined = spec.lib_features.join(",");
        parts.push("--lib-features".to_string());
        parts.push(shell_quote(&joined));
    }
    Ok(parts.join(" "))
}

/// Result of one Leptos job execution.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LeptosJobOutcome {
    /// Job id this outcome belongs to.
    pub job_id: String,
    /// Subcommand the job invoked.
    pub subcommand: LeptosSubcommand,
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

impl LeptosJobOutcome {
    /// True when the job exited successfully.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

/// Aggregated report of an N-way parallel CoW feature-matrix fanout.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LeptosMatrixReport {
    /// Merkle CoW checkpoint id every branch was forked from.
    pub checkpoint_id: String,
    /// Per-branch job outcomes (sorted by branch order).
    pub outcomes: Vec<LeptosJobOutcome>,
    /// Count of jobs with exit code 0.
    pub passed: usize,
    /// Count of jobs with non-zero exit code.
    pub failed: usize,
}

impl LeptosMatrixReport {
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

/// Handle for one open Leptos builder workspace.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LeptosWorkspace {
    /// Logical workspace id.
    pub workspace_id: String,
    /// Concrete ChronoVM sandbox id.
    pub sandbox_id: String,
    /// Template the workspace was created from.
    pub template: String,
    /// Working directory inside the microVM (the Leptos app root).
    pub workdir: String,
    /// vCPU count the workspace was created with.
    pub vcpus: u32,
    /// Memory (MiB) the workspace was created with.
    pub mem_mib: u32,
    /// POSIX environment variables from the spec, applied to every job.
    pub env_vars: Vec<(String, String)>,
    /// Guest path of the synced `Cargo.toml`.
    pub cargo_toml_path: String,
    /// Whether the workspace is currently frozen at `$0/hr`.
    pub frozen: bool,
}

impl LeptosWorkspace {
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

/// A Merkle CoW snapshot of a warm Leptos build cache.
///
/// `cache_key` is a deterministic content key that lets orchestrators
/// deduplicate identical snapshots and hit warm CoW forks.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LeptosWorkspaceSnapshot {
    /// Logical workspace id the snapshot was captured from.
    pub workspace_id: String,
    /// ChronoVM Merkle CoW checkpoint id.
    pub checkpoint_id: String,
    /// Deterministic content/cache key for deduplication.
    pub cache_key: String,
}

impl LeptosWorkspaceSnapshot {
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

/// The Leptos builder backend.
#[async_trait]
pub trait LeptosKvmBuilder: Send + Sync {
    /// Stable identifier for this builder implementation.
    fn builder_name(&self) -> &'static str;

    /// Provision an isolated KVM microVM workspace for Leptos builds.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn provision_workspace(&self, spec: &LeptosWorkspaceSpec) -> Result<LeptosWorkspace, Error>;

    /// Sync raw `Cargo.toml` into the workspace.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn sync_cargo_toml(&self, workspace_id: &str, cargo_toml: &str) -> Result<(), Error>;

    /// Read a workspace file back out (base64 transport).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn read_workspace_file(&self, workspace_id: &str, guest_path: &str) -> Result<Vec<u8>, Error>;

    /// Run one Leptos job honoring cwd and POSIX `export` env.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn run_job(&self, workspace_id: &str, job: &LeptosJobSpec) -> Result<LeptosJobOutcome, Error>;

    /// Snapshot the warm build cache (Merkle CoW checkpoint).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn snapshot_build_cache(&self, workspace_id: &str, cache_key: &str) -> Result<LeptosWorkspaceSnapshot, Error>;

    /// Fan out N-way parallel CoW feature-matrix execution from a snapshot
    /// using isolated engine clones, registering each branch on the parent
    /// engine AND the parent domain tracker map.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when the fanout width exceeds
    /// [`MAX_FANOUT_WIDTH`] or no branch can be forked.
    async fn fanout_jobs_cow(
        &self,
        workspace_id: &str,
        snap: &LeptosWorkspaceSnapshot,
        jobs: &[LeptosJobSpec],
    ) -> Result<LeptosMatrixReport, Error>;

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

/// Shared, `Arc`-able state for [`ChronoVmLeptosBuilder`].
#[derive(Debug)]
struct BuilderState {
    engine: ChronoVmEngine,
    workspaces: RwLock<HashMap<String, LeptosWorkspace>>,
    snapshots: RwLock<HashMap<String, LeptosWorkspaceSnapshot>>,
}

/// Concrete Leptos builder backed by ChronoVM.
#[derive(Debug, Clone)]
pub struct ChronoVmLeptosBuilder {
    state: Arc<BuilderState>,
}

impl ChronoVmLeptosBuilder {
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
    async fn track_workspace(&self, ws: &LeptosWorkspace) {
        self.state
            .workspaces
            .write()
            .await
            .insert(ws.workspace_id.clone(), ws.clone());
    }

    /// Retrieve a tracked workspace.
    #[must_use]
    pub async fn get_workspace(&self, workspace_id: &str) -> Option<LeptosWorkspace> {
        self.state.workspaces.read().await.get(workspace_id).cloned()
    }

    /// Number of tracked workspaces.
    #[must_use]
    pub async fn tracked_workspace_count(&self) -> usize {
        self.state.workspaces.read().await.len()
    }

    /// Store a snapshot in the domain tracker.
    pub async fn track_snapshot(&self, snap: &LeptosWorkspaceSnapshot) {
        self.state
            .snapshots
            .write()
            .await
            .insert(snap.cache_key.clone(), snap.clone());
    }

    /// Retrieve a tracked snapshot by cache key.
    #[must_use]
    pub async fn get_snapshot(&self, cache_key: &str) -> Option<LeptosWorkspaceSnapshot> {
        self.state.snapshots.read().await.get(cache_key).cloned()
    }

    /// Number of tracked snapshots.
    #[must_use]
    pub async fn tracked_snapshot_count(&self) -> usize {
        self.state.snapshots.read().await.len()
    }

    /// Look up a tracked workspace or fail with a state error.
    async fn require_workspace(&self, workspace_id: &str) -> Result<LeptosWorkspace, Error> {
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

    /// Merge workspace-level and job-level env; job wins.
    fn merge_env(env_level: &[(String, String)], job: &LeptosJobSpec) -> Vec<(String, String)> {
        let mut merged = env_level.to_vec();
        merged.extend(job.env.iter().cloned());
        merged
    }

    /// Render and exec a prepared job against a sandbox.
    async fn exec_job_in_sandbox(
        engine: &ChronoVmEngine,
        sandbox_id: &str,
        workspace_id: &str,
        job: &LeptosJobSpec,
        merged_env: &[(String, String)],
        default_workdir: &str,
    ) -> Result<LeptosJobOutcome, Error> {
        let env_pairs: Vec<(&str, &str)> = merged_env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();

        let leptos_cmd = job.rendered_command()?;

        // Default cwd to the workspace workdir when unset.
        let default_cwd = default_workdir.trim();
        let cwd = job
            .cwd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| (!default_cwd.is_empty()).then_some(default_cwd));
        let cwd = cwd.filter(|s| !s.is_empty());
        let prepared = build_env_and_cwd_command(&leptos_cmd, cwd, &env_pairs);

        let started = Instant::now();
        let out = engine
            .exec_in(sandbox_id, &prepared, None, job.timeout_secs)
            .await?;
        Ok(LeptosJobOutcome {
            job_id: job.job_id.clone(),
            subcommand: job.subcommand,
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
impl LeptosKvmBuilder for ChronoVmLeptosBuilder {
    fn builder_name(&self) -> &'static str {
        "chronovm-leptos-builder"
    }

    async fn provision_workspace(&self, spec: &LeptosWorkspaceSpec) -> Result<LeptosWorkspace, Error> {
        spec.validate()?;
        let sandbox_id = self
            .state
            .engine
            .create_registered_sandbox(&spec.workspace_id, &spec.template, spec.vcpus, spec.mem_mib)
            .await?;
        let ws = LeptosWorkspace {
            workspace_id: spec.workspace_id.clone(),
            sandbox_id,
            template: spec.template.clone(),
            workdir: spec.workdir.clone(),
            vcpus: spec.vcpus,
            mem_mib: spec.mem_mib,
            env_vars: spec.env_vars.clone(),
            cargo_toml_path: spec.cargo_toml_path(),
            frozen: false,
        };
        self.track_workspace(&ws).await;
        tracing::info!(
            "provisioned leptos workspace {} on {}",
            ws.workspace_id,
            ws.sandbox_id
        );
        Ok(ws)
    }

    async fn sync_cargo_toml(&self, workspace_id: &str, cargo_toml: &str) -> Result<(), Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if cargo_toml.trim().is_empty() {
            return Err(Error::Invalid(
                "Cargo.toml content must not be empty".to_string(),
            ));
        }
        let ws = self.require_workspace(workspace_id).await?;
        self.state
            .engine
            .write_file_bytes(
                &ws.sandbox_id,
                &ws.cargo_toml_path,
                cargo_toml.as_bytes(),
                None,
            )
            .await?;
        tracing::debug!("synced Cargo.toml into workspace {workspace_id}");
        Ok(())
    }

    async fn read_workspace_file(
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

    async fn run_job(
        &self,
        workspace_id: &str,
        job: &LeptosJobSpec,
    ) -> Result<LeptosJobOutcome, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        job.validate()?;
        let ws = self.require_workspace(workspace_id).await?;

        let merged = Self::merge_env(&ws.env_vars, job);
        Self::exec_job_in_sandbox(
            &self.state.engine,
            &ws.sandbox_id,
            workspace_id,
            job,
            &merged,
            &ws.workdir,
        )
        .await
    }

    async fn snapshot_build_cache(
        &self,
        workspace_id: &str,
        cache_key: &str,
    ) -> Result<LeptosWorkspaceSnapshot, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if cache_key.trim().is_empty() {
            return Err(Error::Invalid("cache_key must not be empty".to_string()));
        }
        // Deterministic snapshot content key: workspace identity + the
        // caller-supplied cache key. Callers with identical inputs dedup on
        // the same key.
        let full_cache_key = format!("leptos:{workspace_id}:{cache_key}");
        let sandbox_id = self.resolve_sandbox(workspace_id).await?;
        let checkpoint_id = self.state.engine.checkpoint_sandbox(&sandbox_id).await?;
        let snap = LeptosWorkspaceSnapshot::new(workspace_id, checkpoint_id.clone(), full_cache_key);
        snap.validate()?;
        self.track_snapshot(&snap).await;
        tracing::debug!(
            "snapshotted workspace {workspace_id} as {checkpoint_id} (cache_key {})",
            snap.cache_key
        );
        Ok(snap)
    }

    async fn fanout_jobs_cow(
        &self,
        workspace_id: &str,
        snap: &LeptosWorkspaceSnapshot,
        jobs: &[LeptosJobSpec],
    ) -> Result<LeptosMatrixReport, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        snap.validate()?;
        if jobs.is_empty() {
            return Err(Error::Invalid("fanout jobs must not be empty".to_string()));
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

        let mut outcomes = Vec::with_capacity(jobs.len());
        let mut first_err: Option<Error> = None;

        for (branch_idx, job) in jobs.iter().enumerate() {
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
                    let branch_ws = LeptosWorkspace {
                        workspace_id: branch_id.clone(),
                        sandbox_id: id.clone(),
                        template: parent.template.clone(),
                        workdir: parent.workdir.clone(),
                        vcpus: parent.vcpus,
                        mem_mib: parent.mem_mib,
                        env_vars: parent.env_vars.clone(),
                        cargo_toml_path: parent.cargo_toml_path.clone(),
                        frozen: false,
                    };
                    self.track_workspace(&branch_ws).await;

                    let merged = Self::merge_env(&branch_ws.env_vars, job);
                    let job_result = Self::exec_job_in_sandbox(
                        &self.state.engine,
                        &id,
                        workspace_id,
                        job,
                        &merged,
                        &branch_ws.workdir,
                    )
                    .await;
                    match job_result {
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

        let mut report = LeptosMatrixReport {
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

/// Default Leptos workspace workdir inside the microVM.
pub const DEFAULT_LEPTOS_WORKDIR: &str = "/workspace";