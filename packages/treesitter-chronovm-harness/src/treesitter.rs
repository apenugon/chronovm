//! Tree-sitter grammar harness abstractions and the ChronoVM harness backend.
//!
//! Tree-sitter grammars are untrusted third-party build inputs: every grammar
//! ships a `grammar.js` (plus optional C/C++ `src/scanner.c`, `parser.c`, and
//! corpus files) that is compiled with Node and a C toolchain. This module
//! models a grammar workspace as a hardware-isolated KVM microVM, warm-builds
//! it once, captures a Merkle CoW checkpoint, then fans out parallel
//! `tree-sitter test` / `parse` / `highlight` / `fuzz` corpus sweeps from that
//! checkpoint instead of rebuilding the parser per leg.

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

/// Why a Tree-sitter grammar workspace runs inside a ChronoVM microVM rather
/// than a local shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TreeSitterEnvReason {
    /// Grammar build/corpus shards are speculative and branchable via CoW fanout.
    ParallelCoWFanout,
    /// `grammar.js` is compiled by Node plus a C/C++ scanner toolchain that
    /// needs real Linux syscalls.
    NativeToolchainRequired,
    /// Untrusted third-party grammars and contributor PRs must be isolated.
    UntrustedGrammars,
    /// `tree-sitter fuzz` runs long, memory-hungry corpus sweeps.
    UntrustedFuzzing,
    /// Idle warm grammar workspaces should cost nothing between sweeps.
    IdleCostFreeze,
    /// Explicit operator override.
    ExplicitPolicyOverride,
}

impl TreeSitterEnvReason {
    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ParallelCoWFanout => "parallel_cow_fanout",
            Self::NativeToolchainRequired => "native_toolchain_required",
            Self::UntrustedGrammars => "untrusted_grammars",
            Self::UntrustedFuzzing => "untrusted_fuzzing",
            Self::IdleCostFreeze => "idle_cost_freeze",
            Self::ExplicitPolicyOverride => "explicit_policy_override",
        }
    }
}

/// One `tree-sitter` subcommand executed against a grammar workspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TreeSitterAction {
    /// `tree-sitter generate` — regenerate the parser from `grammar.js`.
    Generate,
    /// `tree-sitter test` — run the corpus/behaviour test suite.
    Test,
    /// `tree-sitter parse` — parse one file and dump its syntax tree.
    Parse,
    /// `tree-sitter highlight` — run the highlighter against a file.
    Highlight,
    /// `tree-sitter fuzz` — fuzz the parser over a corpus directory.
    Fuzz,
}

impl TreeSitterAction {
    /// Coerce into the `tree-sitter` subcommand token.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Generate => "generate",
            Self::Test => "test",
            Self::Parse => "parse",
            Self::Highlight => "highlight",
            Self::Fuzz => "fuzz",
        }
    }

    /// Whether this action needs a generated `src/parser.c` to exist first.
    #[must_use]
    pub const fn requires_generated_parser(self) -> bool {
        match self {
            Self::Generate => false,
            Self::Test | Self::Parse | Self::Highlight | Self::Fuzz => true,
        }
    }

    /// Whether this action is a corpus sweep worth fanning out over CoW
    /// branches (everything except `generate`).
    #[must_use]
    pub const fn is_corpus_sweep(self) -> bool {
        self.requires_generated_parser()
    }
}

/// Conventional guest path for a Tree-sitter artifact, relative to the
/// workspace workdir inside the microVM.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TreeSitterArtifactKind {
    /// Generated parser sources (`src/parser.c`).
    GeneratedParser,
    /// Generated grammar header (`src/grammar.json`).
    GeneratedGrammarJson,
    /// Generated node types (`src/node-types.json`).
    GeneratedNodeTypes,
    /// Compiled parser shared object (`parser`).
    CompiledParserSharedObject,
    /// Fuzz corpus output directory (`corpus`).
    FuzzCorpus,
    /// Syntax tree dump for `tree-sitter parse` (`tree.sx`).
    TreeDump,
}

impl TreeSitterArtifactKind {
    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::GeneratedParser => "generated_parser",
            Self::GeneratedGrammarJson => "generated_grammar_json",
            Self::GeneratedNodeTypes => "generated_node_types",
            Self::CompiledParserSharedObject => "compiled_parser_shared_object",
            Self::FuzzCorpus => "fuzz_corpus",
            Self::TreeDump => "tree_dump",
        }
    }

    /// Conventional artifact path for this kind under `workdir`.
    #[must_use]
    pub fn artifact_path(self, workdir: &str) -> String {
        let dir = workdir.trim_end_matches('/');
        let tail = match self {
            Self::GeneratedParser => "src/parser.c",
            Self::GeneratedGrammarJson => "src/grammar.json",
            Self::GeneratedNodeTypes => "src/node-types.json",
            Self::CompiledParserSharedObject => "parser",
            Self::FuzzCorpus => "corpus",
            Self::TreeDump => "tree.sx",
        };
        format!("{dir}/{tail}")
    }
}

/// Specification of a Tree-sitter grammar workspace microVM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TreeSitterWorkspaceSpec {
    /// Logical workspace id (harness-side handle).
    pub workspace_id: String,
    /// Grammar name (the upstream grammar crate/registry name).
    pub grammar_name: String,
    /// Absolute working directory inside the microVM (the grammar root).
    pub workdir: String,
    /// Sandbox template id.
    pub template: String,
    /// vCPU count.
    pub vcpus: u32,
    /// Memory (MiB).
    pub mem_mib: u32,
    /// POSIX environment variables applied to every `tree-sitter` invocation.
    pub env_vars: Vec<(String, String)>,
}

impl TreeSitterWorkspaceSpec {
    /// Build a spec with defaults from a workspace id and grammar name.
    #[must_use]
    pub fn new(
        workspace_id: impl Into<String>,
        grammar_name: impl Into<String>,
    ) -> Self {
        Self {
            workspace_id: workspace_id.into(),
            grammar_name: grammar_name.into(),
            workdir: DEFAULT_TREE_SITTER_WORKDIR.to_string(),
            template: DEFAULT_TEMPLATE.to_string(),
            vcpus: DEFAULT_VCPUS,
            mem_mib: DEFAULT_MEM_MIB,
            env_vars: Vec::new(),
        }
    }

    /// Build a spec with an explicit workdir (the grammar root).
    #[must_use]
    pub fn at(
        workspace_id: impl Into<String>,
        grammar_name: impl Into<String>,
        workdir: impl Into<String>,
    ) -> Self {
        Self::new(workspace_id, grammar_name).with_workdir(workdir)
    }

    /// Override the absolute grammar root inside the microVM.
    #[must_use]
    pub fn with_workdir(mut self, workdir: impl Into<String>) -> Self {
        self.workdir = workdir.into();
        self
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
        if self.grammar_name.trim().is_empty() {
            return Err(Error::Invalid("grammar_name must not be empty".to_string()));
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

    /// Guest path of the synced `grammar.js` inside the microVM.
    #[must_use]
    pub fn grammar_js_path(&self) -> String {
        let dir = self.workdir.trim_end_matches('/');
        format!("{dir}/grammar.js")
    }

    /// Guest path of the synced `tree-sitter.json` config inside the microVM.
    #[must_use]
    pub fn tree_sitter_json_path(&self) -> String {
        let dir = self.workdir.trim_end_matches('/');
        format!("{dir}/tree-sitter.json")
    }
}

/// Clamp a mem_mib value to a sane positive range.
fn mib_sanitize(mem_mib: u32) -> u32 {
    if mem_mib == 0 { 1 } else { mem_mib }
}

/// One Tree-sitter job executed inside a grammar workspace: a
/// `tree-sitter generate`, `test`, `parse`, `highlight`, or `fuzz` leg.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TreeSitterJobSpec {
    /// Stable job id (used to correlate fanout branches).
    pub job_id: String,
    /// Which `tree-sitter` subcommand the job runs.
    pub action: TreeSitterAction,
    /// Runner command invoked inside the microVM (typically `tree-sitter`).
    pub runner_cmd: String,
    /// Optional test filter (`--filter`) or test-name selector.
    pub filter: Option<String>,
    /// Target files/directories (corpus dirs for `test`/`fuzz`, files for
    /// `parse`/`highlight`).
    pub target_paths: Vec<String>,
    /// Optional generated-ABI version gate (`--abi`).
    pub abi_version: Option<u32>,
    /// Emit statistics only (`--stat`, `--quiet` style runs).
    pub stat_only: bool,
    /// Optional working directory (defaults to the workspace workdir).
    pub cwd: Option<String>,
    /// POSIX environment variables for this invocation only.
    pub env: Vec<(String, String)>,
    /// Optional wall-clock timeout in seconds.
    pub timeout_secs: Option<u64>,
}

impl TreeSitterJobSpec {
    /// Build a minimal job spec for one action.
    #[must_use]
    pub fn new(job_id: impl Into<String>, action: TreeSitterAction) -> Self {
        Self {
            job_id: job_id.into(),
            action,
            runner_cmd: DEFAULT_TREE_SITTER_BIN.to_string(),
            filter: None,
            target_paths: Vec::new(),
            abi_version: None,
            stat_only: false,
            cwd: None,
            env: Vec::new(),
            timeout_secs: None,
        }
    }

    /// Build a job spec with an explicit runner command.
    #[must_use]
    pub fn with_runner(mut self, runner_cmd: impl Into<String>) -> Self {
        self.runner_cmd = runner_cmd.into();
        self
    }

    /// Attach a test filter.
    #[must_use]
    pub fn with_filter(mut self, filter: impl Into<String>) -> Self {
        self.filter = Some(filter.into());
        self
    }

    /// Attach target files/directories.
    #[must_use]
    pub fn with_targets<I, S>(mut self, targets: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.target_paths = targets.into_iter().map(Into::into).collect();
        self
    }

    /// Attach one target file/directory.
    #[must_use]
    pub fn with_target(mut self, target: impl Into<String>) -> Self {
        self.target_paths.push(target.into());
        self
    }

    /// Attach a generated-ABI version gate.
    #[must_use]
    pub fn with_abi(mut self, abi_version: u32) -> Self {
        self.abi_version = Some(abi_version);
        self
    }

    /// Toggle statistics-only output.
    #[must_use]
    pub fn with_stat_only(mut self, stat_only: bool) -> Self {
        self.stat_only = stat_only;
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
        if let Some(filter) = self.filter.as_deref() {
            if filter.trim().is_empty() {
                return Err(Error::Invalid("filter must not be blank".to_string()));
            }
        }
        for target in &self.target_paths {
            if target.trim().is_empty() {
                return Err(Error::Invalid("target paths must not be blank".to_string()));
            }
        }
        if self.abi_version == Some(0) {
            return Err(Error::Invalid("abi_version must be > 0".to_string()));
        }
        if let Some(cwd) = self.cwd.as_deref() {
            if !cwd.trim().is_empty() && !cwd.trim().starts_with('/') {
                return Err(Error::Invalid("cwd must be an absolute path".to_string()));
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

    /// Render the `tree-sitter <action>` CLI invocation with safe POSIX quoting.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when the runner command is blank.
    pub fn rendered_command(&self) -> Result<String, Error> {
        build_treesitter_command(self)
    }
}

/// Render the `tree-sitter <action> …` CLI invocation from a job spec with
/// safe POSIX quoting.
///
/// The rendered command is
/// `<runner_cmd> <action> [--abi N] [--stat] [--filter F] [target …]`.
/// Every token that can contain spaces or quotes is POSIX-quoted so spaces,
/// quotes, and `$` pass through literally.
///
/// # Errors
/// Returns [`Error::Invalid`] when `spec.runner_cmd` is blank.
#[must_use = "the rendered command should be executed or inspected"]
pub fn build_treesitter_command(spec: &TreeSitterJobSpec) -> Result<String, Error> {
    let runner = spec.runner_cmd.trim();
    if runner.is_empty() {
        return Err(Error::Invalid(
            "tree-sitter job requires a non-empty runner command".to_string(),
        ));
    }
    let mut parts: Vec<String> = vec![shell_quote(runner), spec.action.as_str().to_string()];
    if let Some(abi) = spec.abi_version {
        parts.push("--abi".to_string());
        parts.push(abi.to_string());
    }
    if spec.stat_only {
        parts.push("--stat".to_string());
    }
    if let Some(filter) = spec.filter.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        parts.push("--filter".to_string());
        parts.push(shell_quote(filter));
    }
    for target in &spec.target_paths {
        let trimmed = target.trim();
        if trimmed.is_empty() {
            continue;
        }
        parts.push(shell_quote(trimmed));
    }
    Ok(parts.join(" "))
}

/// Result of one Tree-sitter job execution.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TreeSitterJobOutcome {
    /// Job id this outcome belongs to.
    pub job_id: String,
    /// Action the job ran.
    pub action: TreeSitterAction,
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

impl TreeSitterJobOutcome {
    /// True when the job exited successfully.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

/// Aggregated report of an N-way parallel CoW corpus-sweep fanout.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TreeSitterFanoutReport {
    /// Merkle CoW checkpoint id every branch was forked from.
    pub checkpoint_id: String,
    /// Per-branch job outcomes (sorted by branch order).
    pub outcomes: Vec<TreeSitterJobOutcome>,
    /// Count of jobs with exit code 0.
    pub passed: usize,
    /// Count of jobs with non-zero exit code.
    pub failed: usize,
}

impl TreeSitterFanoutReport {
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

/// Handle for one open Tree-sitter grammar workspace.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TreeSitterWorkspace {
    /// Logical workspace id.
    pub workspace_id: String,
    /// Grammar name this workspace builds.
    pub grammar_name: String,
    /// Concrete ChronoVM sandbox id.
    pub sandbox_id: String,
    /// Template the workspace was created from.
    pub template: String,
    /// Working directory inside the microVM (the grammar root).
    pub workdir: String,
    /// vCPU count the workspace was created with.
    pub vcpus: u32,
    /// Memory (MiB) the workspace was created with.
    pub mem_mib: u32,
    /// POSIX environment variables from the spec, applied to every job.
    pub env_vars: Vec<(String, String)>,
    /// Guest path of the synced `grammar.js`.
    pub grammar_js_path: String,
    /// Guest path of the synced `tree-sitter.json`.
    pub tree_sitter_json_path: String,
    /// Whether the workspace is currently frozen at `$0/hr`.
    pub frozen: bool,
}

impl TreeSitterWorkspace {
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

/// A Merkle CoW snapshot of a warm Tree-sitter grammar build workspace.
///
/// `cache_key` is a deterministic content key that lets orchestrators
/// deduplicate identical snapshots and hit warm CoW forks.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TreeSitterWorkspaceSnapshot {
    /// Logical workspace id the snapshot was captured from.
    pub workspace_id: String,
    /// ChronoVM Merkle CoW checkpoint id.
    pub checkpoint_id: String,
    /// Deterministic content/cache key for deduplication.
    pub cache_key: String,
}

impl TreeSitterWorkspaceSnapshot {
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

/// The Tree-sitter grammar harness backend.
#[async_trait]
pub trait TreeSitterKvmHarness: Send + Sync {
    /// Stable identifier for this harness implementation.
    fn harness_name(&self) -> &'static str;

    /// Provision an isolated KVM microVM workspace for Tree-sitter grammar builds.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn provision_workspace(
        &self,
        spec: &TreeSitterWorkspaceSpec,
    ) -> Result<TreeSitterWorkspace, Error>;

    /// Sync raw `grammar.js` into the workspace at the spec's conventional path.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn sync_grammar_file(
        &self,
        workspace_id: &str,
        grammar_js: &str,
    ) -> Result<(), Error>;

    /// Read a workspace file back out (base64 transport).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn read_workspace_file(
        &self,
        workspace_id: &str,
        guest_path: &str,
    ) -> Result<Vec<u8>, Error>;

    /// Run one Tree-sitter job honoring cwd and POSIX `export` env.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn run_job(
        &self,
        workspace_id: &str,
        job: &TreeSitterJobSpec,
    ) -> Result<TreeSitterJobOutcome, Error>;

    /// Snapshot the warm grammar build workspace (Merkle CoW checkpoint) so the
    /// generated parser is reused by every corpus sweep branch.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn snapshot_grammar_workspace(
        &self,
        workspace_id: &str,
        cache_key: &str,
    ) -> Result<TreeSitterWorkspaceSnapshot, Error>;

    /// Fan out N-way parallel CoW corpus sweeps from a checkpoint using isolated
    /// engine clones, registering each branch on the parent engine AND the
    /// parent domain tracker map.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when the fanout width exceeds
    /// [`MAX_FANOUT_WIDTH`] or no branch can be forked.
    async fn fanout_corpus_cow(
        &self,
        workspace_id: &str,
        snap: &TreeSitterWorkspaceSnapshot,
        jobs: &[TreeSitterJobSpec],
    ) -> Result<TreeSitterFanoutReport, Error>;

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

/// Shared, `Arc`-able state for [`ChronoVmTreeSitterHarness`].
#[derive(Debug)]
struct HarnessState {
    engine: ChronoVmEngine,
    workspaces: RwLock<HashMap<String, TreeSitterWorkspace>>,
    snapshots: RwLock<HashMap<String, TreeSitterWorkspaceSnapshot>>,
}

/// Concrete Tree-sitter grammar harness backed by ChronoVM.
#[derive(Debug, Clone)]
pub struct ChronoVmTreeSitterHarness {
    state: Arc<HarnessState>,
}

impl ChronoVmTreeSitterHarness {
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
    async fn track_workspace(&self, ws: &TreeSitterWorkspace) {
        self.state
            .workspaces
            .write()
            .await
            .insert(ws.workspace_id.clone(), ws.clone());
    }

    /// Retrieve a tracked workspace.
    #[must_use]
    pub async fn get_workspace(&self, workspace_id: &str) -> Option<TreeSitterWorkspace> {
        self.state.workspaces.read().await.get(workspace_id).cloned()
    }

    /// Number of tracked workspaces.
    #[must_use]
    pub async fn tracked_workspace_count(&self) -> usize {
        self.state.workspaces.read().await.len()
    }

    /// Store a snapshot in the domain tracker.
    pub async fn track_snapshot(&self, snap: &TreeSitterWorkspaceSnapshot) {
        self.state
            .snapshots
            .write()
            .await
            .insert(snap.cache_key.clone(), snap.clone());
    }

    /// Retrieve a tracked snapshot by cache key.
    #[must_use]
    pub async fn get_snapshot(&self, cache_key: &str) -> Option<TreeSitterWorkspaceSnapshot> {
        self.state.snapshots.read().await.get(cache_key).cloned()
    }

    /// Number of tracked snapshots.
    #[must_use]
    pub async fn tracked_snapshot_count(&self) -> usize {
        self.state.snapshots.read().await.len()
    }

    /// Look up a tracked workspace or fail with a state error.
    async fn require_workspace(&self, workspace_id: &str) -> Result<TreeSitterWorkspace, Error> {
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
    fn merge_env(env_level: &[(String, String)], job: &TreeSitterJobSpec) -> Vec<(String, String)> {
        let mut merged = env_level.to_vec();
        merged.extend(job.env.iter().cloned());
        merged
    }

    /// Render and exec a prepared job against a sandbox.
    async fn exec_job_in_sandbox(
        engine: &ChronoVmEngine,
        sandbox_id: &str,
        workspace_id: &str,
        job: &TreeSitterJobSpec,
        merged_env: &[(String, String)],
        default_workdir: &str,
    ) -> Result<TreeSitterJobOutcome, Error> {
        let env_pairs: Vec<(&str, &str)> = merged_env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();

        let ts_cmd = job.rendered_command()?;

        // Default cwd to the workspace workdir when unset.
        let default_cwd = default_workdir.trim();
        let cwd = job
            .cwd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| (!default_cwd.is_empty()).then_some(default_cwd));
        let cwd = cwd.filter(|s| !s.is_empty());
        let prepared = build_env_and_cwd_command(&ts_cmd, cwd, &env_pairs);

        let started = Instant::now();
        let out = engine
            .exec_in(sandbox_id, &prepared, None, job.timeout_secs)
            .await?;
        Ok(TreeSitterJobOutcome {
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
impl TreeSitterKvmHarness for ChronoVmTreeSitterHarness {
    fn harness_name(&self) -> &'static str {
        "chronovm-treesitter-harness"
    }

    async fn provision_workspace(
        &self,
        spec: &TreeSitterWorkspaceSpec,
    ) -> Result<TreeSitterWorkspace, Error> {
        spec.validate()?;
        let sandbox_id = self
            .state
            .engine
            .create_registered_sandbox(&spec.workspace_id, &spec.template, spec.vcpus, spec.mem_mib)
            .await?;
        let ws = TreeSitterWorkspace {
            workspace_id: spec.workspace_id.clone(),
            grammar_name: spec.grammar_name.clone(),
            sandbox_id,
            template: spec.template.clone(),
            workdir: spec.workdir.clone(),
            vcpus: spec.vcpus,
            mem_mib: spec.mem_mib,
            env_vars: spec.env_vars.clone(),
            grammar_js_path: spec.grammar_js_path(),
            tree_sitter_json_path: spec.tree_sitter_json_path(),
            frozen: false,
        };
        self.track_workspace(&ws).await;
        tracing::info!(
            "provisioned treesitter workspace {} (grammar {}) on {}",
            ws.workspace_id,
            ws.grammar_name,
            ws.sandbox_id
        );
        Ok(ws)
    }

    async fn sync_grammar_file(&self, workspace_id: &str, grammar_js: &str) -> Result<(), Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if grammar_js.trim().is_empty() {
            return Err(Error::Invalid(
                "grammar.js content must not be empty".to_string(),
            ));
        }
        let ws = self.require_workspace(workspace_id).await?;
        self.state
            .engine
            .write_file_bytes(
                &ws.sandbox_id,
                &ws.grammar_js_path,
                grammar_js.as_bytes(),
                None,
            )
            .await?;
        tracing::debug!("synced grammar.js into workspace {workspace_id}");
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
        job: &TreeSitterJobSpec,
    ) -> Result<TreeSitterJobOutcome, Error> {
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

    async fn snapshot_grammar_workspace(
        &self,
        workspace_id: &str,
        cache_key: &str,
    ) -> Result<TreeSitterWorkspaceSnapshot, Error> {
        if workspace_id.trim().is_empty() {
            return Err(Error::Invalid("workspace_id must not be empty".to_string()));
        }
        if cache_key.trim().is_empty() {
            return Err(Error::Invalid("cache_key must not be empty".to_string()));
        }
        // Deterministic snapshot content key: grammar identity + workspace
        // identity + the caller-supplied cache key. Callers with identical
        // inputs dedup on the same key and reuse a warm CoW fork.
        let grammar_name = self
            .get_workspace(workspace_id)
            .await
            .map(|ws| ws.grammar_name)
            .unwrap_or_default();
        let full_cache_key = format!("treesitter:{grammar_name}:{workspace_id}:{cache_key}");
        let sandbox_id = self.resolve_sandbox(workspace_id).await?;
        let checkpoint_id = self.state.engine.checkpoint_sandbox(&sandbox_id).await?;
        let snap =
            TreeSitterWorkspaceSnapshot::new(workspace_id, checkpoint_id.clone(), full_cache_key);
        snap.validate()?;
        self.track_snapshot(&snap).await;
        tracing::debug!(
            "snapshotted workspace {workspace_id} as {checkpoint_id} (cache_key {})",
            snap.cache_key
        );
        Ok(snap)
    }

    async fn fanout_corpus_cow(
        &self,
        workspace_id: &str,
        snap: &TreeSitterWorkspaceSnapshot,
        jobs: &[TreeSitterJobSpec],
    ) -> Result<TreeSitterFanoutReport, Error> {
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
                    let branch_ws = TreeSitterWorkspace {
                        workspace_id: branch_id.clone(),
                        grammar_name: parent.grammar_name.clone(),
                        sandbox_id: id.clone(),
                        template: parent.template.clone(),
                        workdir: parent.workdir.clone(),
                        vcpus: parent.vcpus,
                        mem_mib: parent.mem_mib,
                        env_vars: parent.env_vars.clone(),
                        grammar_js_path: parent.grammar_js_path.clone(),
                        tree_sitter_json_path: parent.tree_sitter_json_path.clone(),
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

        let mut report = TreeSitterFanoutReport {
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
/// payloads (path + bytes). Handy for CoW dedup: identical grammar sources
/// produce the same key and can reuse a warm snapshot.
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

/// Default Tree-sitter grammar workspace workdir inside the microVM.
pub const DEFAULT_TREE_SITTER_WORKDIR: &str = "/workspace";

/// Default `tree-sitter` CLI path inside the grammar microVM.
pub const DEFAULT_TREE_SITTER_BIN: &str = "tree-sitter";