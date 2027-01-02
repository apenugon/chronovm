//! Ratatui headless PTY snapshot abstractions and the ChronoVM harness backend.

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

/// Default Ratatui snapshot workspace workdir inside the microVM.
pub const DEFAULT_RATTUI_WORKDIR: &str = "/workspace";

/// Terminal color profile a headless PTY snapshot scenario exercises.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalColorProfile {
    /// Monochrome terminal (`TERM=dumb`, no color escapes).
    Mono,
    /// 16-color ANSI terminal (`TERM=xterm`).
    Ansi16,
    /// 256-color terminal (`TERM=xterm-256color`).
    Ansi256,
    /// 24-bit truecolor terminal (`TERM=xterm-256color` + `COLORTERM=truecolor`).
    TrueColor,
}

impl TerminalColorProfile {
    /// Coerce into the `TERM` value for this profile.
    #[must_use]
    pub const fn term(self) -> &'static str {
        match self {
            Self::Mono => "dumb",
            Self::Ansi16 => "xterm",
            Self::Ansi256 => "xterm-256color",
            Self::TrueColor => "xterm-256color",
        }
    }

    /// Coerce into the `COLORTERM` value for this profile (`None` for
    /// profiles that do not advertise truecolor).
    #[must_use]
    pub const fn colorterm(self) -> Option<&'static str> {
        match self {
            Self::TrueColor => Some("truecolor"),
            _ => None,
        }
    }

    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mono => "mono",
            Self::Ansi16 => "ansi16",
            Self::Ansi256 => "ansi256",
            Self::TrueColor => "truecolor",
        }
    }
}

/// Why a Ratatui snapshot environment runs inside a ChronoVM microVM rather
/// than a local PTY.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RatatuiEnvReason {
    /// Scenario matrix cells are speculative and branchable via CoW fanout.
    ParallelCoWFanout,
    /// Ratatui apps need native toolchain execution and full Linux syscalls.
    NativeToolchainRequired,
    /// Untrusted repo snapshots and AI agent branches must be isolated.
    UntrustedRepoSnapshots,
    /// Idle workspaces should cost nothing between snapshot runs.
    IdleCostFreeze,
    /// Explicit operator override.
    ExplicitPolicyOverride,
}

impl RatatuiEnvReason {
    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ParallelCoWFanout => "parallel_cow_fanout",
            Self::NativeToolchainRequired => "native_toolchain_required",
            Self::UntrustedRepoSnapshots => "untrusted_repo_snapshots",
            Self::IdleCostFreeze => "idle_cost_freeze",
            Self::ExplicitPolicyOverride => "explicit_policy_override",
        }
    }
}

/// Specification of a Ratatui snapshot workspace microVM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RatatuiWorkspaceSpec {
    /// Logical workspace id (harness-side handle).
    pub workspace_id: String,
    /// Absolute working directory inside the microVM.
    pub workdir: String,
    /// Sandbox template id.
    pub template: String,
    /// vCPU count.
    pub vcpus: u32,
    /// Memory (MiB).
    pub mem_mib: u32,
    /// POSIX environment variables applied to every scenario invocation.
    pub env_vars: Vec<(String, String)>,
}

impl RatatuiWorkspaceSpec {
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
        self.mem_mib = mem_mib;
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
}

/// One headless PTY snapshot scenario: run `binary_cmd` inside a PTY sized
/// `cols x rows` under `color_profile`, replay `keystrokes` (each rendered via
/// `printf` so escapes survive the shell), and write the final screen render to
/// `snapshot_out`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TuiSnapshotSpec {
    /// Stable scenario id (used to correlate matrix cells).
    pub scenario_id: String,
    /// The Ratatui app invocation (e.g. `cargo run --release` or a shim path).
    pub binary_cmd: String,
    /// Terminal width in columns.
    pub cols: u16,
    /// Terminal height in rows.
    pub rows: u16,
    /// Color profile the scenario exercises.
    pub color_profile: TerminalColorProfile,
    /// Keystroke script replayed into the PTY (e.g. `"q"`, `"\x1b"`).
    pub keystrokes: Vec<String>,
    /// Guest path the screen render is written to.
    pub snapshot_out: String,
    /// Optional working directory (defaults to the workspace workdir).
    pub cwd: Option<String>,
    /// POSIX environment variables for this invocation only.
    pub env: Vec<(String, String)>,
    /// Optional wall-clock timeout in seconds.
    pub timeout_secs: Option<u64>,
}

impl TuiSnapshotSpec {
    /// Build a minimal snapshot spec.
    #[must_use]
    pub fn new(
        scenario_id: impl Into<String>,
        binary_cmd: impl Into<String>,
        snapshot_out: impl Into<String>,
    ) -> Self {
        Self {
            scenario_id: scenario_id.into(),
            binary_cmd: binary_cmd.into(),
            cols: 80,
            rows: 24,
            color_profile: TerminalColorProfile::Ansi16,
            keystrokes: Vec::new(),
            snapshot_out: snapshot_out.into(),
            cwd: None,
            env: Vec::new(),
            timeout_secs: None,
        }
    }

    /// Attach a terminal size.
    #[must_use]
    pub fn with_size(mut self, cols: u16, rows: u16) -> Self {
        self.cols = cols;
        self.rows = rows;
        self
    }

    /// Attach a color profile.
    #[must_use]
    pub fn with_color_profile(mut self, profile: TerminalColorProfile) -> Self {
        self.color_profile = profile;
        self
    }

    /// Attach a keystroke script.
    #[must_use]
    pub fn with_keystrokes(mut self, keys: Vec<String>) -> Self {
        self.keystrokes = keys;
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

    /// Validate scenario spec fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.scenario_id.trim().is_empty() {
            return Err(Error::Invalid("scenario_id must not be empty".to_string()));
        }
        if self.binary_cmd.trim().is_empty() {
            return Err(Error::Invalid("binary_cmd must not be empty".to_string()));
        }
        if self.cols == 0 {
            return Err(Error::Invalid("cols must be > 0".to_string()));
        }
        if self.rows == 0 {
            return Err(Error::Invalid("rows must be > 0".to_string()));
        }
        if self.snapshot_out.trim().is_empty() {
            return Err(Error::Invalid("snapshot_out must not be empty".to_string()));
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

    /// Render the headless PTY snapshot shell command with safe POSIX quoting.
    ///
    /// Sets `COLUMNS`/`LINES` from the terminal size, `TERM` from the color
    /// profile, and `COLORTERM=truecolor` for [`TerminalColorProfile::TrueColor`],
    /// then replays each keystroke through `printf '%b' | <binary_cmd>`,
    /// capturing the screen render into `snapshot_out`.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when `binary_cmd` or `snapshot_out` are empty.
    pub fn rendered_command(&self) -> Result<String, Error> {
        if self.binary_cmd.trim().is_empty() {
            return Err(Error::Invalid("binary_cmd must not be empty".to_string()));
        }
        if self.snapshot_out.trim().is_empty() {
            return Err(Error::Invalid("snapshot_out must not be empty".to_string()));
        }
        let mut parts: Vec<String> = Vec::new();
        let quoted_out = shell_quote(&self.snapshot_out);
        parts.push(format!("mkdir -p \"$(dirname {quoted_out})\""));
        if self.keystrokes.is_empty() {
            parts.push(format!("{} > {quoted_out} 2>&1", self.binary_cmd));
        } else {
            for key in &self.keystrokes {
                parts.push(format!(
                    "printf '%b' {} | {} >> {quoted_out} 2>&1",
                    shell_quote(key),
                    self.binary_cmd
                ));
            }
        }
        let colorterm = self.color_profile.colorterm();
        let env_pairs: Vec<String> = vec![
            format!("COLUMNS={}", self.cols),
            format!("LINES={}", self.rows),
            format!("TERM={}", shell_quote(self.color_profile.term())),
        ];
        let mut full = env_pairs;
        if let Some(ct) = colorterm {
            full.push(format!("COLORTERM={}", shell_quote(ct)));
        }
        // Export terminal geometry/profile so every command in the chain sees
        // COLUMNS/LINES/TERM/COLORTERM, capture the frame to snapshot_out, and
        // echo the captured frame on stdout for immediate inspection.
        let env_prefix = full.join(" ");
        Ok(format!(
            "export {env_prefix} && {joined} && cat {quoted_out}",
            joined = parts.join(" && ")
        ))
    }
}

/// Result of one headless PTY snapshot scenario execution.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TuiSnapshotOutcome {
    /// Scenario id this outcome belongs to.
    pub scenario_id: String,
    /// Terminal width exercised.
    pub cols: u16,
    /// Terminal height exercised.
    pub rows: u16,
    /// Logical workspace id.
    pub workspace_id: String,
    /// Concrete sandbox id.
    pub sandbox_id: String,
    /// Guest path the screen render was written to.
    pub snapshot_out: String,
    /// Process exit code.
    pub exit_code: i32,
    /// Clean stdout (sentinel stripped).
    pub stdout: String,
    /// Raw stderr.
    pub stderr: String,
    /// Wall-clock duration in milliseconds.
    pub duration_ms: u64,
}

impl TuiSnapshotOutcome {
    /// True when the scenario exited successfully.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

/// Aggregated report of an N-way parallel CoW snapshot matrix fanout.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TuiMatrixReport {
    /// Merkle CoW checkpoint id every branch was forked from.
    pub checkpoint_id: String,
    /// Per-cell scenario outcomes (sorted by matrix order).
    pub outcomes: Vec<TuiSnapshotOutcome>,
    /// Count of scenarios with exit code 0.
    pub passed: usize,
    /// Count of scenarios with non-zero exit code.
    pub failed: usize,
}

impl TuiMatrixReport {
    /// True when every matrix cell passed.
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

/// Handle for one open Ratatui snapshot workspace.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RatatuiWorkspace {
    /// Logical workspace id.
    pub workspace_id: String,
    /// Concrete ChronoVM sandbox id.
    pub sandbox_id: String,
    /// Template the workspace was created from.
    pub template: String,
    /// Working directory inside the microVM.
    pub workdir: String,
    /// vCPU count the workspace was created with.
    pub vcpus: u32,
    /// Memory (MiB) the workspace was created with.
    pub mem_mib: u32,
    /// POSIX environment variables from the spec, applied to every scenario.
    pub env_vars: Vec<(String, String)>,
    /// Whether the workspace is currently frozen at `$0/hr`.
    pub frozen: bool,
}

impl RatatuiWorkspace {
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

/// A Merkle CoW snapshot captured from a warm Ratatui build workspace.
///
/// `cache_key` is a deterministic content key that lets orchestrators
/// deduplicate identical snapshots and hit warm CoW forks.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RatatuiWorkspaceSnapshot {
    /// Logical workspace id the snapshot was captured from.
    pub workspace_id: String,
    /// ChronoVM Merkle CoW checkpoint id.
    pub checkpoint_id: String,
    /// Deterministic content/cache key for deduplication.
    pub cache_key: String,
}

impl RatatuiWorkspaceSnapshot {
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

/// The Ratatui headless PTY harness backend.
#[async_trait]
pub trait RatatuiKvmHarness: Send + Sync {
    /// Stable identifier for this harness implementation.
    fn harness_name(&self) -> &'static str;

    /// Provision an isolated KVM microVM workspace for a Ratatui app.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn provision_workspace(&self, spec: &RatatuiWorkspaceSpec) -> Result<RatatuiWorkspace, Error>;

    /// Sync a scenario file (Rust source, shim script, or fixture) into the
    /// workspace at `guest_path`.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn sync_scenario_file(&self, workspace_id: &str, guest_path: &str, contents: &str)
        -> Result<(), Error>;

    /// Read a snapshot (or any workspace file) back out (base64 transport).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn read_snapshot_file(&self, workspace_id: &str, guest_path: &str)
        -> Result<Vec<u8>, Error>;

    /// Run one headless PTY snapshot scenario honoring cwd and POSIX `export`
    /// env.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn run_scenario(&self, workspace_id: &str, scenario: &TuiSnapshotSpec)
        -> Result<TuiSnapshotOutcome, Error>;

    /// Snapshot the warm workspace (Merkle CoW checkpoint) so the Ratatui app
    /// build cache is reused by every fanout branch.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn snapshot_build_workspace(&self, workspace_id: &str, cache_key: &str)
        -> Result<RatatuiWorkspaceSnapshot, Error>;

    /// Fan out N-way parallel CoW snapshot execution from a checkpoint using
    /// isolated engine clones, registering each branch on the parent engine
    /// AND the parent domain tracker map.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when the matrix width exceeds
    /// [`MAX_FANOUT_WIDTH`].
    async fn fanout_matrix_cow(
        &self,
        workspace_id: &str,
        snap: &RatatuiWorkspaceSnapshot,
        scenarios: &[TuiSnapshotSpec],
    ) -> Result<TuiMatrixReport, Error>;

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

/// Shared, `Arc`-able state for [`ChronoVmRatatuiHarness`].
#[derive(Debug)]
struct HarnessState {
    engine: ChronoVmEngine,
    workspaces: RwLock<HashMap<String, RatatuiWorkspace>>,
    snapshots: RwLock<HashMap<String, RatatuiWorkspaceSnapshot>>,
}

/// Concrete Ratatui headless PTY harness backed by ChronoVM.
#[derive(Debug, Clone)]
pub struct ChronoVmRatatuiHarness {
    state: Arc<HarnessState>,
}

impl ChronoVmRatatuiHarness {
    /// Build from engine.
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self {
            state: Arc::new(HarnessState {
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
    async fn track_workspace(&self, ws: &RatatuiWorkspace) {
        self.state
            .workspaces
            .write()
            .await
            .insert(ws.workspace_id.clone(), ws.clone());
    }

    /// Retrieve a tracked workspace.
    #[must_use]
    pub async fn get_workspace(&self, workspace_id: &str) -> Option<RatatuiWorkspace> {
        self.state.workspaces.read().await.get(workspace_id).cloned()
    }

    /// Number of tracked workspaces.
    #[must_use]
    pub async fn tracked_workspace_count(&self) -> usize {
        self.state.workspaces.read().await.len()
    }

    /// Store a snapshot in the domain tracker.
    pub async fn track_snapshot(&self, snap: &RatatuiWorkspaceSnapshot) {
        self.state
            .snapshots
            .write()
            .await
            .insert(snap.cache_key.clone(), snap.clone());
    }

    /// Retrieve a tracked snapshot by cache key.
    #[must_use]
    pub async fn get_snapshot(&self, cache_key: &str) -> Option<RatatuiWorkspaceSnapshot> {
        self.state.snapshots.read().await.get(cache_key).cloned()
    }

    /// Number of tracked snapshots.
    #[must_use]
    pub async fn tracked_snapshot_count(&self) -> usize {
        self.state.snapshots.read().await.len()
    }

    /// Look up a tracked workspace or fail with a state error.
    async fn require_workspace(&self, workspace_id: &str) -> Result<RatatuiWorkspace, Error> {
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

    /// Merge workspace-level and scenario-level env; scenario wins.
    fn merge_env(env_level: &[(String, String)], scenario: &TuiSnapshotSpec) -> Vec<(String, String)> {
        let mut merged = env_level.to_vec();
        merged.extend(scenario.env.iter().cloned());
        merged
    }

    /// Render and exec a prepared scenario against a sandbox.
    async fn exec_scenario_in_sandbox(
        engine: &ChronoVmEngine,
        sandbox_id: &str,
        workspace_id: &str,
        scenario: &TuiSnapshotSpec,
        merged_env: &[(String, String)],
        default_workdir: &str,
    ) -> Result<TuiSnapshotOutcome, Error> {
        let env_pairs: Vec<(&str, &str)> = merged_env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();

        let snap_cmd = scenario.rendered_command()?;

        // Default cwd to the workspace workdir when unset.
        let default_cwd = default_workdir.trim();
        let cwd = scenario
            .cwd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| (!default_cwd.is_empty()).then_some(default_cwd));
        let cwd = cwd.filter(|s| !s.is_empty());
        let prepared = build_env_and_cwd_command(&snap_cmd, cwd, &env_pairs);

        let started = Instant::now();
        let out = engine
            .exec_in(sandbox_id, &prepared, None, scenario.timeout_secs)
            .await?;
        Ok(TuiSnapshotOutcome {
            scenario_id: scenario.scenario_id.clone(),
            cols: scenario.cols,
            rows: scenario.rows,
            workspace_id: workspace_id.to_string(),
            sandbox_id: sandbox_id.to_string(),
            snapshot_out: scenario.snapshot_out.clone(),
            exit_code: out.exit_code,
            stdout: out.stdout,
            stderr: out.stderr,
            duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        })
    }
}

#[async_trait]
impl RatatuiKvmHarness for ChronoVmRatatuiHarness {
    fn harness_name(&self) -> &'static str {
        "chronovm-ratatui-harness"
    }

    async fn provision_workspace(&self, spec: &RatatuiWorkspaceSpec) -> Result<RatatuiWorkspace, Error> {
        spec.validate()?;
        let sandbox_id = self
            .state
            .engine
            .create_registered_sandbox(&spec.workspace_id, &spec.template, spec.vcpus, spec.mem_mib)
            .await?;
        let ws = RatatuiWorkspace {
            workspace_id: spec.workspace_id.clone(),
            sandbox_id,
            template: spec.template.clone(),
            workdir: spec.workdir.clone(),
            vcpus: spec.vcpus,
            mem_mib: spec.mem_mib,
            env_vars: spec.env_vars.clone(),
            frozen: false,
        };
        self.track_workspace(&ws).await;
        tracing::info!(
            "provisioned ratatui workspace {} on {}",
            ws.workspace_id,
            ws.sandbox_id
        );
        Ok(ws)
    }

    async fn sync_scenario_file(
        &self,
        workspace_id: &str,
        guest_path: &str,
        contents: &str,
    ) -> Result<(), Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if guest_path.trim().is_empty() {
            return Err(Error::Invalid("guest_path must not be empty".to_string()));
        }
        if contents.trim().is_empty() {
            return Err(Error::Invalid(
                "scenario file contents must not be empty".to_string(),
            ));
        }
        let ws = self.require_workspace(workspace_id).await?;
        self.state
            .engine
            .write_file_bytes(&ws.sandbox_id, guest_path, contents.as_bytes(), None)
            .await?;
        tracing::debug!("synced scenario file {guest_path} into workspace {workspace_id}");
        Ok(())
    }

    async fn read_snapshot_file(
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

    async fn run_scenario(
        &self,
        workspace_id: &str,
        scenario: &TuiSnapshotSpec,
    ) -> Result<TuiSnapshotOutcome, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        scenario.validate()?;
        let ws = self.require_workspace(workspace_id).await?;

        let merged = Self::merge_env(&ws.env_vars, scenario);
        Self::exec_scenario_in_sandbox(
            &self.state.engine,
            &ws.sandbox_id,
            workspace_id,
            scenario,
            &merged,
            &ws.workdir,
        )
        .await
    }

    async fn snapshot_build_workspace(
        &self,
        workspace_id: &str,
        cache_key: &str,
    ) -> Result<RatatuiWorkspaceSnapshot, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if cache_key.trim().is_empty() {
            return Err(Error::Invalid("cache_key must not be empty".to_string()));
        }
        // Deterministic snapshot content key: workspace identity + the
        // caller-supplied cache key. Callers with identical inputs dedup on
        // the same key.
        let full_cache_key = format!("ratatui:{workspace_id}:{cache_key}");
        let sandbox_id = self.resolve_sandbox(workspace_id).await?;
        let checkpoint_id = self.state.engine.checkpoint_sandbox(&sandbox_id).await?;
        let snap = RatatuiWorkspaceSnapshot::new(workspace_id, checkpoint_id.clone(), full_cache_key);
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
        snap: &RatatuiWorkspaceSnapshot,
        scenarios: &[TuiSnapshotSpec],
    ) -> Result<TuiMatrixReport, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        snap.validate()?;
        if scenarios.is_empty() {
            return Err(Error::Invalid("fanout scenarios must not be empty".to_string()));
        }
        if scenarios.len() > MAX_FANOUT_WIDTH {
            return Err(Error::Invalid(format!(
                "fanout width {} exceeds max {MAX_FANOUT_WIDTH}",
                scenarios.len()
            )));
        }
        for scenario in scenarios {
            scenario.validate()?;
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

        let mut outcomes = Vec::with_capacity(scenarios.len());
        let mut first_err: Option<Error> = None;

        for (branch_idx, scenario) in scenarios.iter().enumerate() {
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
                    let branch_ws = RatatuiWorkspace {
                        workspace_id: branch_id.clone(),
                        sandbox_id: id.clone(),
                        template: parent.template.clone(),
                        workdir: parent.workdir.clone(),
                        vcpus: parent.vcpus,
                        mem_mib: parent.mem_mib,
                        env_vars: parent.env_vars.clone(),
                        frozen: false,
                    };
                    self.track_workspace(&branch_ws).await;

                    let merged = Self::merge_env(&branch_ws.env_vars, scenario);
                    let scenario_result = Self::exec_scenario_in_sandbox(
                        &self.state.engine,
                        &id,
                        workspace_id,
                        scenario,
                        &merged,
                        &branch_ws.workdir,
                    )
                    .await;
                    match scenario_result {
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

        let mut report = TuiMatrixReport {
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