//! Deno sandbox abstractions and the ChronoVM sandbox backend.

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

/// Why a Deno script/test/bench environment runs inside a ChronoVM microVM
/// rather than a local shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DenoEnvReason {
    /// Test shards and benches are speculative and branchable via CoW fanout.
    ParallelCoWFanout,
    /// Deno needs native subprocess, FFI, and npm resolution isolation.
    NativeIsolationRequired,
    /// Untrusted scripts and contributor PRs must be sandboxed.
    UntrustedPullRequests,
    /// Idle warm `DENO_DIR` caches should cost nothing between runs.
    IdleCostFreeze,
    /// Explicit operator override.
    ExplicitPolicyOverride,
}

impl DenoEnvReason {
    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ParallelCoWFanout => "parallel_cow_fanout",
            Self::NativeIsolationRequired => "native_isolation_required",
            Self::UntrustedPullRequests => "untrusted_pull_requests",
            Self::IdleCostFreeze => "idle_cost_freeze",
            Self::ExplicitPolicyOverride => "explicit_policy_override",
        }
    }
}

/// Deno subcommand rendered inside the microVM.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DenoSubcommand {
    /// `deno run` a module.
    Run,
    /// `deno test` one or more test modules.
    Test,
    /// `deno check` type-check modules.
    Check,
    /// `deno bench` run benchmarks.
    Bench,
}

impl DenoSubcommand {
    /// Coerce into the `deno` CLI subcommand word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Run => "run",
            Self::Test => "test",
            Self::Check => "check",
            Self::Bench => "bench",
        }
    }
}

/// The least-privilege permission set granted to one Deno job.
///
/// Mirrors the Deno permission flags: `--allow-net=<hosts>`,
/// `--allow-read=<paths>`, `--allow-write=<paths>`, `--allow-env=<vars>`,
/// `--allow-run` (subprocesses), and `--allow-ffi`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DenoPermissionSet {
    /// Hosts allowed for network access (`--allow-net`).
    pub allow_net: Vec<String>,
    /// Paths allowed for reads (`--allow-read`).
    pub allow_read: Vec<String>,
    /// Paths allowed for writes (`--allow-write`).
    pub allow_write: Vec<String>,
    /// Env var names allowed (`--allow-env`).
    pub allow_env: Vec<String>,
    /// Allow spawning subprocesses (`--allow-run`).
    pub allow_run: bool,
    /// Allow loading dynamic FFI libraries (`--allow-ffi`).
    pub allow_ffi: bool,
}

impl DenoPermissionSet {
    /// Build a fully-permissive set.
    #[must_use]
    pub fn full() -> Self {
        Self {
            allow_net: Vec::new(),
            allow_read: Vec::new(),
            allow_write: Vec::new(),
            allow_env: Vec::new(),
            allow_run: true,
            allow_ffi: true,
        }
    }

    /// Build an empty (fully locked-down) set.
    #[must_use]
    pub fn none() -> Self {
        Self::default()
    }

    /// Grant `--allow-net` hosts.
    #[must_use]
    pub fn with_net(mut self, hosts: Vec<String>) -> Self {
        self.allow_net = hosts;
        self
    }

    /// Grant `--allow-read` paths.
    #[must_use]
    pub fn with_read(mut self, paths: Vec<String>) -> Self {
        self.allow_read = paths;
        self
    }

    /// Grant `--allow-write` paths.
    #[must_use]
    pub fn with_write(mut self, paths: Vec<String>) -> Self {
        self.allow_write = paths;
        self
    }

    /// Grant `--allow-env` variable names.
    #[must_use]
    pub fn with_env(mut self, names: Vec<String>) -> Self {
        self.allow_env = names;
        self
    }

    /// Grant or revoke `--allow-run`.
    #[must_use]
    pub fn with_run(mut self, allow: bool) -> Self {
        self.allow_run = allow;
        self
    }

    /// Grant or revoke `--allow-ffi`.
    #[must_use]
    pub fn with_ffi(mut self, allow: bool) -> Self {
        self.allow_ffi = allow;
        self
    }

    /// Validate list entries.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on blank entries.
    pub fn validate(&self) -> Result<(), Error> {
        for group in [&self.allow_net, &self.allow_read, &self.allow_write, &self.allow_env] {
            for entry in group {
                if entry.trim().is_empty() {
                    return Err(Error::Invalid(
                        "permission entries must not be blank".to_string(),
                    ));
                }
            }
        }
        Ok(())
    }

    /// Render the POSIX permission flags for this set with safe quoting.
    #[must_use]
    pub fn render_flags(&self) -> Vec<String> {
        let mut flags: Vec<String> = Vec::new();
        push_perm_flag(&mut flags, "--allow-net", &self.allow_net);
        push_perm_flag(&mut flags, "--allow-read", &self.allow_read);
        push_perm_flag(&mut flags, "--allow-write", &self.allow_write);
        push_perm_flag(&mut flags, "--allow-env", &self.allow_env);
        if self.allow_run {
            flags.push("--allow-run".to_string());
        }
        if self.allow_ffi {
            flags.push("--allow-ffi".to_string());
        }
        flags
    }
}

/// Permission flags that carry no value (granted bare when a list is empty).
/// Render `--flag 'a,b,c'` for a non-empty permission list; bare `--flag`
/// when empty (Deno semantics: flag with no value grants everything).
/// Render `--flag 'a,b,c'` for a non-empty permission list. Empty lists are
/// skipped entirely: a bare value-less flag would grant everything under
/// Deno semantics, which is the opposite of least-privilege.
fn push_perm_flag(flags: &mut Vec<String>, flag: &str, entries: &[String]) {
    if entries.is_empty() {
        // Skip: no entries means grant nothing under the tightest rendering.
    } else {
        let joined = entries
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(",");
        if !joined.is_empty() {
            flags.push(format!("{flag} {}", shell_quote(&joined)));
        }
    }
}

/// Specification of a Deno sandbox workspace microVM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DenoWorkspaceSpec {
    /// Logical workspace id (Deno-side handle).
    pub workspace_id: String,
    /// Absolute working directory inside the microVM (the Deno app root).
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

impl DenoWorkspaceSpec {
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

    /// Guest path of the synced `deno.json` config inside the microVM.
    #[must_use]
    pub fn deno_json_path(&self) -> String {
        let dir = self.workdir.trim_end_matches('/');
        format!("{dir}/deno.json")
    }
}

/// Clamp a mem_mib value to a sane positive range.
fn mib_sanitize(mem_mib: u32) -> u32 {
    if mem_mib == 0 { 1 } else { mem_mib }
}

/// One Deno job executed inside a workspace: a `deno run` of an entrypoint,
/// a `deno test` shard, a `deno check` type-check, or a `deno bench`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DenoJobSpec {
    /// Stable job id (used to correlate fanout branches).
    pub job_id: String,
    /// Deno subcommand the job renders.
    pub subcommand: DenoSubcommand,
    /// Runner command invoked inside the microVM (defaults to `deno`).
    pub runner_cmd: String,
    /// Entrypoint module the job runs/tests/checks/benches.
    pub entrypoint: String,
    /// Permission flags granted to the job.
    pub permissions: DenoPermissionSet,
    /// Extra arguments appended after the entrypoint.
    pub args: Vec<String>,
    /// Optional `--config <path>` override.
    pub config_path: Option<String>,
    /// Optional working directory (defaults to the workspace workdir).
    pub cwd: Option<String>,
    /// POSIX environment variables for this invocation only.
    pub env: Vec<(String, String)>,
    /// Optional wall-clock timeout in seconds.
    pub timeout_secs: Option<u64>,
}

impl DenoJobSpec {
    /// Build a minimal `deno run` spec.
    #[must_use]
    pub fn new(
        job_id: impl Into<String>,
        subcommand: DenoSubcommand,
        entrypoint: impl Into<String>,
    ) -> Self {
        Self {
            job_id: job_id.into(),
            subcommand,
            runner_cmd: "deno".to_string(),
            entrypoint: entrypoint.into(),
            permissions: DenoPermissionSet::none(),
            args: Vec::new(),
            config_path: None,
            cwd: None,
            env: Vec::new(),
            timeout_secs: None,
        }
    }

    /// Override the runner command (e.g. `/usr/local/bin/deno`).
    #[must_use]
    pub fn with_runner_cmd(mut self, runner: impl Into<String>) -> Self {
        self.runner_cmd = runner.into();
        self
    }

    /// Replace the permission set.
    #[must_use]
    pub fn with_permissions(mut self, permissions: DenoPermissionSet) -> Self {
        self.permissions = permissions;
        self
    }

    /// Attach an extra argument (e.g. a `--filter` value for `deno test`).
    #[must_use]
    pub fn with_arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    /// Attach a `--config <path>` override.
    #[must_use]
    pub fn with_config_path(mut self, path: impl Into<String>) -> Self {
        self.config_path = Some(path.into());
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
        if self.entrypoint.trim().is_empty() {
            return Err(Error::Invalid("entrypoint must not be empty".to_string()));
        }
        if let Some(path) = self.config_path.as_deref() {
            if path.trim().is_empty() {
                return Err(Error::Invalid("config_path must not be blank".to_string()));
            }
        }
        for arg in &self.args {
            if arg.trim().is_empty() {
                return Err(Error::Invalid("args must not be blank".to_string()));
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
        self.permissions.validate()
    }

    /// Render the `deno` CLI invocation with safe POSIX quoting.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when a required field is blank.
    pub fn rendered_command(&self) -> Result<String, Error> {
        build_deno_command(self)
    }
}

/// Render the `deno <subcommand>` CLI invocation from a spec with safe POSIX
/// quoting.
///
/// The rendered command is
/// `<runner_cmd> <subcommand> [permission flags] [--config <path>]
/// <entrypoint> [args...]`. Every token that can contain spaces or quotes is
/// POSIX-quoted so spaces, quotes, and `$` pass through literally.
///
/// # Errors
/// Returns [`Error::Invalid`] when `spec.runner_cmd` or `spec.entrypoint` is
/// blank.
#[must_use = "the rendered command should be executed or inspected"]
pub fn build_deno_command(spec: &DenoJobSpec) -> Result<String, Error> {
    let runner = spec.runner_cmd.trim();
    if runner.is_empty() {
        return Err(Error::Invalid(
            "deno job requires a non-empty runner command".to_string(),
        ));
    }
    let entrypoint = spec.entrypoint.trim();
    if entrypoint.is_empty() {
        return Err(Error::Invalid(
            "deno job requires a non-empty entrypoint".to_string(),
        ));
    }
    let mut parts: Vec<String> = vec![shell_quote(runner), spec.subcommand.as_str().to_string()];
    // render_flags already skips bare value-less flags for empty lists
    // (Deno semantics: a bare flag would grant everything), so extend
    // directly for the tightest least-privilege default rendering.
    parts.extend(spec.permissions.render_flags());
    if let Some(path) = spec.config_path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        parts.push("--config".to_string());
        parts.push(shell_quote(path));
    }
    parts.push(shell_quote(entrypoint));
    for arg in &spec.args {
        let trimmed = arg.trim();
        if !trimmed.is_empty() {
            parts.push(shell_quote(trimmed));
        }
    }
    Ok(parts.join(" "))
}

/// Result of one Deno job execution.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DenoJobOutcome {
    /// Job id this outcome belongs to.
    pub job_id: String,
    /// Deno subcommand the job ran.
    pub subcommand: DenoSubcommand,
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

impl DenoJobOutcome {
    /// True when the job exited successfully.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

/// Aggregated report of an N-way parallel CoW test-shard/bench fanout.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DenoFanoutReport {
    /// Merkle CoW checkpoint id every branch was forked from.
    pub checkpoint_id: String,
    /// Per-branch job outcomes (sorted by branch order).
    pub outcomes: Vec<DenoJobOutcome>,
    /// Count of jobs with exit code 0.
    pub passed: usize,
    /// Count of jobs with non-zero exit code.
    pub failed: usize,
}

impl DenoFanoutReport {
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

/// Handle for one open Deno sandbox workspace.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DenoWorkspace {
    /// Logical workspace id.
    pub workspace_id: String,
    /// Concrete ChronoVM sandbox id.
    pub sandbox_id: String,
    /// Template the workspace was created from.
    pub template: String,
    /// Working directory inside the microVM (the Deno app root).
    pub workdir: String,
    /// vCPU count the workspace was created with.
    pub vcpus: u32,
    /// Memory (MiB) the workspace was created with.
    pub mem_mib: u32,
    /// POSIX environment variables from the spec, applied to every job.
    pub env_vars: Vec<(String, String)>,
    /// Guest path of the synced `deno.json`.
    pub deno_json_path: String,
    /// Whether the workspace is currently frozen at `$0/hr`.
    pub frozen: bool,
}

impl DenoWorkspace {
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

/// A Merkle CoW snapshot of a warm Deno `DENO_DIR` cache.
///
/// `cache_key` is a deterministic content key that lets orchestrators
/// deduplicate identical snapshots and hit warm CoW forks.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DenoWorkspaceSnapshot {
    /// Logical workspace id the snapshot was captured from.
    pub workspace_id: String,
    /// ChronoVM Merkle CoW checkpoint id.
    pub checkpoint_id: String,
    /// Deterministic content/cache key for deduplication.
    pub cache_key: String,
}

impl DenoWorkspaceSnapshot {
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

/// The Deno sandbox backend.
#[async_trait]
pub trait DenoKvmSandbox: Send + Sync {
    /// Stable identifier for this sandbox implementation.
    fn sandbox_name(&self) -> &'static str;

    /// Provision an isolated KVM microVM workspace for Deno workloads.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn provision_workspace(&self, spec: &DenoWorkspaceSpec) -> Result<DenoWorkspace, Error>;

    /// Sync raw `deno.json` config into the workspace.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn sync_deno_json(&self, workspace_id: &str, deno_json: &str) -> Result<(), Error>;

    /// Read a workspace file back out (base64 transport).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn read_workspace_file(&self, workspace_id: &str, guest_path: &str)
        -> Result<Vec<u8>, Error>;

    /// Run one Deno job honoring cwd and POSIX `export` env.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn run_job(&self, workspace_id: &str, job: &DenoJobSpec) -> Result<DenoJobOutcome, Error>;

    /// Snapshot the warm `DENO_DIR` cache (Merkle CoW checkpoint).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn snapshot_deno_dir(&self, workspace_id: &str, cache_key: &str)
        -> Result<DenoWorkspaceSnapshot, Error>;

    /// Fan out N-way parallel CoW test-shard/bench execution from a snapshot
    /// using isolated engine clones, registering each branch on the parent
    /// engine AND the parent domain tracker map.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when the fanout width exceeds
    /// [`MAX_FANOUT_WIDTH`] or no branch can be forked.
    async fn fanout_jobs_cow(
        &self,
        workspace_id: &str,
        snap: &DenoWorkspaceSnapshot,
        jobs: &[DenoJobSpec],
    ) -> Result<DenoFanoutReport, Error>;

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

/// Shared, `Arc`-able state for [`ChronoVmDenoSandbox`].
#[derive(Debug)]
struct SandboxState {
    engine: ChronoVmEngine,
    workspaces: RwLock<HashMap<String, DenoWorkspace>>,
    snapshots: RwLock<HashMap<String, DenoWorkspaceSnapshot>>,
}

/// Concrete Deno sandbox backed by ChronoVM.
#[derive(Debug, Clone)]
pub struct ChronoVmDenoSandbox {
    state: Arc<SandboxState>,
}

impl ChronoVmDenoSandbox {
    /// Build from engine.
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self {
            state: Arc::new(SandboxState {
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
    async fn track_workspace(&self, ws: &DenoWorkspace) {
        self.state
            .workspaces
            .write()
            .await
            .insert(ws.workspace_id.clone(), ws.clone());
    }

    /// Retrieve a tracked workspace.
    #[must_use]
    pub async fn get_workspace(&self, workspace_id: &str) -> Option<DenoWorkspace> {
        self.state.workspaces.read().await.get(workspace_id).cloned()
    }

    /// Number of tracked workspaces.
    #[must_use]
    pub async fn tracked_workspace_count(&self) -> usize {
        self.state.workspaces.read().await.len()
    }

    /// Store a snapshot in the domain tracker.
    pub async fn track_snapshot(&self, snap: &DenoWorkspaceSnapshot) {
        self.state
            .snapshots
            .write()
            .await
            .insert(snap.cache_key.clone(), snap.clone());
    }

    /// Retrieve a tracked snapshot by cache key.
    #[must_use]
    pub async fn get_snapshot(&self, cache_key: &str) -> Option<DenoWorkspaceSnapshot> {
        self.state.snapshots.read().await.get(cache_key).cloned()
    }

    /// Number of tracked snapshots.
    #[must_use]
    pub async fn tracked_snapshot_count(&self) -> usize {
        self.state.snapshots.read().await.len()
    }

    /// Look up a tracked workspace or fail with a state error.
    async fn require_workspace(&self, workspace_id: &str) -> Result<DenoWorkspace, Error> {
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
    fn merge_env(env_level: &[(String, String)], job: &DenoJobSpec) -> Vec<(String, String)> {
        let mut merged = env_level.to_vec();
        merged.extend(job.env.iter().cloned());
        merged
    }

    /// Render and exec a prepared job against a sandbox.
    async fn exec_job_in_sandbox(
        engine: &ChronoVmEngine,
        sandbox_id: &str,
        workspace_id: &str,
        job: &DenoJobSpec,
        merged_env: &[(String, String)],
        default_workdir: &str,
    ) -> Result<DenoJobOutcome, Error> {
        let env_pairs: Vec<(&str, &str)> = merged_env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();

        let deno_cmd = job.rendered_command()?;

        // Default cwd to the workspace workdir when unset.
        let default_cwd = default_workdir.trim();
        let cwd = job
            .cwd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| (!default_cwd.is_empty()).then_some(default_cwd));
        let cwd = cwd.filter(|s| !s.is_empty());
        let prepared = build_env_and_cwd_command(&deno_cmd, cwd, &env_pairs);

        let started = Instant::now();
        let out = engine
            .exec_in(sandbox_id, &prepared, None, job.timeout_secs)
            .await?;
        Ok(DenoJobOutcome {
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
impl DenoKvmSandbox for ChronoVmDenoSandbox {
    fn sandbox_name(&self) -> &'static str {
        "chronovm-deno-sandbox"
    }

    async fn provision_workspace(&self, spec: &DenoWorkspaceSpec) -> Result<DenoWorkspace, Error> {
        spec.validate()?;
        let sandbox_id = self
            .state
            .engine
            .create_registered_sandbox(&spec.workspace_id, &spec.template, spec.vcpus, spec.mem_mib)
            .await?;
        let ws = DenoWorkspace {
            workspace_id: spec.workspace_id.clone(),
            sandbox_id,
            template: spec.template.clone(),
            workdir: spec.workdir.clone(),
            vcpus: spec.vcpus,
            mem_mib: spec.mem_mib,
            env_vars: spec.env_vars.clone(),
            deno_json_path: spec.deno_json_path(),
            frozen: false,
        };
        self.track_workspace(&ws).await;
        tracing::info!(
            "provisioned deno workspace {} on {}",
            ws.workspace_id,
            ws.sandbox_id
        );
        Ok(ws)
    }

    async fn sync_deno_json(&self, workspace_id: &str, deno_json: &str) -> Result<(), Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if deno_json.trim().is_empty() {
            return Err(Error::Invalid("deno.json content must not be empty".to_string()));
        }
        let ws = self.require_workspace(workspace_id).await?;
        self.state
            .engine
            .write_file_bytes(
                &ws.sandbox_id,
                &ws.deno_json_path,
                deno_json.as_bytes(),
                None,
            )
            .await?;
        tracing::debug!("synced deno.json into workspace {workspace_id}");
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

    async fn run_job(&self, workspace_id: &str, job: &DenoJobSpec) -> Result<DenoJobOutcome, Error> {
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

    async fn snapshot_deno_dir(
        &self,
        workspace_id: &str,
        cache_key: &str,
    ) -> Result<DenoWorkspaceSnapshot, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if cache_key.trim().is_empty() {
            return Err(Error::Invalid("cache_key must not be empty".to_string()));
        }
        // Deterministic snapshot content key: workspace identity + the
        // caller-supplied cache key. Callers with identical inputs dedup on
        // the same key.
        let full_cache_key = format!("deno:{workspace_id}:{cache_key}");
        let sandbox_id = self.resolve_sandbox(workspace_id).await?;
        let checkpoint_id = self.state.engine.checkpoint_sandbox(&sandbox_id).await?;
        let snap = DenoWorkspaceSnapshot::new(workspace_id, checkpoint_id.clone(), full_cache_key);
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
        snap: &DenoWorkspaceSnapshot,
        jobs: &[DenoJobSpec],
    ) -> Result<DenoFanoutReport, Error> {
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
                    let branch_ws = DenoWorkspace {
                        workspace_id: branch_id.clone(),
                        sandbox_id: id.clone(),
                        template: parent.template.clone(),
                        workdir: parent.workdir.clone(),
                        vcpus: parent.vcpus,
                        mem_mib: parent.mem_mib,
                        env_vars: parent.env_vars.clone(),
                        deno_json_path: parent.deno_json_path.clone(),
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

        let mut report = DenoFanoutReport {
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

/// Default Deno workspace workdir inside the microVM.
pub const DEFAULT_DENO_WORKDIR: &str = "/workspace";