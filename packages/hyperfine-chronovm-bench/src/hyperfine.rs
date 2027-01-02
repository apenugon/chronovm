//! Hyperfine benchmark abstractions and the ChronoVM benchmark backend.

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

/// Why a Hyperfine benchmark runs inside a ChronoVM microVM rather than a
/// local shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HyperfineBenchReason {
    /// A/B commit and parameter-sweep shards are speculative and branchable
    /// via CoW fanout.
    ParallelCoWFanout,
    /// Untrusted contributors and contributor PRs need hardware isolation.
    UntrustedContributors,
    /// Timing-sensitive microbenchmarks need the full Linux syscall surface
    /// and a quiet KVM guest for stable measurements.
    TimingIsolationRequired,
    /// Platform-specific native deps escape into host-specific paths and must
    /// be sandboxed.
    PlatformIsolationRequired,
    /// Idle warm benchmark workspaces should cost nothing between sweeps.
    IdleCostFreeze,
    /// Explicit operator override.
    ExplicitPolicyOverride,
}

impl HyperfineBenchReason {
    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ParallelCoWFanout => "parallel_cow_fanout",
            Self::UntrustedContributors => "untrusted_contributors",
            Self::TimingIsolationRequired => "timing_isolation_required",
            Self::PlatformIsolationRequired => "platform_isolation_required",
            Self::IdleCostFreeze => "idle_cost_freeze",
            Self::ExplicitPolicyOverride => "explicit_policy_override",
        }
    }
}

/// Export format rendered by `hyperfine` for a benchmark run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum HyperfineExportFormat {
    /// `--export-json <path>`: machine-readable JSON results.
    #[default]
    Json,
    /// `--export-markdown <path>`: human-readable Markdown table.
    Markdown,
    /// `--export-csv <path>`: comma-separated values.
    Csv,
}

impl HyperfineExportFormat {
    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Markdown => "markdown",
            Self::Csv => "csv",
        }
    }

    /// The `hyperfine` flag this format renders.
    #[must_use]
    pub const fn cli_flag(self) -> &'static str {
        match self {
            Self::Json => "--export-json",
            Self::Markdown => "--export-markdown",
            Self::Csv => "--export-csv",
        }
    }

    /// Conventional default export file name for this format.
    #[must_use]
    pub const fn default_file_name(self) -> &'static str {
        match self {
            Self::Json => "hyperfine-results.json",
            Self::Markdown => "hyperfine-results.md",
            Self::Csv => "hyperfine-results.csv",
        }
    }
}

/// Specification of a Hyperfine benchmark workspace microVM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HyperfineWorkspaceSpec {
    /// Logical workspace id (Hyperfine-side handle).
    pub workspace_id: String,
    /// Absolute working directory inside the microVM (the benchmark root).
    pub workdir: String,
    /// Sandbox template id.
    pub template: String,
    /// vCPU count.
    pub vcpus: u32,
    /// Memory (MiB).
    pub mem_mib: u32,
    /// POSIX environment variables applied to every `hyperfine` invocation.
    pub env_vars: Vec<(String, String)>,
}

impl HyperfineWorkspaceSpec {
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

    /// Guest path of the synced bench script inside the microVM.
    #[must_use]
    pub fn bench_script_path(&self) -> String {
        let dir = self.workdir.trim_end_matches('/');
        format!("{dir}/run_bench.sh")
    }

    /// Guest path of the default export directory.
    #[must_use]
    pub fn export_dir(&self) -> String {
        let dir = self.workdir.trim_end_matches('/');
        format!("{dir}/.hyperfine/results")
    }

    /// Guest path of the hyperfine result JSON, if exported.
    #[must_use]
    pub fn export_json_path(&self) -> String {
        let dir = self.export_dir();
        format!("{dir}/hyperfine-results.json")
    }
}

/// Clamp a mem_mib value to a sane positive range.
fn mib_sanitize(mem_mib: u32) -> u32 {
    if mem_mib == 0 { 1 } else { mem_mib }
}

/// One Hyperfine benchmark executed inside a workspace: a `hyperfine`
/// invocation across an A/B commit or parameter-sweep shard.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HyperfineBenchSpec {
    /// Stable benchmark id (used to correlate fanout branches).
    pub bench_id: String,
    /// Runner command invoked inside the microVM (typically `hyperfine`).
    pub runner_cmd: String,
    /// The shell commands to benchmark (passed as `hyperfine <command>...`).
    pub commands: Vec<String>,
    /// `--warmup <n>` warmup runs per command.
    pub warmup_runs: u32,
    /// `--min-runs <n>` minimum measurement runs per command.
    pub min_runs: u32,
    /// Optional `--prepare <cmd>` preparation command.
    pub prepare_cmd: Option<String>,
    /// Optional export format.
    pub export_format: Option<HyperfineExportFormat>,
    /// Optional export path (defaults to workdir-relative file name).
    pub export_path: Option<String>,
    /// `--shell=none` (run commands directly without a shell).
    pub shell_none: bool,
    /// Optional working directory (defaults to the workspace workdir).
    pub cwd: Option<String>,
    /// POSIX environment variables for this invocation only.
    pub env: Vec<(String, String)>,
    /// Optional wall-clock timeout in seconds.
    pub timeout_secs: Option<u64>,
}

impl HyperfineBenchSpec {
    /// Build a minimal `hyperfine` benchmark spec.
    #[must_use]
    pub fn new(
        bench_id: impl Into<String>,
        runner_cmd: impl Into<String>,
        command: impl Into<String>,
    ) -> Self {
        Self {
            bench_id: bench_id.into(),
            runner_cmd: runner_cmd.into(),
            commands: vec![command.into()],
            warmup_runs: 1,
            min_runs: 10,
            prepare_cmd: None,
            export_format: None,
            export_path: None,
            shell_none: false,
            cwd: None,
            env: Vec::new(),
            timeout_secs: None,
        }
    }

    /// Set the benchmark commands (A/B commit or parameter sweep).
    #[must_use]
    pub fn with_commands<I, S>(mut self, commands: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.commands = commands.into_iter().map(Into::into).collect();
        self
    }

    /// Set the `--warmup` count.
    #[must_use]
    pub fn with_warmup(mut self, warmup: u32) -> Self {
        self.warmup_runs = warmup;
        self
    }

    /// Set the `--min-runs` count.
    #[must_use]
    pub fn with_min_runs(mut self, min_runs: u32) -> Self {
        self.min_runs = min_runs;
        self
    }

    /// Attach a `--prepare` command.
    #[must_use]
    pub fn with_prepare(mut self, cmd: impl Into<String>) -> Self {
        self.prepare_cmd = Some(cmd.into());
        self
    }

    /// Attach an export format.
    #[must_use]
    pub fn with_export_format(mut self, format: HyperfineExportFormat) -> Self {
        self.export_format = Some(format);
        self
    }

    /// Attach an export path.
    #[must_use]
    pub fn with_export_path(mut self, path: impl Into<String>) -> Self {
        self.export_path = Some(path.into());
        self
    }

    /// Enable `--shell=none`.
    #[must_use]
    pub fn with_shell_none(mut self) -> Self {
        self.shell_none = true;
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

    /// Validate bench spec fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.bench_id.trim().is_empty() {
            return Err(Error::Invalid("bench_id must not be empty".to_string()));
        }
        if self.runner_cmd.trim().is_empty() {
            return Err(Error::Invalid("runner_cmd must not be empty".to_string()));
        }
        if self.commands.is_empty() {
            return Err(Error::Invalid("commands must not be empty".to_string()));
        }
        for cmd in &self.commands {
            if cmd.trim().is_empty() {
                return Err(Error::Invalid("commands must not contain blank entries".to_string()));
            }
        }
        if self.warmup_runs == 0 {
            return Err(Error::Invalid("warmup_runs must be > 0".to_string()));
        }
        if self.min_runs == 0 {
            return Err(Error::Invalid("min_runs must be > 0".to_string()));
        }
        if let Some(path) = self.prepare_cmd.as_deref() {
            if path.trim().is_empty() {
                return Err(Error::Invalid("prepare_cmd must not be blank".to_string()));
            }
        }
        if let Some(path) = self.export_path.as_deref() {
            if path.trim().is_empty() {
                return Err(Error::Invalid("export_path must not be blank".to_string()));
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

    /// Render the `hyperfine --warmup ...` CLI invocation with safe POSIX
    /// quoting.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when the runner command is blank.
    pub fn rendered_command(&self) -> Result<String, Error> {
        build_hyperfine_command(self)
    }
}

/// Render the `hyperfine --warmup ... --min-runs ... --export-json ...` CLI
/// invocation from a bench spec with safe POSIX quoting.
///
/// The rendered command is
/// `<runner_cmd> [--shell=none] [--prepare <p>] --warmup <n> --min-runs <n>
/// [--export-json|--export-markdown|--export-csv <path>] <command>...`. Every
/// token that can contain spaces or quotes is POSIX-quoted so spaces, quotes,
/// and `$` pass through literally.
///
/// # Errors
/// Returns [`Error::Invalid`] when `spec.runner_cmd` is blank, `spec.commands`
/// is empty, or any command entry is blank.
#[must_use = "the rendered command should be executed or inspected"]
pub fn build_hyperfine_command(spec: &HyperfineBenchSpec) -> Result<String, Error> {
    let runner = spec.runner_cmd.trim();
    if runner.is_empty() {
        return Err(Error::Invalid(
            "hyperfine requires a non-empty runner command".to_string(),
        ));
    }
    if spec.commands.is_empty() {
        return Err(Error::Invalid(
            "hyperfine requires at least one benchmark command".to_string(),
        ));
    }
    for cmd in &spec.commands {
        if cmd.trim().is_empty() {
            return Err(Error::Invalid(
                "hyperfine commands must not contain blank entries".to_string(),
            ));
        }
    }

    let mut parts: Vec<String> = vec![shell_quote(runner)];

    if spec.shell_none {
        parts.push("--shell=none".to_string());
    }
    if let Some(prepare) = spec.prepare_cmd.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        parts.push("--prepare".to_string());
        parts.push(shell_quote(prepare));
    }

    parts.push("--warmup".to_string());
    parts.push(spec.warmup_runs.to_string());
    parts.push("--min-runs".to_string());
    parts.push(spec.min_runs.to_string());

    if let Some(format) = spec.export_format {
        let path = spec
            .export_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(format.default_file_name());
        parts.push(format.cli_flag().to_string());
        parts.push(shell_quote(path));
    }

    for cmd in &spec.commands {
        parts.push(shell_quote(cmd));
    }

    Ok(parts.join(" "))
}

/// Result of one Hyperfine benchmark execution.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HyperfineBenchOutcome {
    /// Benchmark id this outcome belongs to.
    pub bench_id: String,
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

impl HyperfineBenchOutcome {
    /// True when the benchmark exited successfully.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

/// Aggregated report of an N-way parallel CoW benchmark fanout.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HyperfineFanoutReport {
    /// Merkle CoW checkpoint id every branch was forked from.
    pub checkpoint_id: String,
    /// Per-branch benchmark outcomes (sorted by branch order).
    pub outcomes: Vec<HyperfineBenchOutcome>,
    /// Count of benchmarks with exit code 0.
    pub passed: usize,
    /// Count of benchmarks with non-zero exit code.
    pub failed: usize,
}

impl HyperfineFanoutReport {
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

/// Handle for one open Hyperfine benchmark workspace.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HyperfineWorkspace {
    /// Logical workspace id.
    pub workspace_id: String,
    /// Concrete ChronoVM sandbox id.
    pub sandbox_id: String,
    /// Template the workspace was created from.
    pub template: String,
    /// Working directory inside the microVM (the benchmark root).
    pub workdir: String,
    /// vCPU count the workspace was created with.
    pub vcpus: u32,
    /// Memory (MiB) the workspace was created with.
    pub mem_mib: u32,
    /// POSIX environment variables from the spec, applied to every benchmark.
    pub env_vars: Vec<(String, String)>,
    /// Guest path of the synced bench script.
    pub bench_script_path: String,
    /// Whether the workspace is currently frozen at `$0/hr`.
    pub frozen: bool,
}

impl HyperfineWorkspace {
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

/// A Merkle CoW snapshot of a warm Hyperfine benchmark workspace.
///
/// `cache_key` is a deterministic content key that lets orchestrators
/// deduplicate identical snapshots and hit warm CoW forks.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HyperfineWorkspaceSnapshot {
    /// Logical workspace id the snapshot was captured from.
    pub workspace_id: String,
    /// ChronoVM Merkle CoW checkpoint id.
    pub checkpoint_id: String,
    /// Deterministic content/cache key for deduplication.
    pub cache_key: String,
}

impl HyperfineWorkspaceSnapshot {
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

/// The Hyperfine benchmark backend.
#[async_trait]
pub trait HyperfineKvmBench: Send + Sync {
    /// Stable identifier for this bench implementation.
    fn bench_name(&self) -> &'static str;

    /// Provision an isolated KVM microVM workspace for Hyperfine benchmarks.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn provision_workspace(
        &self,
        spec: &HyperfineWorkspaceSpec,
    ) -> Result<HyperfineWorkspace, Error>;

    /// Sync a bench script (or any staged file) into the workspace.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn sync_bench_script(
        &self,
        workspace_id: &str,
        guest_path: &str,
        content: &str,
    ) -> Result<(), Error>;

    /// Read an exported benchmark file back out (base64 transport).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn read_export_file(&self, workspace_id: &str, guest_path: &str) -> Result<Vec<u8>, Error>;

    /// Run one Hyperfine benchmark honoring cwd and POSIX `export` env.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn run_bench(
        &self,
        workspace_id: &str,
        bench: &HyperfineBenchSpec,
    ) -> Result<HyperfineBenchOutcome, Error>;

    /// Snapshot the warm benchmark workspace via Merkle CoW.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn snapshot_bench_workspace(
        &self,
        workspace_id: &str,
        cache_key: &str,
    ) -> Result<HyperfineWorkspaceSnapshot, Error>;

    /// Fan out N-way parallel CoW benchmark execution from a snapshot using
    /// isolated engine clones, registering each branch on the parent engine AND
    /// the parent domain tracker map.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when the fanout width exceeds
    /// [`MAX_FANOUT_WIDTH`] or no branch can be forked.
    async fn fanout_benches_cow(
        &self,
        workspace_id: &str,
        snap: &HyperfineWorkspaceSnapshot,
        benches: &[HyperfineBenchSpec],
    ) -> Result<HyperfineFanoutReport, Error>;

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

/// Shared, `Arc`-able state for [`ChronoVmHyperfineBench`].
#[derive(Debug)]
struct BenchState {
    engine: ChronoVmEngine,
    workspaces: RwLock<HashMap<String, HyperfineWorkspace>>,
    snapshots: RwLock<HashMap<String, HyperfineWorkspaceSnapshot>>,
}

/// Concrete Hyperfine benchmark backend backed by ChronoVM.
#[derive(Debug, Clone)]
pub struct ChronoVmHyperfineBench {
    state: Arc<BenchState>,
}

impl ChronoVmHyperfineBench {
    /// Build from engine.
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self {
            state: Arc::new(BenchState {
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
    async fn track_workspace(&self, ws: &HyperfineWorkspace) {
        self.state
            .workspaces
            .write()
            .await
            .insert(ws.workspace_id.clone(), ws.clone());
    }

    /// Retrieve a tracked workspace.
    #[must_use]
    pub async fn get_workspace(&self, workspace_id: &str) -> Option<HyperfineWorkspace> {
        self.state.workspaces.read().await.get(workspace_id).cloned()
    }

    /// Number of tracked workspaces.
    #[must_use]
    pub async fn tracked_workspace_count(&self) -> usize {
        self.state.workspaces.read().await.len()
    }

    /// Store a snapshot in the domain tracker.
    pub async fn track_snapshot(&self, snap: &HyperfineWorkspaceSnapshot) {
        self.state
            .snapshots
            .write()
            .await
            .insert(snap.cache_key.clone(), snap.clone());
    }

    /// Retrieve a tracked snapshot by cache key.
    #[must_use]
    pub async fn get_snapshot(&self, cache_key: &str) -> Option<HyperfineWorkspaceSnapshot> {
        self.state.snapshots.read().await.get(cache_key).cloned()
    }

    /// Number of tracked snapshots.
    #[must_use]
    pub async fn tracked_snapshot_count(&self) -> usize {
        self.state.snapshots.read().await.len()
    }

    /// Look up a tracked workspace or fail with a state error.
    async fn require_workspace(&self, workspace_id: &str) -> Result<HyperfineWorkspace, Error> {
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

    /// Merge workspace-level and bench-level env; bench wins.
    fn merge_env(env_level: &[(String, String)], bench: &HyperfineBenchSpec) -> Vec<(String, String)> {
        let mut merged = env_level.to_vec();
        merged.extend(bench.env.iter().cloned());
        merged
    }

    /// Render and exec a prepared benchmark against a sandbox.
    async fn exec_bench_in_sandbox(
        engine: &ChronoVmEngine,
        sandbox_id: &str,
        workspace_id: &str,
        bench: &HyperfineBenchSpec,
        merged_env: &[(String, String)],
        default_workdir: &str,
    ) -> Result<HyperfineBenchOutcome, Error> {
        let env_pairs: Vec<(&str, &str)> = merged_env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();

        let hyperfine_cmd = bench.rendered_command()?;

        // Default cwd to the workspace workdir when unset.
        let default_cwd = default_workdir.trim();
        let cwd = bench
            .cwd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| (!default_cwd.is_empty()).then_some(default_cwd));
        let cwd = cwd.filter(|s| !s.is_empty());
        let prepared = build_env_and_cwd_command(&hyperfine_cmd, cwd, &env_pairs);

        let started = Instant::now();
        let out = engine
            .exec_in(sandbox_id, &prepared, None, bench.timeout_secs)
            .await?;
        Ok(HyperfineBenchOutcome {
            bench_id: bench.bench_id.clone(),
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
impl HyperfineKvmBench for ChronoVmHyperfineBench {
    fn bench_name(&self) -> &'static str {
        "chronovm-hyperfine-bench"
    }

    async fn provision_workspace(&self, spec: &HyperfineWorkspaceSpec) -> Result<HyperfineWorkspace, Error> {
        spec.validate()?;
        let sandbox_id = self
            .state
            .engine
            .create_registered_sandbox(&spec.workspace_id, &spec.template, spec.vcpus, spec.mem_mib)
            .await?;
        let ws = HyperfineWorkspace {
            workspace_id: spec.workspace_id.clone(),
            sandbox_id,
            template: spec.template.clone(),
            workdir: spec.workdir.clone(),
            vcpus: spec.vcpus,
            mem_mib: spec.mem_mib,
            env_vars: spec.env_vars.clone(),
            bench_script_path: spec.bench_script_path(),
            frozen: false,
        };
        self.track_workspace(&ws).await;
        tracing::info!(
            "provisioned hyperfine workspace {} on {}",
            ws.workspace_id,
            ws.sandbox_id
        );
        Ok(ws)
    }

    async fn sync_bench_script(
        &self,
        workspace_id: &str,
        guest_path: &str,
        content: &str,
    ) -> Result<(), Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if guest_path.trim().is_empty() {
            return Err(Error::Invalid("guest_path must not be empty".to_string()));
        }
        if content.trim().is_empty() {
            return Err(Error::Invalid(
                "bench script content must not be empty".to_string(),
            ));
        }
        let ws = self.require_workspace(workspace_id).await?;
        self.state
            .engine
            .write_file_bytes(
                &ws.sandbox_id,
                guest_path,
                content.as_bytes(),
                None,
            )
            .await?;
        tracing::debug!("synced bench script into workspace {workspace_id}");
        Ok(())
    }

    async fn read_export_file(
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

    async fn run_bench(
        &self,
        workspace_id: &str,
        bench: &HyperfineBenchSpec,
    ) -> Result<HyperfineBenchOutcome, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        bench.validate()?;
        let ws = self.require_workspace(workspace_id).await?;

        let merged = Self::merge_env(&ws.env_vars, bench);
        Self::exec_bench_in_sandbox(
            &self.state.engine,
            &ws.sandbox_id,
            workspace_id,
            bench,
            &merged,
            &ws.workdir,
        )
        .await
    }

    async fn snapshot_bench_workspace(
        &self,
        workspace_id: &str,
        cache_key: &str,
    ) -> Result<HyperfineWorkspaceSnapshot, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if cache_key.trim().is_empty() {
            return Err(Error::Invalid("cache_key must not be empty".to_string()));
        }
        // Deterministic snapshot content key: workspace identity + the
        // caller-supplied cache key. Callers with identical inputs dedup on
        // the same key.
        let full_cache_key = format!("hyperfine:{workspace_id}:{cache_key}");
        let sandbox_id = self.resolve_sandbox(workspace_id).await?;
        let checkpoint_id = self.state.engine.checkpoint_sandbox(&sandbox_id).await?;
        let snap = HyperfineWorkspaceSnapshot::new(workspace_id, checkpoint_id.clone(), full_cache_key);
        snap.validate()?;
        self.track_snapshot(&snap).await;
        tracing::debug!(
            "snapshotted workspace {workspace_id} as {checkpoint_id} (cache_key {})",
            snap.cache_key
        );
        Ok(snap)
    }

    async fn fanout_benches_cow(
        &self,
        workspace_id: &str,
        snap: &HyperfineWorkspaceSnapshot,
        benches: &[HyperfineBenchSpec],
    ) -> Result<HyperfineFanoutReport, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        snap.validate()?;
        if benches.is_empty() {
            return Err(Error::Invalid("fanout benches must not be empty".to_string()));
        }
        if benches.len() > MAX_FANOUT_WIDTH {
            return Err(Error::Invalid(format!(
                "fanout width {} exceeds max {MAX_FANOUT_WIDTH}",
                benches.len()
            )));
        }
        for bench in benches {
            bench.validate()?;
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

        let mut outcomes = Vec::with_capacity(benches.len());
        let mut first_err: Option<Error> = None;

        for (branch_idx, bench) in benches.iter().enumerate() {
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
                    let branch_ws = HyperfineWorkspace {
                        workspace_id: branch_id.clone(),
                        sandbox_id: id.clone(),
                        template: parent.template.clone(),
                        workdir: parent.workdir.clone(),
                        vcpus: parent.vcpus,
                        mem_mib: parent.mem_mib,
                        env_vars: parent.env_vars.clone(),
                        bench_script_path: parent.bench_script_path.clone(),
                        frozen: false,
                    };
                    self.track_workspace(&branch_ws).await;

                    let merged = Self::merge_env(&branch_ws.env_vars, bench);
                    let bench_result = Self::exec_bench_in_sandbox(
                        &self.state.engine,
                        &id,
                        workspace_id,
                        bench,
                        &merged,
                        &branch_ws.workdir,
                    )
                    .await;
                    match bench_result {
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

        let mut report = HyperfineFanoutReport {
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

/// Derive a deterministic content cache key for a set of imported file payloads
/// (path + bytes). Handy for CoW dedup: identical inputs produce the same key
/// and can reuse a warm snapshot.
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

/// Default Hyperfine benchmark workspace workdir inside the microVM.
pub const DEFAULT_HYPERFINE_WORKDIR: &str = "/workspace";