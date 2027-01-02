//! SurrealDB worker abstractions and the ChronoVM worker backend.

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

/// Why a SurrealDB query/migration/graph/vector environment runs inside a ChronoVM microVM
/// rather than a local shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SurrealEnvReason {
    /// Migration/query shards are speculative and branchable via CoW fanout.
    ParallelCoWFanout,
    /// Isolated database instances for untrusted AI agent workloads.
    UntrustedAgentWorkloads,
    /// RocksDB and SurrealKV engines need native Linux storage I/O.
    NativeStorageRequired,
    /// Warm database snapshots should cost nothing between eval runs.
    IdleCostFreeze,
    /// Explicit operator override.
    ExplicitPolicyOverride,
}

impl SurrealEnvReason {
    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ParallelCoWFanout => "parallel_cow_fanout",
            Self::UntrustedAgentWorkloads => "untrusted_agent_workloads",
            Self::NativeStorageRequired => "native_storage_required",
            Self::IdleCostFreeze => "idle_cost_freeze",
            Self::ExplicitPolicyOverride => "explicit_policy_override",
        }
    }
}

/// SurrealDB storage backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SurrealStorageMode {
    /// In-memory store (no persistence, fast startup).
    Memory,
    /// RocksDB embedded key-value store.
    RocksDb,
    /// SurrealKV embedded store (newer, higher-level).
    SurrealKv,
}

impl SurrealStorageMode {
    /// Coerce into a CLI flag value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Memory => "memory",
            Self::RocksDb => "rocksdb",
            Self::SurrealKv => "surrealkv",
        }
    }

    /// Coerce into the `surreal start` CLI storage flag.
    #[must_use]
    pub const fn cli_flag(self) -> &'static str {
        match self {
            Self::Memory => "memory",
            Self::RocksDb => "rocksdb",
            Self::SurrealKv => "surrealkv",
        }
    }
}

/// Specification of a SurrealDB worker workspace microVM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SurrealWorkspaceSpec {
    /// Logical workspace id (SurrealDB-side handle).
    pub workspace_id: String,
    /// SurrealDB namespace.
    pub namespace: String,
    /// SurrealDB database.
    pub database: String,
    /// Storage backend (Memory, RocksDB, SurrealKV).
    pub storage_mode: SurrealStorageMode,
    /// Absolute working directory inside the microVM.
    pub workdir: String,
    /// Sandbox template id.
    pub template: String,
    /// vCPU count.
    pub vcpus: u32,
    /// Memory (MiB).
    pub mem_mib: u32,
    /// POSIX environment variables applied to every query invocation.
    pub env_vars: Vec<(String, String)>,
}

impl SurrealWorkspaceSpec {
    /// Build a spec with defaults from a workspace id, namespace, database, and workdir.
    #[must_use]
    pub fn new(
        workspace_id: impl Into<String>,
        namespace: impl Into<String>,
        database: impl Into<String>,
        workdir: impl Into<String>,
    ) -> Self {
        Self {
            workspace_id: workspace_id.into(),
            namespace: namespace.into(),
            database: database.into(),
            storage_mode: SurrealStorageMode::Memory,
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

    /// Attach storage mode.
    #[must_use]
    pub fn with_storage_mode(mut self, mode: SurrealStorageMode) -> Self {
        self.storage_mode = mode;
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
        if self.namespace.trim().is_empty() {
            return Err(Error::Invalid("namespace must not be empty".to_string()));
        }
        if self.database.trim().is_empty() {
            return Err(Error::Invalid("database must not be empty".to_string()));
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

    /// Guest path for query file inside the microVM.
    #[must_use]
    pub fn query_file_path(&self) -> String {
        let dir = self.workdir.trim_end_matches('/');
        format!("{dir}/query.surql")
    }

    /// Guest path for output file.
    #[must_use]
    pub fn output_file_path(&self) -> String {
        let dir = self.workdir.trim_end_matches('/');
        format!("{dir}/output.json")
    }
}

/// Clamp a mem_mib value to a sane positive range.
fn mib_sanitize(mem_mib: u32) -> u32 {
    if mem_mib == 0 { 1 } else { mem_mib }
}

/// One SurrealDB query job executed inside a workspace: a migration, graph traversal,
/// vector similarity search, or general SurrealQL eval.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SurrealQuerySpec {
    /// Stable job id (used to correlate fanout branches).
    pub job_id: String,
    /// Runner command invoked inside the microVM (typically `surreal`).
    pub runner_cmd: String,
    /// SurrealDB endpoint (e.g., `mem://`, `file://data.db`, `surrealkv://data.kv`).
    pub endpoint: String,
    /// SurrealDB namespace.
    pub namespace: String,
    /// SurrealDB database.
    pub database: String,
    /// Guest path to a `.surql` query file (relative or absolute).
    pub query_file: String,
    /// Enable JSON output mode (`--json` / pretty-print).
    pub json_output: bool,
    /// Optional working directory (defaults to the workspace workdir).
    pub cwd: Option<String>,
    /// POSIX environment variables for this invocation only.
    pub env: Vec<(String, String)>,
    /// Optional wall-clock timeout in seconds.
    pub timeout_secs: Option<u64>,
}

impl SurrealQuerySpec {
    /// Build a minimal query spec.
    #[must_use]
    pub fn new(
        job_id: impl Into<String>,
        runner_cmd: impl Into<String>,
        endpoint: impl Into<String>,
        namespace: impl Into<String>,
        database: impl Into<String>,
        query_file: impl Into<String>,
    ) -> Self {
        Self {
            job_id: job_id.into(),
            runner_cmd: runner_cmd.into(),
            endpoint: endpoint.into(),
            namespace: namespace.into(),
            database: database.into(),
            query_file: query_file.into(),
            json_output: false,
            cwd: None,
            env: Vec::new(),
            timeout_secs: None,
        }
    }

    /// Enable JSON output.
    #[must_use]
    pub fn with_json_output(mut self, json_output: bool) -> Self {
        self.json_output = json_output;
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

    /// Validate query spec fields.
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
        if self.endpoint.trim().is_empty() {
            return Err(Error::Invalid("endpoint must not be empty".to_string()));
        }
        if self.namespace.trim().is_empty() {
            return Err(Error::Invalid("namespace must not be empty".to_string()));
        }
        if self.database.trim().is_empty() {
            return Err(Error::Invalid("database must not be empty".to_string()));
        }
        if self.query_file.trim().is_empty() {
            return Err(Error::Invalid("query_file must not be empty".to_string()));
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

    /// Render the SurrealQL query invocation with safe POSIX quoting.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when the runner command is blank.
    pub fn rendered_command(&self) -> Result<String, Error> {
        build_surreal_command(self)
    }
}

/// Render the SurrealQL query CLI invocation from a spec with safe POSIX quoting.
///
/// The rendered command is `<runner_cmd> sql --endpoint <endpoint> --namespace <ns>
/// --database <db> <query_file> [--json]`. Every token that can contain spaces or quotes
/// is POSIX-quoted so spaces, quotes, and `$` pass through literally.
///
/// # Errors
/// Returns [`Error::Invalid`] when `spec.runner_cmd` is blank.
#[must_use = "the rendered command should be executed or inspected"]
pub fn build_surreal_command(spec: &SurrealQuerySpec) -> Result<String, Error> {
    let runner = spec.runner_cmd.trim();
    if runner.is_empty() {
        return Err(Error::Invalid(
            "surreal query requires a non-empty runner command".to_string(),
        ));
    }
    let mut parts: Vec<String> = vec![
        shell_quote(runner),
        "sql".to_string(),
        "--endpoint".to_string(),
        shell_quote(spec.endpoint.trim()),
        "--namespace".to_string(),
        shell_quote(spec.namespace.trim()),
        "--database".to_string(),
        shell_quote(spec.database.trim()),
    ];
    if spec.json_output {
        parts.push("--json".to_string());
    }
    parts.push(shell_quote(spec.query_file.trim()));
    Ok(parts.join(" "))
}

/// Result of one SurrealDB query job execution.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SurrealQueryOutcome {
    /// Job id this outcome belongs to.
    pub job_id: String,
    /// SurrealDB namespace.
    pub namespace: String,
    /// SurrealDB database.
    pub database: String,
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

impl SurrealQueryOutcome {
    /// True when the query exited successfully.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

/// Aggregated report of an N-way parallel CoW query-eval fanout.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SurrealFanoutReport {
    /// Merkle CoW checkpoint id every branch was forked from.
    pub checkpoint_id: String,
    /// Per-branch query outcomes (sorted by branch order).
    pub outcomes: Vec<SurrealQueryOutcome>,
    /// Count of queries with exit code 0.
    pub passed: usize,
    /// Count of queries with non-zero exit code.
    pub failed: usize,
}

impl SurrealFanoutReport {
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

/// Handle for one open SurrealDB worker workspace.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SurrealWorkspace {
    /// Logical workspace id.
    pub workspace_id: String,
    /// SurrealDB namespace.
    pub namespace: String,
    /// SurrealDB database.
    pub database: String,
    /// Storage backend.
    pub storage_mode: SurrealStorageMode,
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
    /// POSIX environment variables from the spec, applied to every query.
    pub env_vars: Vec<(String, String)>,
    /// Whether the workspace is currently frozen at `$0/hr`.
    pub frozen: bool,
}

impl SurrealWorkspace {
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

/// A Merkle CoW snapshot of a warm SurrealDB workspace.
///
/// `cache_key` is a deterministic content key that lets orchestrators
/// deduplicate identical snapshots and hit warm CoW forks.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SurrealWorkspaceSnapshot {
    /// Logical workspace id the snapshot was captured from.
    pub workspace_id: String,
    /// SurrealDB namespace.
    pub namespace: String,
    /// SurrealDB database.
    pub database: String,
    /// ChronoVM Merkle CoW checkpoint id.
    pub checkpoint_id: String,
    /// Deterministic content/cache key for deduplication.
    pub cache_key: String,
}

impl SurrealWorkspaceSnapshot {
    /// Build a snapshot record.
    #[must_use]
    pub fn new(
        workspace_id: impl Into<String>,
        namespace: impl Into<String>,
        database: impl Into<String>,
        checkpoint_id: impl Into<String>,
        cache_key: impl Into<String>,
    ) -> Self {
        Self {
            workspace_id: workspace_id.into(),
            namespace: namespace.into(),
            database: database.into(),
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
        if self.namespace.trim().is_empty() {
            return Err(Error::Invalid("namespace must not be empty".to_string()));
        }
        if self.database.trim().is_empty() {
            return Err(Error::Invalid("database must not be empty".to_string()));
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

/// The SurrealDB worker backend.
#[async_trait]
pub trait SurrealKvmWorker: Send + Sync {
    /// Stable identifier for this worker implementation.
    fn worker_name(&self) -> &'static str;

    /// Provision an isolated KVM microVM workspace for SurrealDB queries.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn provision_workspace(&self, spec: &SurrealWorkspaceSpec) -> Result<SurrealWorkspace, Error>;

    /// Sync a SurrealQL query file into the workspace.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn sync_surql_file(&self, workspace_id: &str, guest_path: &str, surql_content: &str) -> Result<(), Error>;

    /// Read a workspace file back out (base64 transport).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn read_workspace_file(&self, workspace_id: &str, guest_path: &str) -> Result<Vec<u8>, Error>;

    /// Run one SurrealDB query job honoring cwd and POSIX `export` env.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn run_query(&self, workspace_id: &str, query: &SurrealQuerySpec) -> Result<SurrealQueryOutcome, Error>;

    /// Snapshot the warm DB workspace (Merkle CoW checkpoint).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn snapshot_db_workspace(
        &self,
        workspace_id: &str,
        cache_key: &str,
    ) -> Result<SurrealWorkspaceSnapshot, Error>;

    /// Fan out N-way parallel CoW query-eval execution from a snapshot
    /// using isolated engine clones, registering each branch on the parent
    /// engine AND the parent domain tracker map.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when the fanout width exceeds
    /// [`MAX_FANOUT_WIDTH`] or no branch can be forked.
    async fn fanout_queries_cow(
        &self,
        workspace_id: &str,
        snap: &SurrealWorkspaceSnapshot,
        queries: &[SurrealQuerySpec],
    ) -> Result<SurrealFanoutReport, Error>;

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

/// Shared, `Arc`-able state for [`ChronoVmSurrealWorker`].
#[derive(Debug)]
struct WorkerState {
    engine: ChronoVmEngine,
    workspaces: RwLock<HashMap<String, SurrealWorkspace>>,
    snapshots: RwLock<HashMap<String, SurrealWorkspaceSnapshot>>,
}

/// Concrete SurrealDB worker backed by ChronoVM.
#[derive(Debug, Clone)]
pub struct ChronoVmSurrealWorker {
    state: Arc<WorkerState>,
}

impl ChronoVmSurrealWorker {
    /// Build from engine.
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self {
            state: Arc::new(WorkerState {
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
    async fn track_workspace(&self, ws: &SurrealWorkspace) {
        self.state
            .workspaces
            .write()
            .await
            .insert(ws.workspace_id.clone(), ws.clone());
    }

    /// Retrieve a tracked workspace.
    #[must_use]
    pub async fn get_workspace(&self, workspace_id: &str) -> Option<SurrealWorkspace> {
        self.state.workspaces.read().await.get(workspace_id).cloned()
    }

    /// Number of tracked workspaces.
    #[must_use]
    pub async fn tracked_workspace_count(&self) -> usize {
        self.state.workspaces.read().await.len()
    }

    /// Store a snapshot in the domain tracker.
    pub async fn track_snapshot(&self, snap: &SurrealWorkspaceSnapshot) {
        self.state
            .snapshots
            .write()
            .await
            .insert(snap.cache_key.clone(), snap.clone());
    }

    /// Retrieve a tracked snapshot by cache key.
    #[must_use]
    pub async fn get_snapshot(&self, cache_key: &str) -> Option<SurrealWorkspaceSnapshot> {
        self.state.snapshots.read().await.get(cache_key).cloned()
    }

    /// Number of tracked snapshots.
    #[must_use]
    pub async fn tracked_snapshot_count(&self) -> usize {
        self.state.snapshots.read().await.len()
    }

    /// Look up a tracked workspace or fail with a state error.
    async fn require_workspace(&self, workspace_id: &str) -> Result<SurrealWorkspace, Error> {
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

    /// Merge workspace-level and query-level env; query wins.
    fn merge_env(env_level: &[(String, String)], query: &SurrealQuerySpec) -> Vec<(String, String)> {
        let mut merged = env_level.to_vec();
        merged.extend(query.env.iter().cloned());
        merged
    }

    /// Render and exec a prepared query against a sandbox.
    #[allow(clippy::too_many_arguments)]
    async fn exec_query_in_sandbox(
        engine: &ChronoVmEngine,
        sandbox_id: &str,
        workspace_id: &str,
        namespace: &str,
        database: &str,
        query: &SurrealQuerySpec,
        merged_env: &[(String, String)],
        default_workdir: &str,
    ) -> Result<SurrealQueryOutcome, Error> {
        let env_pairs: Vec<(&str, &str)> = merged_env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();

        let surreal_cmd = query.rendered_command()?;

        // Default cwd to the workspace workdir when unset.
        let default_cwd = default_workdir.trim();
        let cwd = query
            .cwd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| (!default_cwd.is_empty()).then_some(default_cwd));
        let cwd = cwd.filter(|s| !s.is_empty());
        let prepared = build_env_and_cwd_command(&surreal_cmd, cwd, &env_pairs);

        let started = Instant::now();
        let out = engine
            .exec_in(sandbox_id, &prepared, None, query.timeout_secs)
            .await?;
        Ok(SurrealQueryOutcome {
            job_id: query.job_id.clone(),
            namespace: namespace.to_string(),
            database: database.to_string(),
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
impl SurrealKvmWorker for ChronoVmSurrealWorker {
    fn worker_name(&self) -> &'static str {
        "chronovm-surrealdb-worker"
    }

    async fn provision_workspace(&self, spec: &SurrealWorkspaceSpec) -> Result<SurrealWorkspace, Error> {
        spec.validate()?;
        let sandbox_id = self
            .state
            .engine
            .create_registered_sandbox(&spec.workspace_id, &spec.template, spec.vcpus, spec.mem_mib)
            .await?;
        let ws = SurrealWorkspace {
            workspace_id: spec.workspace_id.clone(),
            namespace: spec.namespace.clone(),
            database: spec.database.clone(),
            storage_mode: spec.storage_mode,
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
            "provisioned surrealdb workspace {} on {}",
            ws.workspace_id,
            ws.sandbox_id
        );
        Ok(ws)
    }

    async fn sync_surql_file(
        &self,
        workspace_id: &str,
        guest_path: &str,
        surql_content: &str,
    ) -> Result<(), Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if guest_path.trim().is_empty() {
            return Err(Error::Invalid("guest_path must not be empty".to_string()));
        }
        if surql_content.trim().is_empty() {
            return Err(Error::Invalid("SurrealQL content must not be empty".to_string()));
        }
        let ws = self.require_workspace(workspace_id).await?;
        self.state
            .engine
            .write_file_bytes(&ws.sandbox_id, guest_path, surql_content.as_bytes(), None)
            .await?;
        tracing::debug!("synced SurrealQL file into workspace {workspace_id}");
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

    async fn run_query(
        &self,
        workspace_id: &str,
        query: &SurrealQuerySpec,
    ) -> Result<SurrealQueryOutcome, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        query.validate()?;
        let ws = self.require_workspace(workspace_id).await?;

        let merged = Self::merge_env(&ws.env_vars, query);
        Self::exec_query_in_sandbox(
            &self.state.engine,
            &ws.sandbox_id,
            workspace_id,
            &ws.namespace,
            &ws.database,
            query,
            &merged,
            &ws.workdir,
        )
        .await
    }

    async fn snapshot_db_workspace(
        &self,
        workspace_id: &str,
        cache_key: &str,
    ) -> Result<SurrealWorkspaceSnapshot, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if cache_key.trim().is_empty() {
            return Err(Error::Invalid("cache_key must not be empty".to_string()));
        }
        let ws = self.require_workspace(workspace_id).await?;
        // Deterministic snapshot content key: workspace identity + namespace/database + the
        // caller-supplied cache key. Callers with identical inputs dedup on the same key.
        let full_cache_key = format!("surrealdb:{}:{}/{cache_key}", ws.namespace, ws.database);
        let sandbox_id = self.resolve_sandbox(workspace_id).await?;
        let checkpoint_id = self.state.engine.checkpoint_sandbox(&sandbox_id).await?;
        let snap = SurrealWorkspaceSnapshot::new(
            workspace_id,
            &ws.namespace,
            &ws.database,
            checkpoint_id.clone(),
            full_cache_key,
        );
        snap.validate()?;
        self.track_snapshot(&snap).await;
        tracing::debug!(
            "snapshotted workspace {workspace_id} as {checkpoint_id} (cache_key {})",
            snap.cache_key
        );
        Ok(snap)
    }

    async fn fanout_queries_cow(
        &self,
        workspace_id: &str,
        snap: &SurrealWorkspaceSnapshot,
        queries: &[SurrealQuerySpec],
    ) -> Result<SurrealFanoutReport, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        snap.validate()?;
        if queries.is_empty() {
            return Err(Error::Invalid("fanout queries must not be empty".to_string()));
        }
        if queries.len() > MAX_FANOUT_WIDTH {
            return Err(Error::Invalid(format!(
                "fanout width {} exceeds max {MAX_FANOUT_WIDTH}",
                queries.len()
            )));
        }
        for query in queries {
            query.validate()?;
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

        let mut outcomes = Vec::with_capacity(queries.len());
        let mut first_err: Option<Error> = None;

        for (branch_idx, query) in queries.iter().enumerate() {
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
                    let branch_ws = SurrealWorkspace {
                        workspace_id: branch_id.clone(),
                        namespace: parent.namespace.clone(),
                        database: parent.database.clone(),
                        storage_mode: parent.storage_mode,
                        sandbox_id: id.clone(),
                        template: parent.template.clone(),
                        workdir: parent.workdir.clone(),
                        vcpus: parent.vcpus,
                        mem_mib: parent.mem_mib,
                        env_vars: parent.env_vars.clone(),
                        frozen: false,
                    };
                    self.track_workspace(&branch_ws).await;

                    let merged = Self::merge_env(&branch_ws.env_vars, query);
                    let query_result = Self::exec_query_in_sandbox(
                        &self.state.engine,
                        &id,
                        workspace_id,
                        &branch_ws.namespace,
                        &branch_ws.database,
                        query,
                        &merged,
                        &branch_ws.workdir,
                    )
                    .await;
                    match query_result {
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

        let mut report = SurrealFanoutReport {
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
pub fn derive_cache_key(files: &[( &str, &[u8])]) -> String {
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

/// Default SurrealDB workspace workdir inside the microVM.
pub const DEFAULT_SURREAL_WORKDIR: &str = "/workspace";