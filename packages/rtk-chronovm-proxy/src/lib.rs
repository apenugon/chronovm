//! RTK token-saving remote KVM execution proxy and compaction utilities.
//!
//! ```no_run
//! use rtk_chronovm_proxy::{
//!     ChronoVmRtkProxy, CompactionProfile, RtkCommandSpec, RtkProxyBackend, RtkSessionSpec,
//! };
//!
//! # async fn example() -> Result<(), rtk_chronovm_proxy::Error> {
//! let proxy = ChronoVmRtkProxy::from_api_key("cvm_trk_example")?;
//! let _session = proxy.open_session(&RtkSessionSpec::new("dev-1", "/workspace")).await?;
//! let res = proxy
//!     .run_compacted(
//!         "dev-1",
//!         &RtkCommandSpec::new("cargo test").with_profile(CompactionProfile::TestSummary),
//!     )
//!     .await?;
//! println!("saved {:.1}% ({} bytes)", res.stats.savings_pct, res.stats.compacted_bytes);
//! proxy.close_all().await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;

pub use client::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export, build_mkdir_script,
    build_read_file_script, build_wrapped_command, build_write_file_script, decode_base64_lenient,
    encode_base64, extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error,
    map_transport_error, shell_quote, ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse,
    DaemonCreate, DaemonExec, ExecOutcome, ExecRequestPayload, ExecResponse, API_KEY_ENV,
    BASE_URL_ENV, CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE,
    DEFAULT_VCPUS, DEFAULT_WORKSPACE_DIR, EXIT_SENTINEL_PREFIX, UNKNOWN_EXIT_CODE,
    WORKSPACE_DIR_ENV,
};

pub use engine::ChronoVmEngine;

pub use error::{Error, ErrorKind};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;


/// Compaction profile for token-saving output transformation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompactionProfile {
    /// Default balanced compaction.
    Default,
    /// Aggressive truncation and deduplication.
    Aggressive,
    /// Test output summarization.
    TestSummary,
    /// Raw passthrough with only ANSI stripping.
    Raw,
}

impl CompactionProfile {
    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Aggressive => "aggressive",
            Self::TestSummary => "test_summary",
            Self::Raw => "raw",
        }
    }
}

/// Token savings statistics from compaction.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TokenSavingsStats {
    /// Raw input bytes.
    pub raw_bytes: usize,
    /// Compacted output bytes.
    pub compacted_bytes: usize,
    /// Estimated tokens saved (assuming ~4 bytes/token).
    pub estimated_tokens_saved: usize,
    /// Percentage savings (0-100).
    pub savings_pct: f64,
}

impl TokenSavingsStats {
    /// Build stats from raw and compacted bytes.
    #[must_use]
    pub fn new(raw_bytes: usize, compacted_bytes: usize) -> Self {
        let bytes_saved = raw_bytes.saturating_sub(compacted_bytes);
        let estimated_tokens_saved = bytes_saved / 4;
        let savings_pct = if raw_bytes > 0 {
            (bytes_saved as f64 / raw_bytes as f64) * 100.0
        } else {
            0.0
        };
        Self {
            raw_bytes,
            compacted_bytes,
            estimated_tokens_saved,
            savings_pct,
        }
    }
}

/// Strip ANSI escape sequences from output.
#[must_use]
pub fn strip_ansi(raw: &str) -> String {
    let mut result = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            // ANSI escape sequence detected
            if let Some(&next) = chars.peek() {
                if next == '[' {
                    chars.next(); // consume '['
                    // Skip until we hit a letter (command terminator)
                    while let Some(&c) = chars.peek() {
                        chars.next();
                        if c.is_ascii_alphabetic() {
                            break;
                        }
                    }
                } else {
                    // Other escape sequence (e.g., ESC followed by another char)
                    chars.next();
                }
            }
        } else {
            result.push(ch);
        }
    }
    result
}

/// Compact command output according to profile.
///
/// Returns `(compacted_output, stats)`.
#[must_use]
pub fn compact_output(raw: &str, profile: CompactionProfile) -> (String, TokenSavingsStats) {
    let raw_bytes = raw.len();

    // Start with ANSI stripping
    let stripped = strip_ansi(raw);

    let compacted = match profile {
        CompactionProfile::Raw => stripped,
        CompactionProfile::Default => {
            // Collapse consecutive blank lines to single blank
            let mut result = String::with_capacity(stripped.len());
            let mut prev_blank = false;
            for line in stripped.lines() {
                let is_blank = line.trim().is_empty();
                if !(is_blank && prev_blank) {
                    result.push_str(line);
                    result.push('\n');
                }
                prev_blank = is_blank;
            }
            result
        }
        CompactionProfile::Aggressive => {
            // Remove all blank lines and collapse duplicates
            let mut lines: Vec<&str> = stripped.lines().collect();
            lines.retain(|line| !line.trim().is_empty());

            let mut deduped: Vec<String> = Vec::with_capacity(lines.len());
            for line in &lines {
                let is_dup = deduped.iter().rev().take(3).any(|prev| prev == line);
                if !is_dup {
                    deduped.push(line.to_string());
                }
            }
            deduped.join("\n") + if deduped.is_empty() { "" } else { "\n" }
        }
        CompactionProfile::TestSummary => {
            // Keep summary lines (PASS/FAIL/ok/error) and truncate repetitive progress
            let lines: Vec<&str> = stripped.lines().collect();
            let mut summary: Vec<String> = Vec::new();
            let keep_last_progress = 5;

            // Collect last N progress lines
            let mut progress_tail: Vec<String> = Vec::new();
            for line in lines.iter().rev().take(keep_last_progress) {
                if line.contains("...") || line.contains("running") || line.contains("progress") {
                    progress_tail.push(line.to_string());
                }
            }
            progress_tail.reverse();

            for line in &lines {
                if line.contains("PASS") || line.contains("FAIL") || line.contains("ok") || line.contains("error") {
                    summary.push(line.to_string());
                }
            }
            summary.extend(progress_tail);
            summary.join("\n") + if summary.is_empty() { "" } else { "\n" }
        }
    };

    let compacted_bytes = compacted.len();
    let stats = TokenSavingsStats::new(raw_bytes, compacted_bytes);

    (compacted, stats)
}

/// Specification for one RTK proxy command.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RtkCommandSpec {
    /// Shell command to run.
    pub command: String,
    /// Optional working directory.
    pub cwd: Option<String>,
    /// POSIX environment variables for this command only.
    pub env: Vec<(String, String)>,
    /// Optional wall-clock timeout in seconds.
    pub timeout_secs: Option<u64>,
    /// Compaction profile for stdout.
    pub profile: CompactionProfile,
}

impl RtkCommandSpec {
    /// Build a minimal command spec.
    #[must_use]
    pub fn new(command: impl Into<String>) -> Self {
        Self {
            command: command.into(),
            cwd: None,
            env: Vec::new(),
            timeout_secs: None,
            profile: CompactionProfile::Default,
        }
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

    /// Attach a compaction profile.
    #[must_use]
    pub fn with_profile(mut self, profile: CompactionProfile) -> Self {
        self.profile = profile;
        self
    }

    /// Validate spec fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.command.trim().is_empty() {
            return Err(Error::Invalid("command must not be empty".to_string()));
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

    /// Render the POSIX shell line: `cd <cwd> && export ... && <command>`.
    #[must_use]
    pub fn rendered_command(&self) -> String {
        let env_pairs: Vec<(&str, &str)> = self
            .env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        build_env_and_cwd_command(&self.command, self.cwd.as_deref(), &env_pairs)
    }
}

/// Result of one RTK proxy command execution.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RtkExecResult {
    /// Logical session id.
    pub session_id: String,
    /// Concrete sandbox id.
    pub sandbox_id: String,
    /// Process exit code.
    pub exit_code: i32,
    /// Raw stdout before compaction.
    pub raw_stdout: String,
    /// Compacted stdout.
    pub compacted_stdout: String,
    /// Raw stderr.
    pub stderr: String,
    /// Token savings statistics.
    pub stats: TokenSavingsStats,
}

impl RtkExecResult {
    /// True when the command exited successfully.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

/// Specification for one parallel CoW fork branch.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RtkForkSpec {
    /// Merkle CoW checkpoint id to branch from.
    pub ckpt_id: String,
    /// Logical names for the forked branches.
    pub branch_ids: Vec<String>,
    /// vCPUs per branch.
    pub vcpus: u32,
    /// Memory (MiB) per branch.
    pub mem_mib: u32,
}

impl RtkForkSpec {
    /// Build a fork spec with default sizing.
    #[must_use]
    pub fn new(ckpt_id: impl Into<String>, branch_ids: Vec<String>) -> Self {
        Self {
            ckpt_id: ckpt_id.into(),
            branch_ids,
            vcpus: DEFAULT_VCPUS,
            mem_mib: DEFAULT_MEM_MIB,
        }
    }

    /// Validate fork fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.ckpt_id.trim().is_empty() {
            return Err(Error::Invalid("checkpoint id must not be empty".to_string()));
        }
        if self.branch_ids.is_empty() {
            return Err(Error::Invalid("branch_ids must not be empty".to_string()));
        }
        for id in &self.branch_ids {
            if id.trim().is_empty() {
                return Err(Error::Invalid("branch ids must not be empty".to_string()));
            }
        }
        if self.vcpus == 0 {
            return Err(Error::Invalid("vcpus must be > 0".to_string()));
        }
        if self.mem_mib == 0 {
            return Err(Error::Invalid("mem_mib must be > 0".to_string()));
        }
        Ok(())
    }
}

/// Outcome of forking one parallel CoW branch.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RtkForkOutcome {
    /// Logical branch id.
    pub branch_id: String,
    /// Concrete sandbox id of the forked microVM.
    pub sandbox_id: String,
    /// Source checkpoint id.
    pub ckpt_id: String,
    /// Session this branch was forked from.
    pub session_id: String,
}

/// The RTK token-saving proxy backend.
#[async_trait]
pub trait RtkProxyBackend: Send + Sync {
    /// Stable identifier for this backend implementation.
    fn backend_name(&self) -> &'static str;

    /// Open an isolated KVM microVM session.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn open_session(&self, spec: &RtkSessionSpec) -> Result<RtkSession, Error>;

    /// Upload a file into the session microVM (base64 transport).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn upload_file(
        &self,
        session_id: &str,
        guest_path: &str,
        bytes: &[u8],
    ) -> Result<(), Error>;

    /// Download a file from the session microVM (base64 transport).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn download_file(&self, session_id: &str, guest_path: &str) -> Result<Vec<u8>, Error>;

    /// Run one command with token-saving compaction.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn run_compacted(
        &self,
        session_id: &str,
        cmd: &RtkCommandSpec,
    ) -> Result<RtkExecResult, Error>;

    /// Snapshot the session (Merkle CoW) and return the checkpoint id.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn snapshot_session(&self, session_id: &str) -> Result<String, Error>;

    /// Fork N parallel CoW branches from a checkpoint using isolated engine
    /// clones, registering each branch on the parent engine and parent tracker.
    ///
    /// # Errors
    /// Propagates provider errors when no fork succeeds.
    async fn fork_parallel_sessions(
        &self,
        session_id: &str,
        spec: &RtkForkSpec,
    ) -> Result<Vec<RtkForkOutcome>, Error>;

    /// Freeze an idle session at `$0/hr`.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn sleep_session(&self, session_id: &str) -> Result<(), Error>;

    /// Resume a frozen session.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn wake_session(&self, session_id: &str) -> Result<(), Error>;

    /// Close a session idempotently.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn close_session(&self, session_id: &str) -> Result<(), Error>;

    /// Close all tracked sessions; returns the first error, if any.
    ///
    /// # Errors
    /// Returns the first close error encountered.
    async fn close_all(&self) -> Result<(), Error>;
}

/// Specification of an RTK proxy session.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RtkSessionSpec {
    /// Logical session id (proxy-side handle).
    pub session_id: String,
    /// Absolute project root inside the microVM.
    pub project_root: String,
    /// Sandbox template id.
    pub template: String,
    /// vCPU count.
    pub vcpus: u32,
    /// Memory (MiB).
    pub mem_mib: u32,
    /// POSIX environment variables applied to commands.
    pub env: Vec<(String, String)>,
}

impl RtkSessionSpec {
    /// Build a spec with defaults.
    #[must_use]
    pub fn new(session_id: impl Into<String>, project_root: impl Into<String>) -> Self {
        Self {
            session_id: session_id.into(),
            project_root: project_root.into(),
            template: DEFAULT_TEMPLATE.to_string(),
            vcpus: DEFAULT_VCPUS,
            mem_mib: DEFAULT_MEM_MIB,
            env: Vec::new(),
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
        self.env.push((key.into(), value.into()));
        self
    }

    /// Validate spec fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.session_id.trim().is_empty() {
            return Err(Error::Invalid("session_id must not be empty".to_string()));
        }
        if !self.project_root.trim().starts_with('/') {
            return Err(Error::Invalid(
                "project_root must be an absolute path".to_string(),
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
        for (k, _) in &self.env {
            if k.trim().is_empty() {
                return Err(Error::Invalid("env keys must not be empty".to_string()));
            }
        }
        Ok(())
    }
}

/// Handle for one open RTK session.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RtkSession {
    /// Logical session id.
    pub session_id: String,
    /// Concrete ChronoVM sandbox id.
    pub sandbox_id: String,
    /// Template the session was created from.
    pub template: String,
    /// Project root inside the microVM.
    pub project_root: String,
    /// POSIX environment variables from the spec.
    pub env: Vec<(String, String)>,
    /// Whether the session is currently frozen at `$0/hr`.
    pub frozen: bool,
}

impl RtkSession {
    /// True when the session is live and ready for exec or snapshot.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        !self.frozen
    }

    /// Session-level env pairs borrowed for shell rendering.
    #[must_use]
    pub fn env_pairs(&self) -> Vec<(&str, &str)> {
        self.env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect()
    }
}

/// Shared, `Arc`-able state for [`ChronoVmRtkProxy`].
#[derive(Debug)]
struct ProxyState {
    engine: ChronoVmEngine,
    sessions: RwLock<HashMap<String, RtkSession>>,
}

/// Concrete RTK token-saving proxy backend backed by ChronoVM.
#[derive(Debug, Clone)]
pub struct ChronoVmRtkProxy {
    state: Arc<ProxyState>,
}

impl ChronoVmRtkProxy {
    /// Build from engine.
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self {
            state: Arc::new(ProxyState {
                engine,
                sessions: RwLock::new(HashMap::new()),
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

    /// Track a session.
    async fn track_session(&self, session: &RtkSession) {
        self.state
            .sessions
            .write()
            .await
            .insert(session.session_id.clone(), session.clone());
    }

    /// Retrieve a tracked session.
    #[must_use]
    pub async fn get_session(&self, session_id: &str) -> Option<RtkSession> {
        self.state.sessions.read().await.get(session_id).cloned()
    }

    /// Number of tracked sessions.
    #[must_use]
    pub async fn tracked_session_count(&self) -> usize {
        self.state.sessions.read().await.len()
    }

    /// Look up a tracked session or fail with a state error.
    async fn require_session(&self, session_id: &str) -> Result<RtkSession, Error> {
        self.get_session(session_id).await.ok_or_else(|| {
            Error::State(format!(
                "unknown session {} (open it with open_session first)",
                session_id
            ))
        })
    }

    /// Mutate a tracked session's frozen flag.
    async fn set_frozen(&self, session_id: &str, frozen: bool) {
        if let Some(session) = self.state.sessions.write().await.get_mut(session_id) {
            session.frozen = frozen;
        }
    }

    /// Resolve the sandbox id backing a session or logical name.
    async fn resolve_sandbox(&self, session_id: &str) -> Result<String, Error> {
        let session = self.get_session(session_id).await;
        match session {
            Some(session) => Ok(session.sandbox_id),
            None => {
                let resolved = self.state.engine.resolve_sandbox_id(session_id).await;
                if resolved == session_id {
                    Err(Error::State(format!(
                        "unknown session {} (open it with open_session first)",
                        session_id
                    )))
                } else {
                    Ok(resolved)
                }
            }
        }
    }
}

#[async_trait]
impl RtkProxyBackend for ChronoVmRtkProxy {
    fn backend_name(&self) -> &'static str {
        "chronovm-rtk-proxy"
    }

    async fn open_session(&self, spec: &RtkSessionSpec) -> Result<RtkSession, Error> {
        spec.validate()?;
        let sandbox_id = self
            .state
            .engine
            .create_registered_sandbox(
                &spec.session_id,
                &spec.template,
                spec.vcpus,
                spec.mem_mib,
            )
            .await?;
        self.state
            .engine
            .exec_in(
                &sandbox_id,
                &crate::client::build_mkdir_script(&spec.project_root),
                None,
                None,
            )
            .await?;
        let session = RtkSession {
            session_id: spec.session_id.clone(),
            sandbox_id,
            template: spec.template.clone(),
            project_root: spec.project_root.clone(),
            env: spec.env.clone(),
            frozen: false,
        };
        self.track_session(&session).await;
        tracing::info!(
            "opened RTK session {} on {}",
            session.session_id,
            session.sandbox_id
        );
        Ok(session)
    }

    async fn upload_file(
        &self,
        session_id: &str,
        guest_path: &str,
        bytes: &[u8],
    ) -> Result<(), Error> {
        if session_id.trim().is_empty() {
            return Err(Error::Invalid("session_id must not be empty".to_string()));
        }
        if guest_path.trim().is_empty() {
            return Err(Error::Invalid("guest_path must not be empty".to_string()));
        }
        let sandbox_id = self.resolve_sandbox(session_id).await?;
        self.state
            .engine
            .write_file_bytes(&sandbox_id, guest_path, bytes, None)
            .await
    }

    async fn download_file(&self, session_id: &str, guest_path: &str) -> Result<Vec<u8>, Error> {
        if session_id.trim().is_empty() {
            return Err(Error::Invalid("session_id must not be empty".to_string()));
        }
        if guest_path.trim().is_empty() {
            return Err(Error::Invalid("guest_path must not be empty".to_string()));
        }
        let sandbox_id = self.resolve_sandbox(session_id).await?;
        self.state
            .engine
            .read_file_bytes(&sandbox_id, guest_path, None)
            .await
    }

    async fn run_compacted(
        &self,
        session_id: &str,
        cmd: &RtkCommandSpec,
    ) -> Result<RtkExecResult, Error> {
        if session_id.trim().is_empty() {
            return Err(Error::Invalid("session_id must not be empty".to_string()));
        }
        cmd.validate()?;
        let session = self.require_session(session_id).await?;

        // Merge session-level env with command-level env; command wins.
        let mut merged: Vec<(String, String)> = session.env.clone();
        merged.extend(cmd.env.iter().cloned());
        let env_pairs: Vec<(&str, &str)> = merged
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();

        // Default cwd to the session project root when unset.
        let default_cwd = session.project_root.trim();
        let cwd = cmd
            .cwd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| (!default_cwd.is_empty()).then_some(default_cwd));
        let cwd = cwd.filter(|s| !s.is_empty());
        let prepared = build_env_and_cwd_command(&cmd.command, cwd, &env_pairs);
        let out = self
            .state
            .engine
            .exec_in(&session.sandbox_id, &prepared, None, cmd.timeout_secs)
            .await?;

        let (compacted_stdout, stats) = compact_output(&out.stdout, cmd.profile);

        Ok(RtkExecResult {
            session_id: session_id.to_string(),
            sandbox_id: session.sandbox_id,
            exit_code: out.exit_code,
            raw_stdout: out.stdout,
            compacted_stdout,
            stderr: out.stderr,
            stats,
        })
    }

    async fn snapshot_session(&self, session_id: &str) -> Result<String, Error> {
        let sandbox_id = self.resolve_sandbox(session_id).await?;
        let ckpt_id = self.state.engine.checkpoint_sandbox(&sandbox_id).await?;
        tracing::debug!("snapshotted session {session_id} as {ckpt_id}");
        Ok(ckpt_id)
    }

    async fn fork_parallel_sessions(
        &self,
        session_id: &str,
        spec: &RtkForkSpec,
    ) -> Result<Vec<RtkForkOutcome>, Error> {
        spec.validate()?;
        let parent = self.require_session(session_id).await?;
        let mut results = Vec::with_capacity(spec.branch_ids.len());
        let mut first_err: Option<Error> = None;

        for branch_id in &spec.branch_ids {
            let engine = self.state.engine.clone_for_parallel();
            let sandbox_id = engine
                .fork_registered_sandbox(&spec.ckpt_id, branch_id, spec.vcpus, spec.mem_mib)
                .await;
            match sandbox_id {
                Ok(id) => {
                    // Always register the branch on the PARENT engine AND track it
                    // in sessions so subsequent exec/read/destroy calls resolve cleanly.
                    self.state
                        .engine
                        .register_sandbox(branch_id, id.clone())
                        .await;
                    let branch_session = RtkSession {
                        session_id: branch_id.clone(),
                        sandbox_id: id.clone(),
                        template: parent.template.clone(),
                        project_root: parent.project_root.clone(),
                        env: parent.env.clone(),
                        frozen: false,
                    };
                    self.track_session(&branch_session).await;
                    results.push(RtkForkOutcome {
                        branch_id: branch_id.clone(),
                        sandbox_id: id,
                        ckpt_id: spec.ckpt_id.clone(),
                        session_id: session_id.to_string(),
                    });
                }
                Err(e) => {
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
            }
        }

        match first_err {
            Some(e) if results.is_empty() => Err(e),
            _ => Ok(results),
        }
    }

    async fn sleep_session(&self, session_id: &str) -> Result<(), Error> {
        let sandbox_id = self.resolve_sandbox(session_id).await?;
        self.state.engine.sleep_sandbox(&sandbox_id).await?;
        self.set_frozen(session_id, true).await;
        tracing::debug!("froze session {session_id} at $0/hr");
        Ok(())
    }

    async fn wake_session(&self, session_id: &str) -> Result<(), Error> {
        let sandbox_id = self.resolve_sandbox(session_id).await?;
        self.state.engine.wake_sandbox(&sandbox_id).await?;
        self.set_frozen(session_id, false).await;
        tracing::debug!("resumed session {session_id}");
        Ok(())
    }

    async fn close_session(&self, session_id: &str) -> Result<(), Error> {
        self.state
            .engine
            .destroy_registered_sandbox(session_id)
            .await?;
        self.state.sessions.write().await.remove(session_id);
        tracing::debug!("closed session {session_id}");
        Ok(())
    }

    async fn close_all(&self) -> Result<(), Error> {
        self.state.engine.destroy_all_sandboxes().await?;
        self.state.sessions.write().await.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> CompactionProfile = || CompactionProfile::Raw;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_compaction_profile_variants() {
        assert_eq!(CompactionProfile::Default.as_str(), "default");
        assert_eq!(CompactionProfile::Aggressive.as_str(), "aggressive");
        assert_eq!(CompactionProfile::TestSummary.as_str(), "test_summary");
        assert_eq!(CompactionProfile::Raw.as_str(), "raw");
    }

    #[test]
    fn test_session_spec_defaults() {
        let spec = RtkSessionSpec::new("session-1", "/workspace");
        assert_eq!(spec.template, DEFAULT_TEMPLATE);
        assert_eq!(spec.vcpus, DEFAULT_VCPUS);
        assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn test_command_spec_defaults() {
        let cmd = RtkCommandSpec::new("ls");
        assert!(cmd.cwd.is_none());
        assert!(cmd.env.is_empty());
        assert!(cmd.timeout_secs.is_none());
        assert_eq!(cmd.profile, CompactionProfile::Default);
        assert!(cmd.validate().is_ok());
    }
}
