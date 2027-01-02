//! Foundry runner abstractions and the ChronoVM runner backend.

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

/// Why a Foundry `forge` build/test/coverage/snapshot environment runs inside a
/// ChronoVM microVM rather than a local shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FoundryEnvReason {
    /// Test/fuzz/invariant/gas-snapshot shards are speculative and branchable
    /// via CoW fanout.
    ParallelCoWFanout,
    /// Untrusted audits and contributor contracts need hardware isolation.
    UntrustedAudits,
    /// Solidity compilation needs the Foundry toolchain and full Linux syscalls
    /// for the `svm` solc version manager.
    SolcToolchainRequired,
    /// FFI cheatcode jobs escape into the host shell and must be sandboxed.
    FfiCheatcodeIsolation,
    /// Idle warm `out/` + `cache/` workspaces should cost nothing between
    /// shard runs.
    IdleCostFreeze,
    /// Explicit operator override.
    ExplicitPolicyOverride,
}

impl FoundryEnvReason {
    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ParallelCoWFanout => "parallel_cow_fanout",
            Self::UntrustedAudits => "untrusted_audits",
            Self::SolcToolchainRequired => "solc_toolchain_required",
            Self::FfiCheatcodeIsolation => "ffi_cheatcode_isolation",
            Self::IdleCostFreeze => "idle_cost_freeze",
            Self::ExplicitPolicyOverride => "explicit_policy_override",
        }
    }
}

/// Foundry `forge` subcommand family executed inside the microVM.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForgeAction {
    /// `forge build` — compile Solidity contracts into `out/`.
    Build,
    /// `forge test` — run the test suite (unit, fuzz, and invariant tests).
    Test,
    /// `forge coverage` — Solidity line/branch coverage report.
    Coverage,
    /// `forge snapshot` — gas snapshot diff against `out/`.
    Snapshot,
}

impl ForgeAction {
    /// Coerce into the `forge` subcommand word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Build => "build",
            Self::Test => "test",
            Self::Coverage => "coverage",
            Self::Snapshot => "snapshot",
        }
    }

    /// True when the action runs (or implies running) tests.
    #[must_use]
    pub const fn runs_tests(self) -> bool {
        matches!(self, Self::Test)
    }
}

/// Conventional artifact path for one Foundry action, relative to the workspace
/// workdir inside the microVM.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForgeArtifactKind {
    /// Compiled contract artifacts (`out/`).
    CompiledArtifacts,
    /// Foundry build cache (`cache/`).
    BuildCache,
    /// Coverage LCOV report.
    CoverageLcov,
    /// Gas snapshot diff file.
    GasSnapshot,
    /// JSON test report.
    TestReportJson,
}

impl ForgeArtifactKind {
    /// Coerce into the action whose output this artifact kind belongs to.
    #[must_use]
    pub const fn action(self) -> ForgeAction {
        match self {
            Self::CompiledArtifacts | Self::BuildCache => ForgeAction::Build,
            Self::CoverageLcov => ForgeAction::Coverage,
            Self::GasSnapshot => ForgeAction::Snapshot,
            Self::TestReportJson => ForgeAction::Test,
        }
    }

    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CompiledArtifacts => "compiled_artifacts",
            Self::BuildCache => "build_cache",
            Self::CoverageLcov => "coverage_lcov",
            Self::GasSnapshot => "gas_snapshot",
            Self::TestReportJson => "test_report_json",
        }
    }

    /// Conventional artifact path for this kind under `workdir`.
    #[must_use]
    pub fn artifact_path(self, workdir: &str) -> String {
        let dir = workdir.trim_end_matches('/');
        let tail = match self {
            Self::CompiledArtifacts => "out",
            Self::BuildCache => "cache",
            Self::CoverageLcov => "lcov.info",
            Self::GasSnapshot => ".gas-snapshot",
            Self::TestReportJson => "forge-test-report.json",
        };
        format!("{dir}/{tail}")
    }
}

/// Specification of a Foundry runner workspace microVM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FoundryWorkspaceSpec {
    /// Logical workspace id (Foundry-side handle).
    pub workspace_id: String,
    /// Absolute working directory inside the microVM (the Foundry repo root).
    pub workdir: String,
    /// Sandbox template id.
    pub template: String,
    /// vCPU count.
    pub vcpus: u32,
    /// Memory (MiB).
    pub mem_mib: u32,
    /// POSIX environment variables applied to every `forge` invocation.
    pub env_vars: Vec<(String, String)>,
}

impl FoundryWorkspaceSpec {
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

    /// Guest path of the synced `foundry.toml` inside the microVM.
    #[must_use]
    pub fn foundry_toml_path(&self) -> String {
        let dir = self.workdir.trim_end_matches('/');
        format!("{dir}/foundry.toml")
    }

    /// Guest path of the synced `remappings.txt`, if any.
    #[must_use]
    pub fn remappings_path(&self) -> String {
        let dir = self.workdir.trim_end_matches('/');
        format!("{dir}/remappings.txt")
    }
}

/// Clamp a mem_mib value to a sane positive range.
fn mib_sanitize(mem_mib: u32) -> u32 {
    if mem_mib == 0 { 1 } else { mem_mib }
}

/// One Foundry job executed inside a workspace: a `forge build`, a `forge test`
/// shard (unit/fuzz/invariant), a `forge coverage` pass, or a `forge snapshot`
/// gas diff.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ForgeJobSpec {
    /// Stable job id (used to correlate fanout branches).
    pub job_id: String,
    /// `forge` subcommand family this job runs.
    pub action: ForgeAction,
    /// Runner command invoked inside the microVM (typically `forge`).
    pub runner_cmd: String,
    /// Optional contract selector (`--match-contract`).
    pub match_contract: Option<String>,
    /// Optional test selector (`--match-test`).
    pub match_test: Option<String>,
    /// Optional fuzz run count (`--fuzz-runs`).
    pub fuzz_runs: Option<u32>,
    /// Optional deterministic fuzz seed (`--fuzz-seed`).
    pub fuzz_seed: Option<String>,
    /// Allow (or force) FFI cheatcodes (`--ffi` / `--no-ffi`).
    pub ffi: bool,
    /// Emit machine-readable JSON (`--json`).
    pub json_output: bool,
    /// Optional profile override (`--profile`).
    pub profile: Option<String>,
    /// Optional working directory (defaults to the workspace workdir).
    pub cwd: Option<String>,
    /// POSIX environment variables for this invocation only.
    pub env: Vec<(String, String)>,
    /// Optional wall-clock timeout in seconds.
    pub timeout_secs: Option<u64>,
}

impl ForgeJobSpec {
    /// Build a minimal `forge build` spec.
    #[must_use]
    pub fn new(job_id: impl Into<String>, runner_cmd: impl Into<String>) -> Self {
        Self {
            job_id: job_id.into(),
            action: ForgeAction::Build,
            runner_cmd: runner_cmd.into(),
            match_contract: None,
            match_test: None,
            fuzz_runs: None,
            fuzz_seed: None,
            ffi: false,
            json_output: false,
            profile: None,
            cwd: None,
            env: Vec::new(),
            timeout_secs: None,
        }
    }

    /// Set the `forge` action.
    #[must_use]
    pub fn with_action(mut self, action: ForgeAction) -> Self {
        self.action = action;
        self
    }

    /// Attach a `--match-contract` selector.
    #[must_use]
    pub fn with_match_contract(mut self, contract: impl Into<String>) -> Self {
        self.match_contract = Some(contract.into());
        self
    }

    /// Attach a `--match-test` selector.
    #[must_use]
    pub fn with_match_test(mut self, test: impl Into<String>) -> Self {
        self.match_test = Some(test.into());
        self
    }

    /// Attach a `--fuzz-runs` count.
    #[must_use]
    pub fn with_fuzz_runs(mut self, runs: u32) -> Self {
        self.fuzz_runs = Some(runs);
        self
    }

    /// Attach a deterministic `--fuzz-seed`.
    #[must_use]
    pub fn with_fuzz_seed(mut self, seed: impl Into<String>) -> Self {
        self.fuzz_seed = Some(seed.into());
        self
    }

    /// Toggle the `--ffi` cheatcode allowance.
    #[must_use]
    pub fn with_ffi(mut self, ffi: bool) -> Self {
        self.ffi = ffi;
        self
    }

    /// Toggle `--json` output.
    #[must_use]
    pub fn with_json_output(mut self, json: bool) -> Self {
        self.json_output = json;
        self
    }

    /// Attach a `--profile` override.
    #[must_use]
    pub fn with_profile(mut self, profile: impl Into<String>) -> Self {
        self.profile = Some(profile.into());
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
        if let Some(contract) = self.match_contract.as_deref() {
            if contract.trim().is_empty() {
                return Err(Error::Invalid("match_contract must not be blank".to_string()));
            }
        }
        if let Some(test) = self.match_test.as_deref() {
            if test.trim().is_empty() {
                return Err(Error::Invalid("match_test must not be blank".to_string()));
            }
        }
        if self.fuzz_runs == Some(0) {
            return Err(Error::Invalid("fuzz_runs must be > 0".to_string()));
        }
        if let Some(seed) = self.fuzz_seed.as_deref() {
            if seed.trim().is_empty() {
                return Err(Error::Invalid("fuzz_seed must not be blank".to_string()));
            }
        }
        if let Some(profile) = self.profile.as_deref() {
            if profile.trim().is_empty() {
                return Err(Error::Invalid("profile must not be blank".to_string()));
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

    /// Render the `forge <action> …` CLI invocation with safe POSIX quoting.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when the runner command is blank.
    pub fn rendered_command(&self) -> Result<String, Error> {
        build_forge_command(self)
    }
}

/// Render the `forge <action> …` CLI invocation from a job spec with safe POSIX
/// quoting.
///
/// The rendered command is
/// `<runner_cmd> <action> [--ffi|--no-ffi] [--match-contract <c>]
/// [--match-test <t>] [--fuzz-runs <n>] [--fuzz-seed <s>] [--json]
/// [--profile <p>]`. Every token that can contain spaces or quotes is
/// POSIX-quoted so spaces, quotes, and `$` pass through literally.
///
/// # Errors
/// Returns [`Error::Invalid`] when `spec.runner_cmd` is blank.
#[must_use = "the rendered command should be executed or inspected"]
pub fn build_forge_command(spec: &ForgeJobSpec) -> Result<String, Error> {
    let runner = spec.runner_cmd.trim();
    if runner.is_empty() {
        return Err(Error::Invalid(
            "foundry forge requires a non-empty runner command".to_string(),
        ));
    }
    let mut parts: Vec<String> = vec![shell_quote(runner), spec.action.as_str().to_string()];
    if spec.ffi {
        parts.push("--ffi".to_string());
    } else {
        parts.push("--no-ffi".to_string());
    }
    if let Some(contract) = spec.match_contract.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        parts.push("--match-contract".to_string());
        parts.push(shell_quote(contract));
    }
    if let Some(test) = spec.match_test.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        parts.push("--match-test".to_string());
        parts.push(shell_quote(test));
    }
    if let Some(runs) = spec.fuzz_runs {
        parts.push("--fuzz-runs".to_string());
        parts.push(runs.to_string());
    }
    if let Some(seed) = spec.fuzz_seed.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        parts.push("--fuzz-seed".to_string());
        parts.push(shell_quote(seed));
    }
    if spec.json_output {
        parts.push("--json".to_string());
    }
    if let Some(profile) = spec.profile.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        parts.push("--profile".to_string());
        parts.push(shell_quote(profile));
    }
    Ok(parts.join(" "))
}

/// Result of one Foundry job execution.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ForgeJobOutcome {
    /// Job id this outcome belongs to.
    pub job_id: String,
    /// `forge` action the job ran.
    pub action: ForgeAction,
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

impl ForgeJobOutcome {
    /// True when the job exited successfully.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

/// Aggregated report of an N-way parallel CoW shard fanout.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ForgeFanoutReport {
    /// Merkle CoW checkpoint id every branch was forked from.
    pub checkpoint_id: String,
    /// Per-branch job outcomes (sorted by branch order).
    pub outcomes: Vec<ForgeJobOutcome>,
    /// Count of jobs with exit code 0.
    pub passed: usize,
    /// Count of jobs with non-zero exit code.
    pub failed: usize,
}

impl ForgeFanoutReport {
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

/// Handle for one open Foundry runner workspace.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FoundryWorkspace {
    /// Logical workspace id.
    pub workspace_id: String,
    /// Concrete ChronoVM sandbox id.
    pub sandbox_id: String,
    /// Template the workspace was created from.
    pub template: String,
    /// Working directory inside the microVM (the Foundry repo root).
    pub workdir: String,
    /// vCPU count the workspace was created with.
    pub vcpus: u32,
    /// Memory (MiB) the workspace was created with.
    pub mem_mib: u32,
    /// POSIX environment variables from the spec, applied to every job.
    pub env_vars: Vec<(String, String)>,
    /// Guest path of the synced `foundry.toml`.
    pub foundry_toml_path: String,
    /// Whether the workspace is currently frozen at `$0/hr`.
    pub frozen: bool,
}

impl FoundryWorkspace {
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

/// A Merkle CoW snapshot of a warm Foundry workspace (`out/` + `cache/`).
///
/// `cache_key` is a deterministic content key that lets orchestrators
/// deduplicate identical snapshots and hit warm CoW forks.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FoundryWorkspaceSnapshot {
    /// Logical workspace id the snapshot was captured from.
    pub workspace_id: String,
    /// ChronoVM Merkle CoW checkpoint id.
    pub checkpoint_id: String,
    /// Deterministic content/cache key for deduplication.
    pub cache_key: String,
}

impl FoundryWorkspaceSnapshot {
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

/// The Foundry runner backend.
#[async_trait]
pub trait FoundryKvmRunner: Send + Sync {
    /// Stable identifier for this runner implementation.
    fn runner_name(&self) -> &'static str;

    /// Provision an isolated KVM microVM workspace for Foundry builds.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn provision_workspace(&self, spec: &FoundryWorkspaceSpec) -> Result<FoundryWorkspace, Error>;

    /// Sync raw `foundry.toml` into the workspace.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn sync_foundry_toml(&self, workspace_id: &str, foundry_toml: &str) -> Result<(), Error>;

    /// Read a workspace file back out (base64 transport).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn read_workspace_file(&self, workspace_id: &str, guest_path: &str) -> Result<Vec<u8>, Error>;

    /// Run one Foundry job honoring cwd and POSIX `export` env.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn run_job(&self, workspace_id: &str, job: &ForgeJobSpec) -> Result<ForgeJobOutcome, Error>;

    /// Snapshot the compiled workspace (`out/` + `cache/`) via Merkle CoW.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn snapshot_compiled_workspace(
        &self,
        workspace_id: &str,
        cache_key: &str,
    ) -> Result<FoundryWorkspaceSnapshot, Error>;

    /// Fan out N-way parallel CoW shard execution from a snapshot using
    /// isolated engine clones, registering each branch on the parent engine AND
    /// the parent domain tracker map.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when the fanout width exceeds
    /// [`MAX_FANOUT_WIDTH`] or no branch can be forked.
    async fn fanout_shards_cow(
        &self,
        workspace_id: &str,
        snap: &FoundryWorkspaceSnapshot,
        jobs: &[ForgeJobSpec],
    ) -> Result<ForgeFanoutReport, Error>;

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

/// Shared, `Arc`-able state for [`ChronoVmFoundryRunner`].
#[derive(Debug)]
struct RunnerState {
    engine: ChronoVmEngine,
    workspaces: RwLock<HashMap<String, FoundryWorkspace>>,
    snapshots: RwLock<HashMap<String, FoundryWorkspaceSnapshot>>,
}

/// Concrete Foundry runner backed by ChronoVM.
#[derive(Debug, Clone)]
pub struct ChronoVmFoundryRunner {
    state: Arc<RunnerState>,
}

impl ChronoVmFoundryRunner {
    /// Build from engine.
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self {
            state: Arc::new(RunnerState {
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
    async fn track_workspace(&self, ws: &FoundryWorkspace) {
        self.state
            .workspaces
            .write()
            .await
            .insert(ws.workspace_id.clone(), ws.clone());
    }

    /// Retrieve a tracked workspace.
    #[must_use]
    pub async fn get_workspace(&self, workspace_id: &str) -> Option<FoundryWorkspace> {
        self.state.workspaces.read().await.get(workspace_id).cloned()
    }

    /// Number of tracked workspaces.
    #[must_use]
    pub async fn tracked_workspace_count(&self) -> usize {
        self.state.workspaces.read().await.len()
    }

    /// Store a snapshot in the domain tracker.
    pub async fn track_snapshot(&self, snap: &FoundryWorkspaceSnapshot) {
        self.state
            .snapshots
            .write()
            .await
            .insert(snap.cache_key.clone(), snap.clone());
    }

    /// Retrieve a tracked snapshot by cache key.
    #[must_use]
    pub async fn get_snapshot(&self, cache_key: &str) -> Option<FoundryWorkspaceSnapshot> {
        self.state.snapshots.read().await.get(cache_key).cloned()
    }

    /// Number of tracked snapshots.
    #[must_use]
    pub async fn tracked_snapshot_count(&self) -> usize {
        self.state.snapshots.read().await.len()
    }

    /// Look up a tracked workspace or fail with a state error.
    async fn require_workspace(&self, workspace_id: &str) -> Result<FoundryWorkspace, Error> {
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
    fn merge_env(env_level: &[(String, String)], job: &ForgeJobSpec) -> Vec<(String, String)> {
        let mut merged = env_level.to_vec();
        merged.extend(job.env.iter().cloned());
        merged
    }

    /// Render and exec a prepared job against a sandbox.
    async fn exec_job_in_sandbox(
        engine: &ChronoVmEngine,
        sandbox_id: &str,
        workspace_id: &str,
        job: &ForgeJobSpec,
        merged_env: &[(String, String)],
        default_workdir: &str,
    ) -> Result<ForgeJobOutcome, Error> {
        let env_pairs: Vec<(&str, &str)> = merged_env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();

        let forge_cmd = job.rendered_command()?;

        // Default cwd to the workspace workdir when unset.
        let default_cwd = default_workdir.trim();
        let cwd = job
            .cwd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| (!default_cwd.is_empty()).then_some(default_cwd));
        let cwd = cwd.filter(|s| !s.is_empty());
        let prepared = build_env_and_cwd_command(&forge_cmd, cwd, &env_pairs);

        let started = Instant::now();
        let out = engine
            .exec_in(sandbox_id, &prepared, None, job.timeout_secs)
            .await?;
        Ok(ForgeJobOutcome {
            job_id: job.job_id.clone(),
            action: job.action,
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
impl FoundryKvmRunner for ChronoVmFoundryRunner {
    fn runner_name(&self) -> &'static str {
        "chronovm-foundry-runner"
    }

    async fn provision_workspace(&self, spec: &FoundryWorkspaceSpec) -> Result<FoundryWorkspace, Error> {
        spec.validate()?;
        let sandbox_id = self
            .state
            .engine
            .create_registered_sandbox(&spec.workspace_id, &spec.template, spec.vcpus, spec.mem_mib)
            .await?;
        let ws = FoundryWorkspace {
            workspace_id: spec.workspace_id.clone(),
            sandbox_id,
            template: spec.template.clone(),
            workdir: spec.workdir.clone(),
            vcpus: spec.vcpus,
            mem_mib: spec.mem_mib,
            env_vars: spec.env_vars.clone(),
            foundry_toml_path: spec.foundry_toml_path(),
            frozen: false,
        };
        self.track_workspace(&ws).await;
        tracing::info!(
            "provisioned foundry workspace {} on {}",
            ws.workspace_id,
            ws.sandbox_id
        );
        Ok(ws)
    }

    async fn sync_foundry_toml(&self, workspace_id: &str, foundry_toml: &str) -> Result<(), Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if foundry_toml.trim().is_empty() {
            return Err(Error::Invalid(
                "foundry.toml content must not be empty".to_string(),
            ));
        }
        let ws = self.require_workspace(workspace_id).await?;
        self.state
            .engine
            .write_file_bytes(
                &ws.sandbox_id,
                &ws.foundry_toml_path,
                foundry_toml.as_bytes(),
                None,
            )
            .await?;
        tracing::debug!("synced foundry.toml into workspace {workspace_id}");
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
        job: &ForgeJobSpec,
    ) -> Result<ForgeJobOutcome, Error> {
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

    async fn snapshot_compiled_workspace(
        &self,
        workspace_id: &str,
        cache_key: &str,
    ) -> Result<FoundryWorkspaceSnapshot, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if cache_key.trim().is_empty() {
            return Err(Error::Invalid("cache_key must not be empty".to_string()));
        }
        // Deterministic snapshot content key: workspace identity + the
        // caller-supplied cache key. Callers with identical inputs dedup on
        // the same key.
        let full_cache_key = format!("foundry:{workspace_id}:{cache_key}");
        let sandbox_id = self.resolve_sandbox(workspace_id).await?;
        let checkpoint_id = self.state.engine.checkpoint_sandbox(&sandbox_id).await?;
        let snap = FoundryWorkspaceSnapshot::new(workspace_id, checkpoint_id.clone(), full_cache_key);
        snap.validate()?;
        self.track_snapshot(&snap).await;
        tracing::debug!(
            "snapshotted workspace {workspace_id} as {checkpoint_id} (cache_key {})",
            snap.cache_key
        );
        Ok(snap)
    }

    async fn fanout_shards_cow(
        &self,
        workspace_id: &str,
        snap: &FoundryWorkspaceSnapshot,
        jobs: &[ForgeJobSpec],
    ) -> Result<ForgeFanoutReport, Error> {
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
                    let branch_ws = FoundryWorkspace {
                        workspace_id: branch_id.clone(),
                        sandbox_id: id.clone(),
                        template: parent.template.clone(),
                        workdir: parent.workdir.clone(),
                        vcpus: parent.vcpus,
                        mem_mib: parent.mem_mib,
                        env_vars: parent.env_vars.clone(),
                        foundry_toml_path: parent.foundry_toml_path.clone(),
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

        let mut report = ForgeFanoutReport {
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

/// Default Foundry workspace workdir inside the microVM.
pub const DEFAULT_FOUNDRY_WORKDIR: &str = "/workspace";