//! LanceDB vector-index RAG/benchmark abstractions and the ChronoVM worker backend.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use crate::client::{
    build_env_and_cwd_command, build_lance_command, encode_base64, DEFAULT_MEM_MIB,
    DEFAULT_TEMPLATE, DEFAULT_VCPUS, MAX_FANOUT_WIDTH,
};
use crate::engine::ChronoVmEngine;
use crate::error::Error;

/// Why a LanceDB vector-index workload runs inside a ChronoVM microVM rather
/// than an in-process embedded session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanceEnvReason {
    /// Retrieval/benchmark/eval queries are speculative and branchable via CoW fanout.
    ParallelCoWFanout,
    /// Native Lance (Rust + Arrow) execution needs full Linux syscalls and SIMD.
    NativeIndexBuildRequired,
    /// Untrusted query filters and agent-supplied SQL must be sandboxed.
    UntrustedQueryFilters,
    /// Warm index VMs should cost nothing between benchmark batches.
    IdleCostFreeze,
    /// Explicit operator override.
    ExplicitPolicyOverride,
}

impl LanceEnvReason {
    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ParallelCoWFanout => "parallel_cow_fanout",
            Self::NativeIndexBuildRequired => "native_index_build_required",
            Self::UntrustedQueryFilters => "untrusted_query_filters",
            Self::IdleCostFreeze => "idle_cost_freeze",
            Self::ExplicitPolicyOverride => "explicit_policy_override",
        }
    }
}

/// Distance metric used by a LanceDB vector search.
///
/// Maps to the Lance/Arrow `MetricType` variants supported by LanceDB tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LanceMetric {
    /// Squared L2 (Euclidean) distance.
    L2,
    /// Cosine distance (`1 - cosine_similarity`).
    Cosine,
    /// Negative dot product.
    Dot,
}

impl LanceMetric {
    /// Coerce into the `lance-worker --metric` CLI string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::L2 => "l2",
            Self::Cosine => "cosine",
            Self::Dot => "dot",
        }
    }

    /// All metrics, in stable order.
    #[must_use]
    pub const fn all() -> [Self; 3] {
        [Self::L2, Self::Cosine, Self::Dot]
    }
}

/// Specification of a LanceDB vector-index workspace microVM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LanceWorkspaceSpec {
    /// Logical workspace id (Lance-side handle).
    pub workspace_id: String,
    /// URI of the Lance dataset (`/workspace/data.lance`, `s3://…`, …).
    pub db_uri: String,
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

impl LanceWorkspaceSpec {
    /// Build a spec with defaults from a workspace id and workdir.
    #[must_use]
    pub fn new(
        workspace_id: impl Into<String>,
        db_uri: impl Into<String>,
        workdir: impl Into<String>,
    ) -> Self {
        Self {
            workspace_id: workspace_id.into(),
            db_uri: db_uri.into(),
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
        if self.db_uri.trim().is_empty() {
            return Err(Error::Invalid("db_uri must not be empty".to_string()));
        }
        if !self.workdir.trim().starts_with('/') {
            return Err(Error::Invalid(
                "workdir must be an absolute path".to_string(),
            ));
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

    /// Guest path of the synced seed config inside the microVM.
    #[must_use]
    pub fn seed_config_path(&self) -> String {
        let dir = self.workdir.trim_end_matches('/');
        format!("{dir}/lance-worker.json")
    }
}

/// One LanceDB query (RAG retrieval, index benchmark, or agent evaluation)
/// executed inside a workspace against the baseline Lance dataset.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LanceQuerySpec {
    /// Stable query id (used to correlate fanout branches).
    pub query_id: String,
    /// Guest `lance-worker` runner subcommand (`search`, `benchmark`, `eval`).
    pub runner_cmd: String,
    /// Lance table to search.
    pub table_name: String,
    /// Distance metric.
    pub metric: LanceMetric,
    /// Number of nearest neighbours to return.
    pub top_k: u32,
    /// Optional scalar pre/post-filter SQL (`WHERE` fragment).
    pub filter_sql: Option<String>,
    /// Optional IVF_PQ / LSAN nprobes override.
    pub nprobes: Option<u32>,
    /// Optional working directory (defaults to the workspace workdir).
    pub cwd: Option<String>,
    /// POSIX environment variables for this invocation only.
    pub env: Vec<(String, String)>,
    /// Optional wall-clock timeout in seconds.
    pub timeout_secs: Option<u64>,
}

impl LanceQuerySpec {
    /// Build a minimal query spec for a vector search.
    #[must_use]
    pub fn new(
        query_id: impl Into<String>,
        runner_cmd: impl Into<String>,
        table_name: impl Into<String>,
    ) -> Self {
        Self {
            query_id: query_id.into(),
            runner_cmd: runner_cmd.into(),
            table_name: table_name.into(),
            metric: LanceMetric::L2,
            top_k: 10,
            filter_sql: None,
            nprobes: None,
            cwd: None,
            env: Vec::new(),
            timeout_secs: None,
        }
    }

    /// Set the distance metric.
    #[must_use]
    pub fn with_metric(mut self, metric: LanceMetric) -> Self {
        self.metric = metric;
        self
    }

    /// Set `top_k`.
    #[must_use]
    pub fn with_top_k(mut self, top_k: u32) -> Self {
        self.top_k = top_k;
        self
    }

    /// Attach a scalar filter SQL fragment.
    #[must_use]
    pub fn with_filter(mut self, filter_sql: impl Into<String>) -> Self {
        self.filter_sql = Some(filter_sql.into());
        self
    }

    /// Attach an `nprobes` override.
    #[must_use]
    pub fn with_nprobes(mut self, nprobes: u32) -> Self {
        self.nprobes = Some(nprobes);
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
        if self.query_id.trim().is_empty() {
            return Err(Error::Invalid("query_id must not be empty".to_string()));
        }
        if self.runner_cmd.trim().is_empty() {
            return Err(Error::Invalid(
                "runner_cmd must not be empty".to_string(),
            ));
        }
        if self.table_name.trim().is_empty() {
            return Err(Error::Invalid(
                "table_name must not be empty".to_string(),
            ));
        }
        if self.top_k == 0 {
            return Err(Error::Invalid(
                "top_k must be > 0 for a vector search".to_string(),
            ));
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

    /// Render the `lance-worker` CLI invocation.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when required fields are empty.
    pub fn rendered_command(&self) -> Result<String, Error> {
        build_lance_command(self)
    }
}

/// Result of one LanceDB query execution.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LanceQueryOutcome {
    /// Query id this outcome belongs to.
    pub query_id: String,
    /// Lance table that was searched.
    pub table_name: String,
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

impl LanceQueryOutcome {
    /// True when the query exited successfully.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

/// Aggregated report of an N-way parallel CoW query fanout.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LanceFanoutReport {
    /// Merkle CoW checkpoint id every branch was forked from.
    pub checkpoint_id: String,
    /// Per-branch query outcomes (sorted by branch order).
    pub outcomes: Vec<LanceQueryOutcome>,
    /// Count of queries with exit code 0.
    pub passed: usize,
    /// Count of queries with non-zero exit code.
    pub failed: usize,
}

impl LanceFanoutReport {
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

/// Handle for one open LanceDB vector-index workspace.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LanceWorkspace {
    /// Logical workspace id.
    pub workspace_id: String,
    /// Concrete ChronoVM sandbox id.
    pub sandbox_id: String,
    /// URI of the baseline Lance dataset inside the guest.
    pub db_uri: String,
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
    /// Guest path of the synced seed config.
    pub seed_config_path: String,
    /// Whether the workspace is currently frozen at `$0/hr`.
    pub frozen: bool,
}

impl LanceWorkspace {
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

/// A Merkle CoW snapshot captured from a warm LanceDB index workspace.
///
/// `cache_key` is a deterministic content key that lets orchestrators
/// deduplicate identical snapshots and hit warm CoW forks. Because forks are
/// copy-on-write, the baseline Lance dataset is never mutated by fanout queries.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LanceIndexSnapshot {
    /// Logical workspace id the snapshot was captured from.
    pub workspace_id: String,
    /// ChronoVM Merkle CoW checkpoint id.
    pub checkpoint_id: String,
    /// Deterministic content/cache key for deduplication.
    pub cache_key: String,
}

impl LanceIndexSnapshot {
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
            return Err(Error::Invalid(
                "checkpoint_id must not be empty".to_string(),
            ));
        }
        if self.cache_key.trim().is_empty() {
            return Err(Error::Invalid(
                "cache_key must not be empty".to_string(),
            ));
        }
        Ok(())
    }
}

/// The LanceDB vector-index worker backend.
#[async_trait]
pub trait LanceKvmWorker: Send + Sync {
    /// Stable identifier for this worker implementation.
    fn worker_name(&self) -> &'static str;

    /// Provision an isolated KVM microVM workspace holding a Lance dataset.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn provision_workspace(&self, spec: &LanceWorkspaceSpec) -> Result<LanceWorkspace, Error>;

    /// Sync the raw seed config bytes into the workspace.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn sync_seed_config(&self, workspace_id: &str, config_json: &str) -> Result<(), Error>;

    /// Read a workspace file back out (base64 transport).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn read_workspace_file(&self, workspace_id: &str, guest_path: &str) -> Result<Vec<u8>, Error>;

    /// Run one LanceDB query honoring cwd and POSIX `export` env.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn run_query(&self, workspace_id: &str, query: &LanceQuerySpec)
        -> Result<LanceQueryOutcome, Error>;

    /// Snapshot the warm index workspace (Merkle CoW checkpoint).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn snapshot_index_workspace(
        &self,
        workspace_id: &str,
        cache_key: &str,
    ) -> Result<LanceIndexSnapshot, Error>;

    /// Fan out N-way parallel CoW query execution from a snapshot using
    /// isolated engine clones, registering each branch on the parent engine
    /// AND the parent domain tracker map.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when the fanout width exceeds
    /// [`MAX_FANOUT_WIDTH`] or no branch can be forked.
    async fn fanout_queries_cow(
        &self,
        workspace_id: &str,
        snap: &LanceIndexSnapshot,
        queries: &[LanceQuerySpec],
    ) -> Result<LanceFanoutReport, Error>;

    /// Freeze an idle index workspace at `$0/hr`.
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

/// Shared, `Arc`-able state for [`ChronoVmLanceWorker`].
#[derive(Debug)]
struct WorkerState {
    engine: ChronoVmEngine,
    workspaces: RwLock<HashMap<String, LanceWorkspace>>,
    snapshots: RwLock<HashMap<String, LanceIndexSnapshot>>,
}

/// Concrete LanceDB vector-index worker backed by ChronoVM.
#[derive(Debug, Clone)]
pub struct ChronoVmLanceWorker {
    state: Arc<WorkerState>,
}

impl ChronoVmLanceWorker {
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
    async fn track_workspace(&self, ws: &LanceWorkspace) {
        self.state
            .workspaces
            .write()
            .await
            .insert(ws.workspace_id.clone(), ws.clone());
    }

    /// Retrieve a tracked workspace.
    #[must_use]
    pub async fn get_workspace(&self, workspace_id: &str) -> Option<LanceWorkspace> {
        self.state.workspaces.read().await.get(workspace_id).cloned()
    }

    /// Number of tracked workspaces.
    #[must_use]
    pub async fn tracked_workspace_count(&self) -> usize {
        self.state.workspaces.read().await.len()
    }

    /// Store a snapshot in the domain tracker.
    pub async fn track_snapshot(&self, snap: &LanceIndexSnapshot) {
        self.state
            .snapshots
            .write()
            .await
            .insert(snap.cache_key.clone(), snap.clone());
    }

    /// Retrieve a tracked snapshot by cache key.
    #[must_use]
    pub async fn get_snapshot(&self, cache_key: &str) -> Option<LanceIndexSnapshot> {
        self.state.snapshots.read().await.get(cache_key).cloned()
    }

    /// Number of tracked snapshots.
    #[must_use]
    pub async fn tracked_snapshot_count(&self) -> usize {
        self.state.snapshots.read().await.len()
    }

    /// Look up a tracked workspace or fail with a state error.
    async fn require_workspace(&self, workspace_id: &str) -> Result<LanceWorkspace, Error> {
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
    fn merge_env(env_level: &[(String, String)], query: &LanceQuerySpec) -> Vec<(String, String)> {
        let mut merged = env_level.to_vec();
        merged.extend(query.env.iter().cloned());
        merged
    }

    /// Render and exec a prepared query against a sandbox.
    async fn exec_query_in_sandbox(
        engine: &ChronoVmEngine,
        sandbox_id: &str,
        workspace_id: &str,
        table_name: &str,
        query: &LanceQuerySpec,
        merged_env: &[(String, String)],
        default_workdir: &str,
    ) -> Result<LanceQueryOutcome, Error> {
        let env_pairs: Vec<(&str, &str)> = merged_env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();

        let lance_cmd = query.rendered_command()?;

        // Default cwd to the workspace workdir when unset.
        let default_cwd = default_workdir.trim();
        let cwd = query
            .cwd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| (!default_cwd.is_empty()).then_some(default_cwd));
        let cwd = cwd.filter(|s| !s.is_empty());
        let prepared = build_env_and_cwd_command(&lance_cmd, cwd, &env_pairs);

        let started = Instant::now();
        let out = engine
            .exec_in(sandbox_id, &prepared, None, query.timeout_secs)
            .await?;
        Ok(LanceQueryOutcome {
            query_id: query.query_id.clone(),
            table_name: table_name.to_string(),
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
impl LanceKvmWorker for ChronoVmLanceWorker {
    fn worker_name(&self) -> &'static str {
        "chronovm-lancedb-worker"
    }

    async fn provision_workspace(&self, spec: &LanceWorkspaceSpec) -> Result<LanceWorkspace, Error> {
        spec.validate()?;
        let sandbox_id = self
            .state
            .engine
            .create_registered_sandbox(
                &spec.workspace_id,
                &spec.template,
                spec.vcpus,
                spec.mem_mib,
            )
            .await?;
        let ws = LanceWorkspace {
            workspace_id: spec.workspace_id.clone(),
            sandbox_id,
            db_uri: spec.db_uri.clone(),
            template: spec.template.clone(),
            workdir: spec.workdir.clone(),
            vcpus: spec.vcpus,
            mem_mib: spec.mem_mib,
            env_vars: spec.env_vars.clone(),
            seed_config_path: spec.seed_config_path(),
            frozen: false,
        };
        self.track_workspace(&ws).await;
        tracing::info!(
            "provisioned lancedb workspace {} on {}",
            ws.workspace_id,
            ws.sandbox_id
        );
        Ok(ws)
    }

    async fn sync_seed_config(&self, workspace_id: &str, config_json: &str) -> Result<(), Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if config_json.trim().is_empty() {
            return Err(Error::Invalid(
                "seed config contents must not be empty".to_string(),
            ));
        }
        let ws = self.require_workspace(workspace_id).await?;
        self.state
            .engine
            .write_file_bytes(
                &ws.sandbox_id,
                &ws.seed_config_path,
                config_json.as_bytes(),
                None,
            )
            .await?;
        tracing::debug!("synced seed config into workspace {workspace_id}");
        Ok(())
    }

    async fn read_workspace_file(&self, workspace_id: &str, guest_path: &str) -> Result<Vec<u8>, Error> {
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
        query: &LanceQuerySpec,
    ) -> Result<LanceQueryOutcome, Error> {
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
            &query.table_name,
            query,
            &merged,
            &ws.workdir,
        )
        .await
    }

    async fn snapshot_index_workspace(
        &self,
        workspace_id: &str,
        cache_key: &str,
    ) -> Result<LanceIndexSnapshot, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if cache_key.trim().is_empty() {
            return Err(Error::Invalid(
                "cache_key must not be empty".to_string(),
            ));
        }
        // Deterministic snapshot content key: workspace identity + the
        // caller-supplied cache key. Callers with identical inputs dedup on
        // the same key.
        let full_cache_key = format!("lancedb:{workspace_id}:{cache_key}");
        let sandbox_id = self.resolve_sandbox(workspace_id).await?;
        let checkpoint_id = self.state.engine.checkpoint_sandbox(&sandbox_id).await?;
        let snap = LanceIndexSnapshot::new(
            workspace_id,
            checkpoint_id.clone(),
            full_cache_key,
        );
        snap.validate()?;
        self.track_snapshot(&snap).await;
        tracing::debug!(
            "snapshotted index workspace {workspace_id} as {checkpoint_id} (cache_key {})",
            snap.cache_key
        );
        Ok(snap)
    }

    async fn fanout_queries_cow(
        &self,
        workspace_id: &str,
        snap: &LanceIndexSnapshot,
        queries: &[LanceQuerySpec],
    ) -> Result<LanceFanoutReport, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        snap.validate()?;
        if queries.is_empty() {
            return Err(Error::Invalid(
                "fanout queries must not be empty".to_string(),
            ));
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
                .fork_registered_sandbox(
                    &snap.checkpoint_id,
                    &branch_id,
                    parent.vcpus,
                    parent.mem_mib,
                )
                .await;
            match sandbox_id {
                Ok(id) => {
                    // Register the forked branch on BOTH the parent engine
                    // registry and the parent domain tracker map.
                    self.state
                        .engine
                        .register_sandbox(&branch_id, id.clone())
                        .await;
                    let branch_ws = LanceWorkspace {
                        workspace_id: branch_id.clone(),
                        sandbox_id: id.clone(),
                        db_uri: parent.db_uri.clone(),
                        template: parent.template.clone(),
                        workdir: parent.workdir.clone(),
                        vcpus: parent.vcpus,
                        mem_mib: parent.mem_mib,
                        env_vars: parent.env_vars.clone(),
                        seed_config_path: parent.seed_config_path.clone(),
                        frozen: false,
                    };
                    self.track_workspace(&branch_ws).await;

                    let merged = Self::merge_env(&branch_ws.env_vars, query);
                    let query_result = Self::exec_query_in_sandbox(
                        &self.state.engine,
                        &id,
                        workspace_id,
                        &query.table_name,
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

        let mut report = LanceFanoutReport {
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
        tracing::debug!("froze index workspace {workspace_id} at $0/hr");
        Ok(())
    }

    async fn wake_workspace(&self, workspace_id: &str) -> Result<(), Error> {
        let sandbox_id = self.resolve_sandbox(workspace_id).await?;
        self.state.engine.wake_sandbox(&sandbox_id).await?;
        self.set_frozen(workspace_id, false).await;
        tracing::debug!("woke index workspace {workspace_id}");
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

/// Default LanceDB workspace workdir inside the microVM.
pub const DEFAULT_LANCE_WORKDIR: &str = "/workspace";