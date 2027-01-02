//! Typst compiler abstractions and the ChronoVM compiler backend.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use crate::client::{
    build_env_and_cwd_command, build_typst_command, encode_base64, DEFAULT_MEM_MIB,
    DEFAULT_TEMPLATE, DEFAULT_VCPUS, MAX_FANOUT_WIDTH,
};
use crate::engine::ChronoVmEngine;
use crate::error::Error;

/// Why a Typst document compilation runs inside a ChronoVM microVM rather than
/// a local shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TypstEnvReason {
    /// Batch compilations are speculative and should be branchable via CoW fanout.
    ParallelCoWFanout,
    /// Typst needs native font/package caches and full Linux syscalls.
    NativeCompilerRequired,
    /// Untrusted `.typ` documents, packages, and font bundles must be isolated.
    UntrustedDocuments,
    /// Idle workspaces should cost nothing between compile runs.
    IdleCostFreeze,
    /// Explicit operator override.
    ExplicitPolicyOverride,
}

impl TypstEnvReason {
    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ParallelCoWFanout => "parallel_cow_fanout",
            Self::NativeCompilerRequired => "native_compiler_required",
            Self::UntrustedDocuments => "untrusted_documents",
            Self::IdleCostFreeze => "idle_cost_freeze",
            Self::ExplicitPolicyOverride => "explicit_policy_override",
        }
    }
}

/// Output format for `typst compile`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TypstFormat {
    /// `typst compile --format pdf` — PDF output.
    Pdf,
    /// `typst compile --format svg` — SVG output.
    Svg,
    /// `typst compile --format png` — PNG raster image output.
    Png,
    /// `typst compile --format html` — HTML output.
    Html,
}

impl TypstFormat {
    /// Coerce into the `typst compile --format` string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Svg => "svg",
            Self::Png => "png",
            Self::Html => "html",
        }
    }

    /// Suggest a default output filename extension for this format.
    #[must_use]
    pub const fn default_extension(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Svg => "svg",
            Self::Png => "png",
            Self::Html => "html",
        }
    }
}

/// Specification of a Typst compiler workspace microVM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TypstWorkspaceSpec {
    /// Logical workspace id (Typst-side handle).
    pub workspace_id: String,
    /// Absolute working directory inside the microVM.
    pub workdir: String,
    /// Sandbox template id.
    pub template: String,
    /// vCPU count.
    pub vcpus: u32,
    /// Memory (MiB).
    pub mem_mib: u32,
    /// POSIX environment variables applied to every `typst` invocation.
    pub env_vars: Vec<(String, String)>,
}

impl TypstWorkspaceSpec {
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

    /// Guest path of the font cache directory inside the microVM.
    #[must_use]
    pub fn font_cache_path(&self) -> String {
        let dir = self.workdir.trim_end_matches('/');
        format!("{dir}/.fonts")
    }

    /// Guest path where synced `.typ` documents land.
    #[must_use]
    pub fn documents_dir(&self) -> String {
        let dir = self.workdir.trim_end_matches('/');
        format!("{dir}/doc")
    }
}

/// One `typst compile` job executed inside a workspace.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TypstCompileSpec {
    /// Stable job id (used to correlate fanout branches).
    pub job_id: String,
    /// Input `.typ` document path (guest path).
    pub input_path: String,
    /// Output artifact path (guest path).
    pub output_path: String,
    /// Output format.
    pub format: TypstFormat,
    /// Optional `--root <dir>`.
    pub root_dir: Option<String>,
    /// Optional `--font-path <dir>` entries.
    pub font_paths: Vec<String>,
    /// Optional `--input key=value` pairs.
    pub inputs: Vec<(String, String)>,
    /// Optional PPI for PNG rendering (`--ppi`).
    pub ppi: Option<u32>,
    /// Optional working directory (defaults to the workspace workdir).
    pub cwd: Option<String>,
    /// POSIX environment variables for this invocation only.
    pub env: Vec<(String, String)>,
    /// Optional wall-clock timeout in seconds.
    pub timeout_secs: Option<u64>,
}

impl TypstCompileSpec {
    /// Build a minimal compile spec for a job.
    #[must_use]
    pub fn new(
        job_id: impl Into<String>,
        input_path: impl Into<String>,
        output_path: impl Into<String>,
        format: TypstFormat,
    ) -> Self {
        Self {
            job_id: job_id.into(),
            input_path: input_path.into(),
            output_path: output_path.into(),
            format,
            root_dir: None,
            font_paths: Vec::new(),
            inputs: Vec::new(),
            ppi: None,
            cwd: None,
            env: Vec::new(),
            timeout_secs: None,
        }
    }

    /// Attach `--root <dir>`.
    #[must_use]
    pub fn with_root_dir(mut self, dir: impl Into<String>) -> Self {
        self.root_dir = Some(dir.into());
        self
    }

    /// Attach a `--font-path <dir>` entry.
    #[must_use]
    pub fn with_font_path(mut self, path: impl Into<String>) -> Self {
        self.font_paths.push(path.into());
        self
    }

    /// Attach an `--input key=value` pair.
    #[must_use]
    pub fn with_input(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.inputs.push((key.into(), value.into()));
        self
    }

    /// Attach `--ppi` for PNG rendering.
    #[must_use]
    pub fn with_ppi(mut self, ppi: u32) -> Self {
        self.ppi = Some(ppi);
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

    /// Validate compile spec fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.job_id.trim().is_empty() {
            return Err(Error::Invalid("job_id must not be empty".to_string()));
        }
        if self.input_path.trim().is_empty() {
            return Err(Error::Invalid("input_path must not be empty".to_string()));
        }
        if self.output_path.trim().is_empty() {
            return Err(Error::Invalid("output_path must not be empty".to_string()));
        }
        for (k, _) in &self.inputs {
            if k.trim().is_empty() {
                return Err(Error::Invalid("input keys must not be empty".to_string()));
            }
        }
        for fp in &self.font_paths {
            if fp.trim().is_empty() {
                return Err(Error::Invalid("font paths must not be empty".to_string()));
            }
        }
        if self.timeout_secs == Some(0) {
            return Err(Error::Invalid("timeout_secs must be > 0".to_string()));
        }
        if self.ppi == Some(0) {
            return Err(Error::Invalid("ppi must be > 0".to_string()));
        }
        Ok(())
    }

    /// Render the `typst compile` CLI invocation.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when paths are empty or format unknown.
    pub fn rendered_command(&self) -> Result<String, Error> {
        let base = build_typst_command(
            self.format.as_str(),
            &self.input_path,
            &self.output_path,
            self.root_dir.as_deref(),
            &self.font_paths,
            &self.inputs,
        )?;
        // Append --ppi if set and format is png.
        if self.format == TypstFormat::Png {
            if let Some(ppi) = self.ppi.filter(|&p| p > 0) {
                return Ok(format!("{base} --ppi {ppi}"));
            }
        }
        Ok(base)
    }
}

/// Result of one `typst compile` execution.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TypstCompileOutcome {
    /// Job id this outcome belongs to.
    pub job_id: String,
    /// Output format.
    pub format: TypstFormat,
    /// Logical workspace id.
    pub workspace_id: String,
    /// Concrete sandbox id.
    pub sandbox_id: String,
    /// Output artifact path.
    pub output_path: String,
    /// Process exit code.
    pub exit_code: i32,
    /// Clean stdout (sentinel stripped).
    pub stdout: String,
    /// Raw stderr.
    pub stderr: String,
    /// Wall-clock duration in milliseconds.
    pub duration_ms: u64,
}

impl TypstCompileOutcome {
    /// True when the compile exited successfully.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

/// Aggregated report of an N-way parallel CoW compile fanout.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TypstBatchReport {
    /// Merkle CoW checkpoint id every branch was forked from.
    pub checkpoint_id: String,
    /// Per-branch compile outcomes (sorted by branch order).
    pub outcomes: Vec<TypstCompileOutcome>,
    /// Count of jobs with exit code 0.
    pub passed: usize,
    /// Count of jobs with non-zero exit code.
    pub failed: usize,
}

impl TypstBatchReport {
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

/// Handle for one open Typst compiler workspace.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TypstWorkspace {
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
    /// POSIX environment variables from the spec, applied to every compile.
    pub env_vars: Vec<(String, String)>,
    /// Guest path of the font cache directory.
    pub font_cache_path: String,
    /// Guest path where synced `.typ` documents land.
    pub documents_dir: String,
    /// Whether the workspace is currently frozen at `$0/hr`.
    pub frozen: bool,
}

impl TypstWorkspace {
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

/// A Merkle CoW snapshot captured from a warm Typst compiler workspace.
///
/// `cache_key` is a deterministic content key that lets orchestrators
/// deduplicate identical snapshots and hit warm CoW forks.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TypstWorkspaceSnapshot {
    /// Logical workspace id the snapshot was captured from.
    pub workspace_id: String,
    /// ChronoVM Merkle CoW checkpoint id.
    pub checkpoint_id: String,
    /// Deterministic content/cache key for deduplication.
    pub cache_key: String,
}

impl TypstWorkspaceSnapshot {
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

/// The Typst compiler runner backend.
#[async_trait]
pub trait TypstKvmCompiler: Send + Sync {
    /// Stable identifier for this compiler implementation.
    fn compiler_name(&self) -> &'static str;

    /// Provision an isolated KVM microVM workspace for Typst compilation.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn provision_workspace(&self, spec: &TypstWorkspaceSpec)
        -> Result<TypstWorkspace, Error>;

    /// Sync a `.typ` document into the workspace.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn sync_document(
        &self,
        workspace_id: &str,
        document_name: &str,
        typst_source: &str,
    ) -> Result<String, Error>;

    /// Read a compiled artifact back out (base64 transport).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn read_artifact(&self, workspace_id: &str, guest_path: &str) -> Result<Vec<u8>, Error>;

    /// Compile one `.typ` document honoring cwd and POSIX `export` env.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn compile_document(
        &self,
        workspace_id: &str,
        job: &TypstCompileSpec,
    ) -> Result<TypstCompileOutcome, Error>;

    /// Snapshot the warm workspace (Merkle CoW checkpoint) with font/package
    /// caches.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn snapshot_font_cache(
        &self,
        workspace_id: &str,
        cache_key: &str,
    ) -> Result<TypstWorkspaceSnapshot, Error>;

    /// Fan out N-way parallel CoW batch compile from a snapshot using isolated
    /// engine clones, registering each branch on the parent engine AND the
    /// parent domain tracker map.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when the fanout width exceeds
    /// [`MAX_FANOUT_WIDTH`] or no branch can be forked.
    async fn fanout_batch_cow(
        &self,
        workspace_id: &str,
        snap: &TypstWorkspaceSnapshot,
        jobs: &[TypstCompileSpec],
    ) -> Result<TypstBatchReport, Error>;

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

/// Shared, `Arc`-able state for [`ChronoVmTypstCompiler`].
#[derive(Debug)]
struct CompilerState {
    engine: ChronoVmEngine,
    workspaces: RwLock<HashMap<String, TypstWorkspace>>,
    snapshots: RwLock<HashMap<String, TypstWorkspaceSnapshot>>,
}

/// Concrete Typst compiler backend backed by ChronoVM.
#[derive(Debug, Clone)]
pub struct ChronoVmTypstCompiler {
    state: Arc<CompilerState>,
}

impl ChronoVmTypstCompiler {
    /// Build from engine.
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self {
            state: Arc::new(CompilerState {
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
    async fn track_workspace(&self, ws: &TypstWorkspace) {
        self.state
            .workspaces
            .write()
            .await
            .insert(ws.workspace_id.clone(), ws.clone());
    }

    /// Retrieve a tracked workspace.
    #[must_use]
    pub async fn get_workspace(&self, workspace_id: &str) -> Option<TypstWorkspace> {
        self.state.workspaces.read().await.get(workspace_id).cloned()
    }

    /// Number of tracked workspaces.
    #[must_use]
    pub async fn tracked_workspace_count(&self) -> usize {
        self.state.workspaces.read().await.len()
    }

    /// Store a snapshot in the domain tracker.
    pub async fn track_snapshot(&self, snap: &TypstWorkspaceSnapshot) {
        self.state
            .snapshots
            .write()
            .await
            .insert(snap.cache_key.clone(), snap.clone());
    }

    /// Retrieve a tracked snapshot by cache key.
    #[must_use]
    pub async fn get_snapshot(&self, cache_key: &str) -> Option<TypstWorkspaceSnapshot> {
        self.state.snapshots.read().await.get(cache_key).cloned()
    }

    /// Number of tracked snapshots.
    #[must_use]
    pub async fn tracked_snapshot_count(&self) -> usize {
        self.state.snapshots.read().await.len()
    }

    /// Look up a tracked workspace or fail with a state error.
    async fn require_workspace(&self, workspace_id: &str) -> Result<TypstWorkspace, Error> {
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
    fn merge_env(env_level: &[(String, String)], job: &TypstCompileSpec) -> Vec<(String, String)> {
        let mut merged = env_level.to_vec();
        merged.extend(job.env.iter().cloned());
        merged
    }

    /// Render and exec a prepared job against a sandbox.
    async fn exec_compile_in_sandbox(
        engine: &ChronoVmEngine,
        sandbox_id: &str,
        workspace_id: &str,
        job: &TypstCompileSpec,
        merged_env: &[(String, String)],
        default_workdir: &str,
    ) -> Result<TypstCompileOutcome, Error> {
        let env_pairs: Vec<(&str, &str)> = merged_env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();

        let typst_cmd = job.rendered_command()?;

        // Default cwd to the workspace workdir when unset.
        let default_cwd = default_workdir.trim();
        let cwd = job
            .cwd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| (!default_cwd.is_empty()).then_some(default_cwd));
        let cwd = cwd.filter(|s| !s.is_empty());
        let prepared = build_env_and_cwd_command(&typst_cmd, cwd, &env_pairs);

        let started = Instant::now();
        let out = engine
            .exec_in(sandbox_id, &prepared, None, job.timeout_secs)
            .await?;
        Ok(TypstCompileOutcome {
            job_id: job.job_id.clone(),
            format: job.format,
            workspace_id: workspace_id.to_string(),
            sandbox_id: sandbox_id.to_string(),
            output_path: job.output_path.clone(),
            exit_code: out.exit_code,
            stdout: out.stdout,
            stderr: out.stderr,
            duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        })
    }
}

#[async_trait]
impl TypstKvmCompiler for ChronoVmTypstCompiler {
    fn compiler_name(&self) -> &'static str {
        "chronovm-typst-compiler"
    }

    async fn provision_workspace(
        &self,
        spec: &TypstWorkspaceSpec,
    ) -> Result<TypstWorkspace, Error> {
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
        let ws = TypstWorkspace {
            workspace_id: spec.workspace_id.clone(),
            sandbox_id,
            template: spec.template.clone(),
            workdir: spec.workdir.clone(),
            vcpus: spec.vcpus,
            mem_mib: spec.mem_mib,
            env_vars: spec.env_vars.clone(),
            font_cache_path: spec.font_cache_path(),
            documents_dir: spec.documents_dir(),
            frozen: false,
        };
        self.track_workspace(&ws).await;
        tracing::info!(
            "provisioned typst workspace {} on {}",
            ws.workspace_id,
            ws.sandbox_id
        );
        Ok(ws)
    }

    async fn sync_document(
        &self,
        workspace_id: &str,
        document_name: &str,
        typst_source: &str,
    ) -> Result<String, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        let name = document_name.trim();
        if name.is_empty() {
            return Err(Error::Invalid(
                "document_name must not be empty".to_string(),
            ));
        }
        if typst_source.trim().is_empty() {
            return Err(Error::Invalid(
                "typst_source must not be empty".to_string(),
            ));
        }
        let ws = self.require_workspace(workspace_id).await?;
        // Ensure the name ends in .typ.
        let filename = if name.ends_with(".typ") {
            name.to_string()
        } else {
            format!("{name}.typ")
        };
        let guest_path = format!("{}/{}", ws.documents_dir, filename);
        self.state
            .engine
            .write_file_bytes(
                &ws.sandbox_id,
                &guest_path,
                typst_source.as_bytes(),
                None,
            )
            .await?;
        tracing::debug!("synced {filename} into workspace {workspace_id}");
        Ok(guest_path)
    }

    async fn read_artifact(&self, workspace_id: &str, guest_path: &str) -> Result<Vec<u8>, Error> {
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

    async fn compile_document(
        &self,
        workspace_id: &str,
        job: &TypstCompileSpec,
    ) -> Result<TypstCompileOutcome, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        job.validate()?;
        let ws = self.require_workspace(workspace_id).await?;

        let merged = Self::merge_env(&ws.env_vars, job);
        Self::exec_compile_in_sandbox(
            &self.state.engine,
            &ws.sandbox_id,
            workspace_id,
            job,
            &merged,
            &ws.workdir,
        )
        .await
    }

    async fn snapshot_font_cache(
        &self,
        workspace_id: &str,
        cache_key: &str,
    ) -> Result<TypstWorkspaceSnapshot, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if cache_key.trim().is_empty() {
            return Err(Error::Invalid("cache_key must not be empty".to_string()));
        }
        // Deterministic snapshot content key: workspace identity + the
        // caller-supplied cache key. Callers with identical inputs dedup on
        // the same key.
        let full_cache_key = format!("typst:{workspace_id}:{cache_key}");
        let sandbox_id = self.resolve_sandbox(workspace_id).await?;
        let checkpoint_id = self.state.engine.checkpoint_sandbox(&sandbox_id).await?;
        let snap = TypstWorkspaceSnapshot::new(workspace_id, checkpoint_id.clone(), full_cache_key);
        snap.validate()?;
        self.track_snapshot(&snap).await;
        tracing::debug!(
            "snapshotted workspace {workspace_id} as {checkpoint_id} (cache_key {})",
            snap.cache_key
        );
        Ok(snap)
    }

    async fn fanout_batch_cow(
        &self,
        workspace_id: &str,
        snap: &TypstWorkspaceSnapshot,
        jobs: &[TypstCompileSpec],
    ) -> Result<TypstBatchReport, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        snap.validate()?;
        if jobs.is_empty() {
            return Err(Error::Invalid(
                "fanout jobs must not be empty".to_string(),
            ));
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
                    self.state.engine.register_sandbox(&branch_id, id.clone()).await;
                    let branch_ws = TypstWorkspace {
                        workspace_id: branch_id.clone(),
                        sandbox_id: id.clone(),
                        template: parent.template.clone(),
                        workdir: parent.workdir.clone(),
                        vcpus: parent.vcpus,
                        mem_mib: parent.mem_mib,
                        env_vars: parent.env_vars.clone(),
                        font_cache_path: parent.font_cache_path.clone(),
                        documents_dir: parent.documents_dir.clone(),
                        frozen: false,
                    };
                    self.track_workspace(&branch_ws).await;

                    let merged = Self::merge_env(&branch_ws.env_vars, job);
                    let job_result = Self::exec_compile_in_sandbox(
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

        let mut report = TypstBatchReport {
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

/// Default Typst compiler workspace workdir inside the microVM.
pub const DEFAULT_TYPST_WORKDIR: &str = "/workspace";