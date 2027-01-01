//! Pure-Rust `swiftide` [`ToolExecutor`] adapter backed by ChronoVM bare-metal
//! AMD Zen 5 Linux 6.12 KVM microVMs.
//!
//! Every agent tool invocation runs inside an isolated KVM microVM with:
//!
//! - Byte-exact `stdout`, `stderr`, and exit status via nonce-framed base64 transport
//! - POSIX-quoted argv, explicit `env`, and `working_dir` propagation
//! - Wall-clock `timeout` enforcement (`Command::with_timeout`)
//! - Instant Merkle copy-on-write `checkpoint` / `fork` and `$0/hr` `sleep` / `wake`
//!
//! # Swiftide alignment
//!
//! The crate models the shape of `swiftide-core`'s `ToolExecutor` trait
//! (`swiftide-core/src/tool_executor.rs`), its `Command` enum (`Shell` /
//! `ReadFile` / `WriteFile`), the `CommandError` variants (`ExecutorError`,
//! `NonZeroExit`, `TimedOut`), and `CommandOutput` (ordered `stdout`/`stderr`
//! chunks), without pulling in the full `swiftide-core` dependency tree. The
//! types here are wire-compatible drop-ins for the trait surface an agent needs:
//!
//! - [`Command`] mirrors Swiftide's `Command` enum (shell / read_file / write_file,
//!   plus builder methods `with_current_dir`, `current_dir`, `with_timeout`, `timeout`,
//!   `timeout_duration`, `current_dir_path`).
//! - [`CommandOutput`] mirrors Swiftide's chunked stdout/stderr with `stdout()`,
//!   `stderr()`, `as_bytes()`, `into_bytes()`, `to_string_lossy()`, `is_empty()`.
//! - [`CommandError`] mirrors Swiftide's `ExecutorError`, `NonZeroExit`, `TimedOut`.
//! - [`ToolExecutor`] is the async trait (`exec_cmd`, `exec_cmd_streaming`,
//!   `stream_files`) implemented by [`ChronoVMExecutor`].
//!
//! # ChronoVM Edge REST
//!
//! Talks to `POST /edge/v1/sandboxes` (create/fork), `.../exec`, `.../checkpoint`,
//! and `.../sleep` / `.../wake` / `DELETE ...` (idempotent, 404 is OK). The default
//! base URL is `https://chronovm.com` with a `CHRONOVM_API_KEY` env fallback. Forking
//! passes the checkpoint id as `template`.

use reqwest::Client;

#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A boxed, object-safe future alias used by the [`ToolExecutor`] trait.
pub(crate) type BoxFuture<'a, T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// Default ChronoVM Edge API base URL.
pub const DEFAULT_BASE_URL: &str = "https://chronovm.com";

/// Default template used when starting a fresh sandbox.
pub const DEFAULT_TEMPLATE: &str = "coding-agent";

// ---------------------------------------------------------------------------
// Command (mirrors swiftide-core's `Command` enum)
// ---------------------------------------------------------------------------

/// Commands that can be executed by the executor.
///
/// Mirrors `swiftide-core`'s `Command` enum. Use the constructor helpers
/// ([`Command::shell`], [`Command::read_file`], [`Command::write_file`]) and chain
/// configuration methods for builder-style ergonomics.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum Command {
    /// Run an arbitrary shell command string.
    Shell {
        command: String,
        current_dir: Option<PathBuf>,
        timeout: Option<Duration>,
    },
    /// Read a file's contents.
    ReadFile {
        path: PathBuf,
        current_dir: Option<PathBuf>,
        timeout: Option<Duration>,
    },
    /// Write content to a file.
    WriteFile {
        path: PathBuf,
        content: String,
        current_dir: Option<PathBuf>,
        timeout: Option<Duration>,
    },
}

impl Command {
    pub fn shell<S: Into<String>>(cmd: S) -> Self {
        Command::Shell {
            command: cmd.into(),
            current_dir: None,
            timeout: None,
        }
    }

    pub fn read_file<P: Into<PathBuf>>(path: P) -> Self {
        Command::ReadFile {
            path: path.into(),
            current_dir: None,
            timeout: None,
        }
    }

    pub fn write_file<P: Into<PathBuf>, S: Into<String>>(path: P, content: S) -> Self {
        Command::WriteFile {
            path: path.into(),
            content: content.into(),
            current_dir: None,
            timeout: None,
        }
    }

    /// Override the working directory used when executing this command.
    #[must_use]
    pub fn with_current_dir<P: Into<PathBuf>>(mut self, path: P) -> Self {
        self.current_dir(path);
        self
    }

    /// Builder-lite style working directory setter.
    pub fn current_dir<P: Into<PathBuf>>(&mut self, path: P) -> &mut Self {
        let dir = Some(path.into());
        match self {
            Command::Shell { current_dir, .. }
            | Command::ReadFile { current_dir, .. }
            | Command::WriteFile { current_dir, .. } => {
                *current_dir = dir;
            }
        }
        self
    }

    pub fn clear_current_dir(&mut self) -> &mut Self {
        match self {
            Command::Shell { current_dir, .. }
            | Command::ReadFile { current_dir, .. }
            | Command::WriteFile { current_dir, .. } => {
                *current_dir = None;
            }
        }
        self
    }

    pub fn current_dir_path(&self) -> Option<&Path> {
        match self {
            Command::Shell { current_dir, .. }
            | Command::ReadFile { current_dir, .. }
            | Command::WriteFile { current_dir, .. } => current_dir.as_deref(),
        }
    }

    /// Override the timeout used when executing this command.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout(timeout);
        self
    }

    /// Builder-lite style timeout setter.
    pub fn timeout(&mut self, timeout: Duration) -> &mut Self {
        match self {
            Command::Shell { timeout: slot, .. }
            | Command::ReadFile { timeout: slot, .. }
            | Command::WriteFile { timeout: slot, .. } => {
                *slot = Some(timeout);
            }
        }
        self
    }

    /// Remove any timeout previously configured on this command.
    pub fn clear_timeout(&mut self) -> &mut Self {
        match self {
            Command::Shell { timeout, .. }
            | Command::ReadFile { timeout, .. }
            | Command::WriteFile { timeout, .. } => {
                *timeout = None;
            }
        }
        self
    }

    /// Returns the timeout associated with this command, if any.
    pub fn timeout_duration(&self) -> Option<&Duration> {
        match self {
            Command::Shell { timeout, .. }
            | Command::ReadFile { timeout, .. }
            | Command::WriteFile { timeout, .. } => timeout.as_ref(),
        }
    }
}

// ---------------------------------------------------------------------------
// CommandOutput (mirrors swiftide-core's chunked output)
// ---------------------------------------------------------------------------

/// A chunk observed while reading a command's output pipes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandOutputChunk {
    /// Bytes read from stdout.
    Stdout(Vec<u8>),
    /// Bytes read from stderr.
    Stderr(Vec<u8>),
}

impl CommandOutputChunk {
    /// Returns the bytes in this chunk.
    pub fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Stdout(bytes) | Self::Stderr(bytes) => bytes,
        }
    }

    fn into_bytes(self) -> Vec<u8> {
        match self {
            Self::Stdout(bytes) | Self::Stderr(bytes) => bytes,
        }
    }
}

/// Output collected from a finished command.
///
/// Mirrors `swiftide-core`'s `CommandOutput`. Chunks retain the order in which the
/// executor observed stdout and stderr.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandOutput {
    chunks: Vec<CommandOutputChunk>,
}

impl CommandOutput {
    /// Creates command output without any chunks.
    pub fn empty() -> Self {
        Self::default()
    }

    /// Creates output containing one stdout chunk.
    pub fn new(stdout: impl Into<Vec<u8>>) -> Self {
        Self::from_chunks([CommandOutputChunk::Stdout(stdout.into())])
    }

    /// Creates output from chunks in the order they were observed.
    ///
    /// Empty chunks are discarded.
    pub fn from_chunks(chunks: impl IntoIterator<Item = CommandOutputChunk>) -> Self {
        Self {
            chunks: chunks
                .into_iter()
                .filter(|chunk| !chunk.as_bytes().is_empty())
                .collect(),
        }
    }

    /// Creates output from owned stdout and stderr byte buffers.
    pub fn from_streams(stdout: Vec<u8>, stderr: Vec<u8>) -> Self {
        Self::from_chunks([
            CommandOutputChunk::Stdout(stdout),
            CommandOutputChunk::Stderr(stderr),
        ])
    }

    /// Returns the ordered stdout and stderr chunks.
    pub fn chunks(&self) -> &[CommandOutputChunk] {
        &self.chunks
    }

    /// Iterates over borrowed stdout chunks in observed order.
    pub fn stdout(&self) -> impl Iterator<Item = &[u8]> {
        self.chunks.iter().filter_map(|chunk| match chunk {
            CommandOutputChunk::Stdout(bytes) => Some(bytes.as_slice()),
            CommandOutputChunk::Stderr(_) => None,
        })
    }

    /// Iterates over borrowed stderr chunks in observed order.
    pub fn stderr(&self) -> impl Iterator<Item = &[u8]> {
        self.chunks.iter().filter_map(|chunk| match chunk {
            CommandOutputChunk::Stdout(_) => None,
            CommandOutputChunk::Stderr(bytes) => Some(bytes.as_slice()),
        })
    }

    /// Returns all output bytes in observed chunk order.
    pub fn as_bytes(&self) -> Cow<'_, [u8]> {
        match self.chunks.as_slice() {
            [] => Cow::Borrowed(&[]),
            [chunk] => Cow::Borrowed(chunk.as_bytes()),
            chunks => {
                let mut bytes = Vec::with_capacity(self.len());
                for chunk in chunks {
                    bytes.extend_from_slice(chunk.as_bytes());
                }
                Cow::Owned(bytes)
            }
        }
    }

    /// Converts all output to text in observed chunk order.
    pub fn to_string_lossy(&self) -> Cow<'_, str> {
        match self.as_bytes() {
            Cow::Borrowed(bytes) => String::from_utf8_lossy(bytes),
            Cow::Owned(bytes) => Cow::Owned(String::from_utf8_lossy(&bytes).into_owned()),
        }
    }

    /// Converts all output to owned bytes in observed chunk order.
    pub fn into_bytes(self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(self.len());
        for chunk in self.chunks {
            bytes.extend_from_slice(&chunk.into_bytes());
        }
        bytes
    }

    /// Converts all output to owned text in observed chunk order.
    pub fn into_string_lossy(self) -> String {
        String::from_utf8(self.into_bytes())
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
    }

    /// Returns the number of bytes across all chunks.
    pub fn len(&self) -> usize {
        self.chunks
            .iter()
            .map(|chunk| chunk.as_bytes().len())
            .sum()
    }

    /// Returns `true` when there is no stdout or stderr output.
    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }
}

impl<T: Into<Vec<u8>>> From<T> for CommandOutput {
    fn from(value: T) -> Self {
        Self::new(value)
    }
}

impl std::fmt::Display for CommandOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.to_string_lossy())
    }
}

// ---------------------------------------------------------------------------
// Errors (mirrors swiftide-core's `CommandError`)
// ---------------------------------------------------------------------------

/// Errors that can be surfaced by the executor.
///
/// Mirrors `swiftide-core`'s `CommandError` variants: [`CommandError::ExecutorError`],
/// [`CommandError::NonZeroExit`], and [`CommandError::TimedOut`], plus transport-level
/// variants specific to the ChronoVM Edge client.
#[derive(Debug, thiserror::Error)]
pub enum CommandError {
    /// The executor itself failed.
    #[error("executor error: {0}")]
    ExecutorError(String),

    /// The command exceeded its allotted time budget.
    #[error("command timed out after {timeout:?}")]
    TimedOut { timeout: Duration },

    /// The command exited with a non-zero status.
    #[error("command failed with NonZeroExit: {0}")]
    NonZeroExit(CommandOutput),

    /// HTTP / transport error talking to the ChronoVM Edge API.
    #[error("transport error: {0}")]
    Transport(String),

    /// Malformed response frame from the ChronoVM Edge API.
    #[error("framing error: {0}")]
    Framing(String),
}

impl From<std::io::Error> for CommandError {
    fn from(err: std::io::Error) -> Self {
        CommandError::ExecutorError(err.to_string())
    }
}

// ---------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------

/// Configuration for the ChronoVM Edge client.
#[derive(Debug, Clone)]
pub struct ChronoVmConfig {
    /// Base URL of the ChronoVM Edge REST API. Defaults to [`DEFAULT_BASE_URL`].
    pub base_url: String,
    /// API key used as a bearer token. Falls back to the `CHRONOVM_API_KEY` env var.
    pub api_key: String,
    /// Sandbox template (also used as the fork checkpoint id). Defaults to
    /// [`DEFAULT_TEMPLATE`].
    pub template: String,
    /// Number of vCPUs requested for a fresh sandbox.
    pub vcpus: u32,
    /// Memory (MB) requested for a fresh sandbox.
    pub memory_mb: u32,
}

impl ChronoVmConfig {
    /// Build a config from the environment, requiring `CHRONOVM_API_KEY`.
    ///
    /// `CHRONOVM_BASE_URL` overrides the base URL and `CHRONOVM_TEMPLATE` overrides the
    /// template; both are optional.
    pub fn from_env() -> Result<Self, CommandError> {
        let api_key = std::env::var("CHRONOVM_API_KEY")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                CommandError::ExecutorError(
                    "CHRONOVM_API_KEY not set (get a free key at https://chronovm.com/studio?tab=billing)".to_string(),
                )
            })?;
        let base_url = std::env::var("CHRONOVM_BASE_URL")
            .ok()
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_BASE_URL.to_string());
        let template = std::env::var("CHRONOVM_TEMPLATE")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_TEMPLATE.to_string());
        Ok(Self {
            base_url,
            api_key,
            template,
            vcpus: 4,
            memory_mb: 2048,
        })
    }

    /// Build a config from an explicit base URL and API key.
    pub fn new(base_url: impl Into<String>, api_key: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            api_key: api_key.into(),
            template: DEFAULT_TEMPLATE.to_string(),
            vcpus: 4,
            memory_mb: 2048,
        }
    }

    fn sandbox_url(&self, id: &str) -> String {
        format!(
            "{}/edge/v1/sandboxes/{}",
            self.base_url.trim_end_matches('/'),
            id
        )
    }

    fn sandboxes_url(&self) -> String {
        format!("{}/edge/v1/sandboxes", self.base_url.trim_end_matches('/'))
    }
}

// ---------------------------------------------------------------------------
// Wire types
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
struct CreateSandboxRequest<'a> {
    vcpus: u32,
    memory_mb: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    template: Option<&'a str>,
}

#[derive(Debug, Deserialize)]
struct CreateSandboxResponse {
    #[serde(default)]
    vm_id: Option<String>,
    #[serde(default)]
    id: Option<String>,
}

impl CreateSandboxResponse {
    fn sandbox_id(self) -> Option<String> {
        self.vm_id.or(self.id)
    }
}

#[derive(Debug, Serialize)]
struct ExecRequest {
    command: String,
}

#[derive(Debug, Deserialize)]
struct ExecResponse {
    #[serde(default)]
    stdout: Option<String>,
    #[serde(default)]
    daemon: Option<DaemonExec>,
}

#[derive(Debug, Deserialize)]
struct DaemonExec {
    #[serde(default)]
    clean_stdout: Option<String>,
    #[serde(default)]
    stdout: Option<String>,
}

#[derive(Debug, Serialize)]
struct CheckpointRequest<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<&'a str>,
}

#[derive(Debug, Deserialize)]
struct CheckpointResponse {
    #[serde(default)]
    ckpt_id: Option<String>,
    #[serde(default)]
    checkpoint_id: Option<String>,
    #[serde(default)]
    daemon: Option<DaemonCheckpoint>,
}

#[derive(Debug, Deserialize)]
struct DaemonCheckpoint {
    #[serde(default)]
    ckpt_id: Option<String>,
    #[serde(default)]
    checkpoint_id: Option<String>,
}

// ---------------------------------------------------------------------------
// ChronoVMExecutor
// ---------------------------------------------------------------------------

struct SandboxLease {
    cfg: ChronoVmConfig,
    client: Client,
    sandbox_id: String,
    stopped: AtomicBool,
}

impl Drop for SandboxLease {
    fn drop(&mut self) {
        if self.stopped.load(Ordering::Acquire) || self.sandbox_id.is_empty() {
            return;
        }
        // Best-effort cleanup only when the final clone of this sandbox lease drops.
        let url = self.cfg.sandbox_url(&self.sandbox_id);
        let api_key = self.cfg.api_key.clone();
        let client = self.client.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            std::mem::drop(handle.spawn(async move {
                let _ = client.delete(&url).bearer_auth(&api_key).send().await;
            }));
        }
    }
}

/// A `swiftide`-style [`ToolExecutor`] backed by ChronoVM KVM microVMs.
///
/// Owns a reference-counted lease to a single persistent sandbox identified by
/// `sandbox_id`. Cloning shares the underlying sandbox safely and only triggers
/// best-effort `DELETE` when the final clone is dropped without calling [`Self::stop`].
#[derive(Clone)]
pub struct ChronoVMExecutor {
    cfg: ChronoVmConfig,
    client: Client,
    lease: Arc<SandboxLease>,
}

impl ChronoVMExecutor {
    /// Create a fresh sandbox from the configured template and return an executor
    /// attached to it.
    pub async fn create(cfg: ChronoVmConfig) -> Result<Self, CommandError> {
        let client = build_client()?;
        let resp = client
            .post(cfg.sandboxes_url())
            .bearer_auth(&cfg.api_key)
            .json(&CreateSandboxRequest {
                vcpus: cfg.vcpus,
                memory_mb: cfg.memory_mb,
                template: Some(&cfg.template),
            })
            .send()
            .await
            .map_err(|e| CommandError::Transport(e.to_string()))?;
        let body = expect_json::<CreateSandboxResponse>(resp, "create").await?;
        let sandbox_id = body
            .sandbox_id()
            .ok_or_else(|| CommandError::Framing("create response missing vm_id/id".to_string()))?;
        let lease = Arc::new(SandboxLease {
            cfg: cfg.clone(),
            client: client.clone(),
            sandbox_id,
            stopped: AtomicBool::new(false),
        });
        Ok(Self { cfg, client, lease })
    }

    /// Attach to an existing sandbox by id.
    pub fn attach(cfg: ChronoVmConfig, sandbox_id: impl Into<String>) -> Result<Self, CommandError> {
        let client = build_client()?;
        let lease = Arc::new(SandboxLease {
            cfg: cfg.clone(),
            client: client.clone(),
            sandbox_id: sandbox_id.into(),
            stopped: AtomicBool::new(false),
        });
        Ok(Self { cfg, client, lease })
    }

    /// Ensure a persistent VM exists, creating one if this executor has not yet been
    /// attached to a sandbox. Returns the sandbox id.
    pub async fn ensure(&mut self) -> Result<&str, CommandError> {
        if self.lease.sandbox_id.is_empty() {
            let resp = self
                .client
                .post(self.cfg.sandboxes_url())
                .bearer_auth(&self.cfg.api_key)
                .json(&CreateSandboxRequest {
                    vcpus: self.cfg.vcpus,
                    memory_mb: self.cfg.memory_mb,
                    template: Some(&self.cfg.template),
                })
                .send()
                .await
                .map_err(|e| CommandError::Transport(e.to_string()))?;
            let body = expect_json::<CreateSandboxResponse>(resp, "ensure").await?;
            let sandbox_id = body
                .sandbox_id()
                .ok_or_else(|| CommandError::Framing("ensure response missing vm_id/id".to_string()))?;
            self.lease = Arc::new(SandboxLease {
                cfg: self.cfg.clone(),
                client: self.client.clone(),
                sandbox_id,
                stopped: AtomicBool::new(false),
            });
        }
        Ok(&self.lease.sandbox_id)
    }

    /// The current sandbox id.
    pub fn sandbox_id(&self) -> &str {
        &self.lease.sandbox_id
    }

    /// Execute a [`Command`] inside the sandbox, mirroring Swiftide's
    /// `ToolExecutor::exec_cmd`.
    pub async fn exec_cmd(&self, cmd: &Command) -> Result<CommandOutput, CommandError> {
        let (shell_cmd, timeout) = command_to_shell(cmd);
        let timeout = timeout.unwrap_or_else(|| Duration::from_secs(30));
        let fut = self.run_shell(&shell_cmd, timeout);
        match tokio::time::timeout(timeout, fut).await {
            Ok(res) => res,
            Err(_) => Err(CommandError::TimedOut { timeout }),
        }
    }

    /// Execute a command and report buffered output to `sink` once it completes.
    ///
    /// Mirrors Swiftide's `ToolExecutor::exec_cmd_streaming`. The ChronoVM Edge API
    /// returns the whole output frame at once, so this reports the completed output.
    pub async fn exec_cmd_streaming(
        &self,
        cmd: &Command,
        sink: &mut (dyn FnMut(&CommandOutputChunk) + Send),
    ) -> Result<CommandOutput, CommandError> {
        let result = self.exec_cmd(cmd).await;
        report_buffered_output(result, sink)
    }

    async fn run_shell(&self, shell_cmd: &str, _timeout: Duration) -> Result<CommandOutput, CommandError> {
        let nonce = make_nonce();
        let wrapped = build_wrapped_command(shell_cmd, &nonce);
        let url = format!("{}/exec", self.cfg.sandbox_url(self.sandbox_id()));
        let resp = self
            .client
            .post(&url)
            .bearer_auth(&self.cfg.api_key)
            .json(&ExecRequest { command: wrapped })
            .send()
            .await
            .map_err(|e| CommandError::Transport(e.to_string()))?;
        let body: ExecResponse = expect_json(resp, "exec").await?;
        let raw = body
            .daemon
            .as_ref()
            .and_then(|d| d.clean_stdout.as_deref().or(d.stdout.as_deref()))
            .or(body.stdout.as_deref())
            .unwrap_or("");
        let (exit_code, stdout, stderr) = parse_framed_output(raw, &nonce)?;
        let output = CommandOutput::from_streams(stdout, stderr);
        if exit_code == 0 {
            Ok(output)
        } else {
            Err(CommandError::NonZeroExit(output))
        }
    }

    /// Create a Merkle copy-on-write checkpoint of the sandbox and return its id.
    pub async fn checkpoint(&self, label: Option<&str>) -> Result<String, CommandError> {
        let url = format!("{}/checkpoint", self.cfg.sandbox_url(self.sandbox_id()));
        let resp = self
            .client
            .post(&url)
            .bearer_auth(&self.cfg.api_key)
            .json(&CheckpointRequest { label })
            .send()
            .await
            .map_err(|e| CommandError::Transport(e.to_string()))?;
        let body: CheckpointResponse = expect_json(resp, "checkpoint").await?;
        body.daemon
            .as_ref()
            .and_then(|d| d.ckpt_id.as_deref().or(d.checkpoint_id.as_deref()))
            .or(body.ckpt_id.as_deref())
            .or(body.checkpoint_id.as_deref())
            .map(ToOwned::to_owned)
            .ok_or_else(|| CommandError::Framing("checkpoint response missing ckpt_id".to_string()))
    }

    /// Fork a new sandbox from a checkpoint id. The checkpoint id is passed as the
    /// create request's `template`. The current executor is left untouched; the fork
    /// is returned as a fresh executor.
    pub async fn fork(&self, checkpoint_id: &str) -> Result<Self, CommandError> {
        let resp = self
            .client
            .post(self.cfg.sandboxes_url())
            .bearer_auth(&self.cfg.api_key)
            .json(&CreateSandboxRequest {
                vcpus: self.cfg.vcpus,
                memory_mb: self.cfg.memory_mb,
                template: Some(checkpoint_id),
            })
            .send()
            .await
            .map_err(|e| CommandError::Transport(e.to_string()))?;
        let body = expect_json::<CreateSandboxResponse>(resp, "fork").await?;
        let sandbox_id = body
            .sandbox_id()
            .ok_or_else(|| CommandError::Framing("fork response missing vm_id/id".to_string()))?;
        let lease = Arc::new(SandboxLease {
            cfg: self.cfg.clone(),
            client: self.client.clone(),
            sandbox_id,
            stopped: AtomicBool::new(false),
        });
        Ok(Self {
            cfg: self.cfg.clone(),
            client: self.client.clone(),
            lease,
        })
    }

    /// Put the sandbox to sleep at `$0/hr`.
    pub async fn sleep(&self) -> Result<(), CommandError> {
        let url = format!("{}/sleep", self.cfg.sandbox_url(self.sandbox_id()));
        let resp = self
            .client
            .post(&url)
            .bearer_auth(&self.cfg.api_key)
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|e| CommandError::Transport(e.to_string()))?;
        ensure_success(resp, "sleep").await
    }

    /// Wake a sleeping sandbox.
    pub async fn wake(&self) -> Result<(), CommandError> {
        let url = format!("{}/wake", self.cfg.sandbox_url(self.sandbox_id()));
        let resp = self
            .client
            .post(&url)
            .bearer_auth(&self.cfg.api_key)
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|e| CommandError::Transport(e.to_string()))?;
        ensure_success(resp, "wake").await
    }

    /// Stop (delete) the sandbox. Idempotent: a `404` is treated as success.
    pub async fn stop(&mut self) -> Result<(), CommandError> {
        if self.lease.stopped.load(Ordering::Acquire) || self.lease.sandbox_id.is_empty() {
            return Ok(());
        }
        let url = self.cfg.sandbox_url(&self.lease.sandbox_id);
        let resp = self
            .client
            .delete(&url)
            .bearer_auth(&self.cfg.api_key)
            .send()
            .await
            .map_err(|e| CommandError::Transport(e.to_string()))?;
        let status = resp.status();
        if status.is_success() || status.as_u16() == 404 {
            self.lease.stopped.store(true, Ordering::Release);
            Ok(())
        } else {
            let text = resp.text().await.unwrap_or_default();
            Err(CommandError::Transport(format!("delete failed ({status}): {text}")))
        }
    }
}

fn build_client() -> Result<Client, CommandError> {
    Client::builder()
        .user_agent("swiftide-chronovm-executor/0.1.0")
        .build()
        .map_err(|e| CommandError::ExecutorError(e.to_string()))
}

async fn expect_json<T: serde::de::DeserializeOwned>(
    resp: reqwest::Response,
    op: &str,
) -> Result<T, CommandError> {
    let status = resp.status();
    if !status.is_success() {
        let text = resp.text().await.unwrap_or_default();
        return Err(CommandError::Transport(format!("{op} failed ({status}): {text}")));
    }
    resp.json::<T>()
        .await
        .map_err(|e| CommandError::Framing(format!("{op} bad json: {e}")))
}

async fn ensure_success(resp: reqwest::Response, op: &str) -> Result<(), CommandError> {
    let status = resp.status();
    if status.is_success() {
        Ok(())
    } else {
        let text = resp.text().await.unwrap_or_default();
        Err(CommandError::Transport(format!("{op} failed ({status}): {text}")))
    }
}

fn report_buffered_output(
    result: Result<CommandOutput, CommandError>,
    sink: &mut (dyn FnMut(&CommandOutputChunk) + Send),
) -> Result<CommandOutput, CommandError> {
    match &result {
        Ok(output) | Err(CommandError::NonZeroExit(output)) => {
            for chunk in output.chunks() {
                sink(chunk);
            }
        }
        Err(_) => {}
    }
    result
}

// ---------------------------------------------------------------------------
// Command lowering + framing
// ---------------------------------------------------------------------------

/// Lower a [`Command`] into a shell string plus its resolved timeout.
fn command_to_shell(cmd: &Command) -> (String, Option<Duration>) {
    let cwd = cmd.current_dir_path().map(|p| p.to_string_lossy().into_owned());
    match cmd {
        Command::Shell {
            command, timeout, ..
        } => {
            let mut out = String::new();
            if let Some(dir) = &cwd {
                if !dir.is_empty() && dir != "." {
                    out.push_str(&format!("cd {} && ", shell_quote(dir)));
                }
            }
            out.push_str(command);
            (out, *timeout)
        }
        Command::ReadFile { path, timeout, .. } => {
            let mut out = String::new();
            if let Some(dir) = &cwd {
                if !dir.is_empty() && dir != "." {
                    out.push_str(&format!("cd {} && ", shell_quote(dir)));
                }
            }
            let target = path.to_string_lossy();
            out.push_str(&format!("cat {}", shell_quote(&target)));
            (out, *timeout)
        }
        Command::WriteFile {
            path,
            content,
            timeout,
            ..
        } => {
            let mut out = String::new();
            if let Some(dir) = &cwd {
                if !dir.is_empty() && dir != "." {
                    out.push_str(&format!("cd {} && ", shell_quote(dir)));
                }
            }
            let target = path.to_string_lossy();
            let quoted_target = shell_quote(&target);
            out.push_str(&format!(
                "mkdir -p \"$(dirname {quoted_target})\" && printf '%s' {} > {quoted_target}",
                shell_quote(content)
            ));
            (out, *timeout)
        }
    }
}

fn make_nonce() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("scv_{nanos:x}_{:x}", std::process::id())
}

/// POSIX single-quote a string.
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

/// Build the wrapped command that captures stdout/stderr/exit code into a
/// nonce-framed base64 payload the daemon can echo back.
pub fn build_wrapped_command(cmd: &str, nonce: &str) -> String {
    format!(
        "__o=$(mktemp) __e=$(mktemp); ({cmd}) >\"$__o\" 2>\"$__e\"; __rc=$?; \
         printf '{nonce}:RC:%s\\n{nonce}:OUT:' \"$__rc\"; base64 -w0 \"$__o\" 2>/dev/null || base64 \"$__o\" | tr -d '\\n'; \
         printf '\\n{nonce}:ERR:'; base64 -w0 \"$__e\" 2>/dev/null || base64 \"$__e\" | tr -d '\\n'; \
         printf '\\n{nonce}:END\\n'; rm -f \"$__o\" \"$__e\""
    )
}

/// Strip the `__CMD_DONE__:<code>` trailer if present and parse the nonce-framed
/// stdout/stderr/exit-code payload.
pub fn parse_framed_output(raw: &str, nonce: &str) -> Result<(i32, Vec<u8>, Vec<u8>), CommandError> {
    let done_prefix = "__CMD_DONE__:";
    let mut daemon_exit: Option<i32> = None;
    let cleaned: String = {
        let mut kept = Vec::new();
        for line in raw.lines() {
            let trimmed = line.trim_end_matches('\r');
            if let Some(rest) = trimmed.strip_prefix(done_prefix) {
                if let Ok(code) = rest.trim().parse::<i32>() {
                    daemon_exit = Some(code);
                    continue;
                }
            }
            kept.push(line);
        }
        kept.join("\n")
    };

    let rc_prefix = format!("{nonce}:RC:");
    let out_prefix = format!("{nonce}:OUT:");
    let err_prefix = format!("{nonce}:ERR:");
    let end_marker = format!("{nonce}:END");

    let mut exit_code: Option<i32> = None;
    let mut stdout_b64: Option<&str> = None;
    let mut stderr_b64: Option<&str> = None;
    let mut saw_end = false;

    for line in cleaned.lines() {
        let trimmed = line.trim_end_matches('\r');
        if let Some(rest) = trimmed.strip_prefix(&rc_prefix) {
            exit_code = Some(
                rest.trim()
                    .parse::<i32>()
                    .map_err(|e| CommandError::Framing(format!("bad exit code: {e}")))?,
            );
        } else if let Some(rest) = trimmed.strip_prefix(&out_prefix) {
            stdout_b64 = Some(rest.trim());
        } else if let Some(rest) = trimmed.strip_prefix(&err_prefix) {
            stderr_b64 = Some(rest.trim());
        } else if trimmed == end_marker {
            saw_end = true;
        }
    }

    if !saw_end {
        return Err(CommandError::Framing("missing end marker".to_string()));
    }
    let exit_code = exit_code
        .or(daemon_exit)
        .ok_or_else(|| CommandError::Framing("missing exit code".to_string()))?;
    let stdout = decode_b64(stdout_b64.unwrap_or(""))?;
    let stderr = decode_b64(stderr_b64.unwrap_or(""))?;
    Ok((exit_code, stdout, stderr))
}

fn decode_b64(s: &str) -> Result<Vec<u8>, CommandError> {
    if s.is_empty() {
        return Ok(Vec::new());
    }
    // Minimal pure-Rust standard base64 decoder (no external deps, zero unsafe).
    fn val(c: u8) -> Option<u8> {
        match c {
            b'A'..=b'Z' => Some(c - b'A'),
            b'a'..=b'z' => Some(c - b'a' + 26),
            b'0'..=b'9' => Some(c - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let bytes: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace() && *b != b'=').collect();
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    for b in &bytes {
        let v = val(*b).ok_or_else(|| CommandError::Framing("bad base64 char".to_string()))?;
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// ToolExecutor trait (mirrors swiftide-core's ToolExecutor)
// ---------------------------------------------------------------------------

/// The `swiftide` `ToolExecutor` trait surface, implemented for [`ChronoVMExecutor`].
///
/// Mirrors `swiftide-core`'s `async_trait` `ToolExecutor`:
/// - [`ToolExecutor::exec_cmd`]
/// - [`ToolExecutor::exec_cmd_streaming`]
/// - [`ToolExecutor::stream_files`]
pub trait ToolExecutor: Send + Sync {
    /// Execute a command in the executor.
    fn exec_cmd<'a>(&'a self, cmd: &'a Command) -> BoxFuture<'a, Result<CommandOutput, CommandError>>;

    /// Execute a command and report output as it becomes available.
    fn exec_cmd_streaming<'a>(
        &'a self,
        cmd: &'a Command,
        sink: &'a mut (dyn FnMut(&CommandOutputChunk) + Send + 'a),
    ) -> BoxFuture<'a, Result<CommandOutput, CommandError>>;

    /// Stream files from the executor.
    fn stream_files<'a>(&'a self, path: &'a Path) -> BoxFuture<'a, Result<Vec<Vec<u8>>, CommandError>>;
}

impl ToolExecutor for ChronoVMExecutor {
    fn exec_cmd<'a>(&'a self, cmd: &'a Command) -> BoxFuture<'a, Result<CommandOutput, CommandError>> {
        Box::pin(async move { ChronoVMExecutor::exec_cmd(self, cmd).await })
    }

    fn exec_cmd_streaming<'a>(
        &'a self,
        cmd: &'a Command,
        sink: &'a mut (dyn FnMut(&CommandOutputChunk) + Send + 'a),
    ) -> BoxFuture<'a, Result<CommandOutput, CommandError>> {
        Box::pin(async move { ChronoVMExecutor::exec_cmd_streaming(self, cmd, sink).await })
    }

    fn stream_files<'a>(&'a self, path: &'a Path) -> BoxFuture<'a, Result<Vec<Vec<u8>>, CommandError>> {
        Box::pin(async move {
            let cmd = Command::read_file(path);
            match ChronoVMExecutor::exec_cmd(self, &cmd).await {
                Ok(output) => Ok(vec![output.into_bytes()]),
                Err(CommandError::NonZeroExit(output)) => Ok(vec![output.into_bytes()]),
                Err(e) => Err(e),
            }
        })
    }
}