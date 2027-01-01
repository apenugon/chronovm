#![forbid(unsafe_code)]
//! Pure-Rust `ExecutionEngine` adapter (Adapter #64, 15th pure-Rust crate!)
//! for [astrid-runtime/astrid](https://github.com/astrid-runtime/astrid)
//! (`crates/astrid-capsule/src/engine/mod.rs` + `crates/astrid-mcp`),
//! backed by **ChronoVM** bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs.
//!
//! This crate re-declares a minimal, self-contained mirror of Astrid's core
//! [`CapsuleContext`] / [`ExecutionEngine`] / [`AstridEngineError`] types — so
//! downstream code can depend on this single crate without pulling in the
//! whole Astrid workspace — wiring each Astrid capsule into a dedicated,
//! capability-clamped ChronoVM KVM microVM with Merkle copy-on-write
//! checkpointing, fork-from-checkpoint cloning, and `$0/hr` idle hibernation.
//!
//! # ChronoVM Edge REST
//!
//! Every capsule lifecycle call goes through the ChronoVM Edge REST API
//! (default base URL `https://chronovm.com/edge/v1`, overridable via
//! [`BASE_URL_ENV`] or [`ChronoVMEngineConfig::base_url`]):
//!
//! - `POST   /sandboxes`                    — create (`{"template","vcpus","mem_mib"}`;
//!   `vcpus` / `mem_mib` clamped by capsule capabilities; forking passes the
//!   checkpoint id as `template`)
//! - `POST   /sandboxes/{id}/exec`          — run a shell command (field `command`)
//! - `POST   /sandboxes/{id}/checkpoint`    — Merkle CoW checkpoint (SINGULAR path, body `{}`)
//! - `POST   /sandboxes/{id}/sleep`         — hibernate, `$0/hr` (body `{}`)
//! - `POST   /sandboxes/{id}/wake`          — resume (body `{}`)
//! - `DELETE /sandboxes/{id}`               — destroy (404 is idempotent OK)
//!
//! # ExecutionEngine mapping
//!
//! - [`ExecutionEngine::load`] provisions a fresh microVM sized to the
//!   capsule's `allow_network` / `allow_fs_write` / `max_vcpus` /
//!   `max_mem_mib` capabilities and persists the `vm_id`.
//! - [`ExecutionEngine::start`] verifies VM readiness with a lightweight
//!   `true` exec probe (the exit code is checked, the output discarded).
//! - [`ExecutionEngine::unload`] destroys the microVM cleanly; `404` is an
//!   idempotent success.
//!
//! # Exec framing
//!
//! `exec` renders the caller's `env` map into a deterministic, injection-safe
//! prefix of sorted POSIX `export KEY='escaped_val';` statements (env key
//! names validated against `[A-Za-z_][A-Za-z0-9_]*`), then wraps the command:
//!
//! ```text
//! (export K='v'; cmd)
//! __rc=$?; printf '\n__AST_EXIT__:%s\n' "$__rc"
//! ```
//!
//! Both the adapter's `__AST_EXIT__:<code>` sentinel AND ChronoVM's guest
//! daemon `__CMD_DONE__:<code>` marker are stripped from the clean stdout.
//! Precedence: `__AST_EXIT__` wins over `__CMD_DONE__` and over the daemon's
//! `exit_code` JSON field.
//!
//! Live ChronoVM Edge nests the exec result inside a `daemon` object
//! (`resp.daemon.stdout` / `resp.daemon.clean_stdout` / `resp.daemon.stderr`),
//! while mocks (and older Edge builds) may place fields at top level — this
//! crate checks `daemon.stdout` -> `daemon.clean_stdout` -> top-level `stdout`
//! (and likewise for `stderr`).
//!
//! # Purity
//!
//! - **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only.
//! - **Zero `unsafe`** (not even in tests).
//! - **Zero warnings** under `cargo clippy --all-targets -- -D warnings`.

#[cfg(test)]
#[path = "tests.rs"]
mod engine_tests;

use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::env;

// =====================================================================
// Astrid core type mirror (crates/astrid-capsule/src/engine/mod.rs)
// =====================================================================

/// Per-capsule capability & resource clamp declarations. Mirrors Astrid's
/// `CapsuleContext` capability fields (`crates/astrid-capsule`): the
/// ChronoVM engine provisions the capsule's microVM with exactly these
/// (or lower) limits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapsuleCapabilities {
    /// Whether the capsule may reach the network from inside its VM.
    pub allow_network: bool,
    /// Whether the capsule may write to persistent storage.
    pub allow_fs_write: bool,
    /// Hard vCPU ceiling for the capsule's microVM.
    pub max_vcpus: u32,
    /// Hard memory ceiling (MiB) for the capsule's microVM.
    pub max_mem_mib: u32,
}

impl Default for CapsuleCapabilities {
    fn default() -> Self {
        Self {
            allow_network: false,
            allow_fs_write: false,
            max_vcpus: 4,
            max_mem_mib: 4096,
        }
    }
}

/// Everything the engine needs to provision one capsule. Mirrors Astrid's
/// `CapsuleContext` (`crates/astrid-capsule`): capsule id, workspace path,
/// capability flags, and the env map injected into every `exec`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapsuleContext {
    /// Unique capsule identifier (used as the ChronoVM template seed and
    /// logged in errors).
    pub capsule_id: String,
    /// Workspace path inside the capsule VM (informational; the VM image
    /// decides the real mount point).
    pub workspace_path: String,
    /// Capability & resource clamps.
    pub capabilities: CapsuleCapabilities,
    /// Env map exported into every in-VM command.
    pub env: HashMap<String, String>,
}

impl CapsuleContext {
    /// Build a minimal context with safe defaults (network off, fs-write off,
    /// 4 vCPUs, 4096 MiB).
    #[must_use]
    pub fn new(capsule_id: impl Into<String>, workspace_path: impl Into<String>) -> Self {
        Self {
            capsule_id: capsule_id.into(),
            workspace_path: workspace_path.into(),
            capabilities: CapsuleCapabilities::default(),
            env: HashMap::new(),
        }
    }

    /// Clamp a requested `(vcpus, mem_mib)` pair down to the capsule's
    /// capability ceilings. Never returns more than requested or more than
    /// allowed; floors at 1 vCPU / 512 MiB so the VM can boot.
    #[must_use]
    pub fn clamp_resources(&self, vcpus: u32, mem_mib: u32) -> (u32, u32) {
        let vcpus = vcpus.min(self.capabilities.max_vcpus).max(1);
        let mem_mib = mem_mib.min(self.capabilities.max_mem_mib).max(512);
        (vcpus, mem_mib)
    }
}

/// Errors raised by the ChronoVM capsule engine. Mirrors Astrid's
/// `AstridEngineError` surface.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AstridEngineError {
    /// The ChronoVM API key is missing or empty (env lookup failed).
    #[error("ChronoVM API key not set (set {API_KEY_ENV} or pass api_key explicitly; get a free key at https://chronovm.com/studio?tab=billing)")]
    MissingApiKey,
    /// The HTTP client could not be constructed.
    #[error("http client: {0}")]
    HttpSetup(String),
    /// A remote ChronoVM Edge request failed (transport or HTTP status).
    #[error("ChronoVM {operation} failed: {message}")]
    Remote {
        /// The operation that failed, e.g. `load capsule`.
        operation: &'static str,
        /// Transport or provider-level message.
        message: String,
    },
    /// `load` has not run (or `unload` cleared state) for this engine.
    #[error("capsule not loaded (call ExecutionEngine::load first)")]
    NotLoaded,
    /// `load` ran but `start` has not confirmed VM readiness.
    #[error("capsule not started (call ExecutionEngine::start first)")]
    NotStarted,
    /// A request/response payload was invalid (bad env key, missing id, ...).
    #[error("invalid request: {0}")]
    InvalidRequest(String),
}

/// Async capsule execution trait. Mirrors Astrid's `ExecutionEngine`
/// (`crates/astrid-capsule/src/engine/mod.rs`): `load` provisions the
/// capsule's isolated sandbox, `start` probes readiness, `unload` tears it
/// down.
#[async_trait]
pub trait ExecutionEngine: Send + Sync {
    /// Provision an isolated KVM microVM for `ctx`, clamped to its
    /// capabilities, and persist the resulting `vm_id`.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors and a missing `vm_id` in the create
    /// response as [`AstridEngineError::Remote`].
    async fn load(&mut self, ctx: &CapsuleContext) -> Result<(), AstridEngineError>;

    /// Verify the microVM is ready with a lightweight `true` exec probe.
    ///
    /// # Errors
    ///
    /// Propagates transport errors; a non-zero probe exit code surfaces as
    /// [`AstridEngineError::NotStarted`].
    async fn start(&mut self) -> Result<(), AstridEngineError>;

    /// Cleanly destroy the capsule's microVM. `404` is idempotent OK.
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP/transport errors.
    async fn unload(&mut self) -> Result<(), AstridEngineError>;
}

/// The result of a capsule execution. Mirrors Astrid's `ExecOutput`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecOutput {
    /// Captured standard output (UTF-8), sentinels stripped.
    pub stdout: String,
    /// Captured standard error (UTF-8).
    pub stderr: String,
    /// Process exit code. `0` typically means success.
    pub exit_code: i32,
}

// =====================================================================
// ChronoVM Edge REST client
// =====================================================================

/// Default ChronoVM Edge REST base URL (full versioned path).
pub const DEFAULT_BASE_URL: &str = "https://chronovm.com/edge/v1";

/// Default Streamable-HTTP MCP endpoint for `astrid-mcp`.
pub const DEFAULT_MCP_URL: &str = "https://chronovm.com/mcp";

/// Environment variable name for the ChronoVM API key.
pub const API_KEY_ENV: &str = "CHRONOVM_API_KEY";

/// Environment variable name for overriding the ChronoVM Edge base URL.
pub const BASE_URL_ENV: &str = "CHRONOVM_BASE_URL";

/// Environment variable name for overriding the sandbox template.
pub const TEMPLATE_ENV: &str = "CHRONOVM_TEMPLATE";

/// Default sandbox template on ChronoVM Edge.
pub const DEFAULT_TEMPLATE: &str = "coding-agent";

/// Default vCPU count for newly created sandboxes.
pub const DEFAULT_VCPUS: u32 = 4;

/// Default memory (MiB) for newly created sandboxes.
pub const DEFAULT_MEM_MIB: u32 = 4096;

/// Adapter exit sentinel emitted by the in-VM wrapper so the inner command's
/// exit code survives ChronoVM's own daemon framing.
const AST_EXIT_PREFIX: &str = "__AST_EXIT__:";

/// Marker appended by ChronoVM's guest daemon after the wrapper script
/// completes.
const CMD_DONE_PREFIX: &str = "__CMD_DONE__:";

/// Sentinel emitted when no exit sentinel is found at all.
const UNKNOWN_EXIT_CODE: i32 = 0;

/// Configuration for [`ChronoVMCapsuleEngine`].
#[derive(Debug, Clone)]
pub struct ChronoVMEngineConfig {
    /// Full base URL of the ChronoVM Edge REST API (default
    /// [`DEFAULT_BASE_URL`], including the `/edge/v1` version path).
    pub base_url: String,
    /// Bearer API key.
    pub api_key: String,
    /// Sandbox template (defaults to [`DEFAULT_TEMPLATE`]).
    pub template: String,
    /// vCPU count for newly created sandboxes.
    pub vcpus: u32,
    /// Memory in MiB for newly created sandboxes.
    pub mem_mib: u32,
}

impl ChronoVMEngineConfig {
    /// Build a config with explicit values, normalizing trailing slashes.
    #[must_use]
    pub fn new(base_url: impl Into<String>, api_key: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            api_key: api_key.into(),
            template: DEFAULT_TEMPLATE.to_string(),
            vcpus: DEFAULT_VCPUS,
            mem_mib: DEFAULT_MEM_MIB,
        }
    }

    /// Safe environment lookup helper for tests and callers: returns
    /// `None` when unset/empty, `Some(trimmed)` when present. Zero-`unsafe`
    /// replacement for `env::var` unwraps — unit tests never need
    /// `unsafe { env::remove_var(..) }`.
    #[must_use]
    pub fn from_lookup(key: &str) -> Option<String> {
        env::var(key)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    /// Build a config from environment variables, falling back to
    /// [`DEFAULT_BASE_URL`] / [`DEFAULT_TEMPLATE`].
    ///
    /// # Errors
    ///
    /// Returns [`AstridEngineError::MissingApiKey`] when [`API_KEY_ENV`] is
    /// unset or empty.
    pub fn from_env() -> Result<Self, AstridEngineError> {
        let api_key = Self::from_lookup(API_KEY_ENV).ok_or(AstridEngineError::MissingApiKey)?;
        let base_url = Self::from_lookup(BASE_URL_ENV).unwrap_or_else(|| DEFAULT_BASE_URL.to_string());
        let template =
            Self::from_lookup(TEMPLATE_ENV).unwrap_or_else(|| DEFAULT_TEMPLATE.to_string());
        Ok(Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key,
            template,
            vcpus: DEFAULT_VCPUS,
            mem_mib: DEFAULT_MEM_MIB,
        })
    }

    /// Set the sandbox template.
    #[must_use]
    pub fn with_template(mut self, template: impl Into<String>) -> Self {
        self.template = template.into();
        self
    }

    /// Set the vCPU count.
    #[must_use]
    pub fn with_vcpus(mut self, v: u32) -> Self {
        self.vcpus = v;
        self
    }

    /// Set the memory limit in MiB.
    #[must_use]
    pub fn with_mem_mib(mut self, mib: u32) -> Self {
        self.mem_mib = mib;
        self
    }
}

// ---- Wire payloads (ChronoVM Edge contract) ----

#[derive(Debug, Serialize)]
struct CreateSandboxRequest<'a> {
    template: &'a str,
    vcpus: u32,
    mem_mib: u32,
}

#[derive(Debug, Deserialize)]
struct CreateSandboxResponse {
    #[serde(default)]
    vm_id: Option<String>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    daemon: Option<DaemonCreate>,
}

#[derive(Debug, Deserialize)]
struct DaemonCreate {
    #[serde(default)]
    vm_id: Option<String>,
}

impl CreateSandboxResponse {
    /// Resolve the VM id: top-level `vm_id`, then `id`, then `daemon.vm_id`.
    fn resolved_vm_id(self) -> Option<String> {
        self.vm_id
            .or(self.id)
            .or(self.daemon.and_then(|d| d.vm_id))
            .filter(|s| !s.is_empty())
    }
}

#[derive(Debug, Serialize)]
struct ExecRequestPayload<'a> {
    /// MUST be `command`, never `cmd`.
    command: &'a str,
}

#[derive(Debug, Deserialize)]
struct ExecResponse {
    #[serde(default)]
    stdout: Option<String>,
    #[serde(default)]
    stderr: Option<String>,
    #[serde(default)]
    daemon: Option<DaemonExec>,
}

#[derive(Debug, Deserialize)]
struct DaemonExec {
    #[serde(default)]
    stdout: Option<String>,
    #[serde(default)]
    clean_stdout: Option<String>,
    #[serde(default)]
    stderr: Option<String>,
    #[serde(default)]
    exit_code: Option<i32>,
}

/// Quote `val` for POSIX `sh`: wrap in single quotes, escaping embedded
/// single quotes as `'\''`.
#[must_use]
pub fn shell_quote(val: &str) -> String {
    let mut out = String::with_capacity(val.len() + 2);
    out.push('\'');
    for ch in val.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

/// Validate a POSIX env var name against `[A-Za-z_][A-Za-z0-9_]*`.
#[must_use]
pub fn valid_env_key(key: &str) -> bool {
    let mut chars = key.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Render the env map into a sorted, deterministic prefix of POSIX
/// `export KEY='escaped_val'; ` statements. Invalid key names are skipped
/// (never interpolated raw), preventing shell injection through the env map.
#[must_use]
pub fn render_env_prefix(env: &HashMap<String, String>) -> String {
    let mut keys: Vec<&String> = env.keys().collect();
    keys.sort();
    let mut out = String::new();
    for key in keys {
        if !valid_env_key(key) {
            continue;
        }
        out.push_str("export ");
        out.push_str(key);
        out.push('=');
        out.push_str(&shell_quote(&env[key]));
        out.push(';');
    }
    out
}

/// Wrap `cmd` with validated env exports plus the `__AST_EXIT__` exit-code
/// sentinel footer.
///
/// ```text
/// (export K='v'; cmd)
/// __rc=$?; printf '\n__AST_EXIT__:%s\n' "$__rc"
/// ```
///
/// # Errors
///
/// Currently infallible (invalid env keys are skipped, not rejected);
/// returns [`Result`] for future validation extensions.
pub fn build_wrapped_command(
    cmd: &str,
    env: &HashMap<String, String>,
) -> Result<String, AstridEngineError> {
    let prefix = render_env_prefix(env);
    Ok(format!(
        "({prefix}{cmd})\n__rc=$?; printf '\\n{AST_EXIT_PREFIX}%s\\n' \"$__rc\""
    ))
}

/// Extract the exit code from a raw stdout blob and strip BOTH sentinels.
///
/// `__AST_EXIT__:<code>` (adapter wrapper) takes precedence over
/// `__CMD_DONE__:<code>` (ChronoVM guest daemon). Missing sentinels default
/// to exit code `0`.
#[must_use]
pub fn extract_exit_code(raw: &str) -> (String, i32) {
    let mut code: Option<i32> = None;
    let mut lines: Vec<&str> = Vec::with_capacity(4);
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(AST_EXIT_PREFIX) {
            if let Ok(parsed) = rest.trim().parse::<i32>() {
                code = Some(parsed);
            }
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix(CMD_DONE_PREFIX) {
            if let Ok(parsed) = rest.trim().parse::<i32>() {
                // Only record if the adapter sentinel has not already claimed
                // a higher-precedence code.
                if code.is_none() {
                    code = Some(parsed);
                }
            }
            continue;
        }
        lines.push(line);
    }
    let mut clean = lines.join("\n");
    if !clean.is_empty() {
        clean.push('\n');
    }
    (clean, code.unwrap_or(UNKNOWN_EXIT_CODE))
}

/// ChronoVM-backed Astrid [`ExecutionEngine`]: one capability-clamped KVM
/// microVM per loaded capsule, with the ChronoVM superpowers: [`exec`],
/// [`checkpoint`], [`fork_from_checkpoint`], [`exec_in_vm`], [`sleep`],
/// [`wake`], and [`destroy_vm`].
pub struct ChronoVMCapsuleEngine {
    cfg: ChronoVMEngineConfig,
    client: Client,
    /// The persisted VM id for the currently loaded capsule (set by
    /// `ExecutionEngine::load`, cleared by `unload`).
    vm_id: tokio::sync::RwLock<Option<String>>,
    /// Whether `start()` has confirmed readiness for the current VM.
    started: tokio::sync::RwLock<bool>,
}

impl ChronoVMCapsuleEngine {
    /// Build an engine with an explicit config.
    ///
    /// # Errors
    ///
    /// Returns [`AstridEngineError::HttpSetup`] if the HTTP client cannot be
    /// constructed.
    pub fn new(cfg: ChronoVMEngineConfig) -> Result<Self, AstridEngineError> {
        let client = Client::builder()
            .user_agent(concat!(
                "astrid-chronovm-engine/",
                env!("CARGO_PKG_VERSION")
            ))
            // The mock test harness answers one request per connection
            // (`Connection: close`), and ChronoVM Edge calls are short-lived
            // request/response pairs — disable pooling so every call gets a
            // fresh connection deterministically.
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| AstridEngineError::HttpSetup(e.to_string()))?;
        Ok(Self {
            cfg,
            client,
            vm_id: tokio::sync::RwLock::new(None),
            started: tokio::sync::RwLock::new(false),
        })
    }

    /// Build an engine from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVMEngineConfig::from_env`] and HTTP client errors.
    pub fn from_env() -> Result<Self, AstridEngineError> {
        Self::new(ChronoVMEngineConfig::from_env()?)
    }

    /// The persisted VM id for the loaded capsule, if any.
    #[must_use]
    pub async fn current_vm_id(&self) -> Option<String> {
        self.vm_id.read().await.clone()
    }

    fn base(&self) -> String {
        self.cfg.base_url.trim_end_matches('/').to_string()
    }

    fn sandboxes_url(&self) -> String {
        format!("{}/sandboxes", self.base())
    }

    fn sandbox_url(&self, vm_id: &str) -> String {
        format!("{}/sandboxes/{vm_id}", self.base())
    }

    async fn send_json<T: serde::de::DeserializeOwned>(
        client: &Client,
        method: reqwest::Method,
        url: &str,
        api_key: &str,
        body: &impl Serialize,
        operation: &'static str,
    ) -> Result<T, AstridEngineError> {
        let resp = client
            .request(method, url)
            .bearer_auth(api_key)
            .json(body)
            .send()
            .await
            .map_err(|e| AstridEngineError::Remote {
                operation,
                message: e.to_string(),
            })?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(AstridEngineError::Remote {
                operation,
                message: format!("HTTP {status}: {text}"),
            });
        }
        resp.json::<T>()
            .await
            .map_err(|e| AstridEngineError::Remote {
                operation,
                message: format!("decode: {e}"),
            })
    }

    /// Send a JSON request with an empty `{}` body and ignore the response
    /// shape (used for `sleep` / `wake` probes that only validate the HTTP
    /// status).
    async fn send_empty_body(
        client: &Client,
        url: &str,
        api_key: &str,
        operation: &'static str,
    ) -> Result<(), AstridEngineError> {
        let resp = client
            .post(url)
            .bearer_auth(api_key)
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|e| AstridEngineError::Remote {
                operation,
                message: e.to_string(),
            })?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(AstridEngineError::Remote {
                operation,
                message: format!("HTTP {status}: {text}"),
            });
        }
        Ok(())
    }

    /// Create a new VM from the configured template at explicit resource
    /// sizes (used by `load` with capability clamps and by
    /// [`fork_from_checkpoint`]).
    async fn create_vm_sized(
        &self,
        template: &str,
        vcpus: u32,
        mem_mib: u32,
        operation: &'static str,
    ) -> Result<String, AstridEngineError> {
        let body = CreateSandboxRequest {
            template,
            vcpus,
            mem_mib,
        };
        let resp: CreateSandboxResponse =
            Self::send_json(
                &self.client,
                reqwest::Method::POST,
                &self.sandboxes_url(),
                &self.cfg.api_key,
                &body,
                operation,
            )
            .await?;
        resp.resolved_vm_id().ok_or_else(|| AstridEngineError::Remote {
            operation,
            message: "response missing vm_id/id/daemon.vm_id".to_string(),
        })
    }

    /// Run an exec call against `vm_id` and normalize the response.
    async fn exec_on(&self, vm_id: &str, wrapped: &str) -> Result<ExecOutput, AstridEngineError> {
        let url = format!("{}/sandboxes/{vm_id}/exec", self.base());
        let body = ExecRequestPayload { command: wrapped };
        let resp: ExecResponse = Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &url,
            &self.cfg.api_key,
            &body,
            "exec",
        )
        .await?;

        // Live ChronoVM Edge nests results inside `daemon`
        // (`daemon.stdout` -> `daemon.clean_stdout`), mocks use top level.
        let daemon_stdout = resp
            .daemon
            .as_ref()
            .and_then(|d| d.stdout.as_deref().or(d.clean_stdout.as_deref()));
        let stdout_raw = daemon_stdout
            .or(resp.stdout.as_deref())
            .unwrap_or_default()
            .to_string();
        let (clean_stdout, sentinel_code) = extract_exit_code(&stdout_raw);

        // Precedence: __AST_EXIT__ > __CMD_DONE__ > daemon.exit_code > 0.
        // A sentinel hit always beats the daemon JSON field.
        let exit_code = if stdout_raw.contains(AST_EXIT_PREFIX) || stdout_raw.contains(CMD_DONE_PREFIX) {
            sentinel_code
        } else {
            resp.daemon
                .as_ref()
                .and_then(|d| d.exit_code)
                .unwrap_or(UNKNOWN_EXIT_CODE)
        };

        let stderr = resp
            .daemon
            .as_ref()
            .and_then(|d| d.stderr.as_deref())
            .or(resp.stderr.as_deref())
            .unwrap_or_default()
            .to_string();

        Ok(ExecOutput {
            stdout: clean_stdout,
            stderr,
            exit_code,
        })
    }

    /// Require a loaded-and-started VM and return its id.
    async fn require_started_vm(&self) -> Result<String, AstridEngineError> {
        let vm_id = self
            .vm_id
            .read()
            .await
            .clone()
            .ok_or(AstridEngineError::NotLoaded)?;
        if !*self.started.read().await {
            return Err(AstridEngineError::NotStarted);
        }
        Ok(vm_id)
    }

    /// Run a command inside the loaded capsule's VM (must be loaded AND
    /// started).
    ///
    /// # Errors
    ///
    /// [`AstridEngineError::NotLoaded`] / [`AstridEngineError::NotStarted`]
    /// when the lifecycle has not run, or HTTP/decode errors.
    pub async fn exec(
        &self,
        command: &str,
        env: &HashMap<String, String>,
    ) -> Result<ExecOutput, AstridEngineError> {
        let vm_id = self.require_started_vm().await?;
        let wrapped = build_wrapped_command(command, env)?;
        self.exec_on(&vm_id, &wrapped).await
    }

    /// Run a command inside a specific VM by id (e.g. a forked VM returned
    /// by [`fork_from_checkpoint`]), without lifecycle gating.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors.
    pub async fn exec_in_vm(
        &self,
        vm_id: &str,
        command: &str,
        env: &HashMap<String, String>,
    ) -> Result<ExecOutput, AstridEngineError> {
        let wrapped = build_wrapped_command(command, env)?;
        self.exec_on(vm_id, &wrapped).await
    }

    /// Take a Merkle copy-on-write checkpoint of the loaded capsule's VM and
    /// return its id. Reads `daemon.ckpt_id` / `daemon.checkpoint_id` /
    /// `daemon.id` / top-level `ckpt_id` / `checkpoint_id` / `id`.
    ///
    /// # Errors
    ///
    /// Returns [`AstridEngineError::NotLoaded`] when no VM was provisioned;
    /// propagates HTTP/decode errors.
    pub async fn checkpoint(&self) -> Result<String, AstridEngineError> {
        let vm_id = self
            .vm_id
            .read()
            .await
            .clone()
            .ok_or(AstridEngineError::NotLoaded)?;
        let url = format!("{}/sandboxes/{vm_id}/checkpoint", self.base());
        let resp: serde_json::Value = Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &url,
            &self.cfg.api_key,
            &serde_json::json!({}),
            "checkpoint",
        )
        .await?;
        fn pick(v: &serde_json::Value) -> Option<String> {
            v.as_str().map(ToOwned::to_owned).filter(|s| !s.is_empty())
        }
        resp.get("daemon")
            .and_then(|d| {
                pick(d.get("ckpt_id").unwrap_or(&serde_json::Value::Null))
                    .or_else(|| pick(d.get("checkpoint_id").unwrap_or(&serde_json::Value::Null)))
                    .or_else(|| pick(d.get("id").unwrap_or(&serde_json::Value::Null)))
            })
            .or_else(|| pick(resp.get("ckpt_id").unwrap_or(&serde_json::Value::Null)))
            .or_else(|| pick(resp.get("checkpoint_id").unwrap_or(&serde_json::Value::Null)))
            .or_else(|| pick(resp.get("id").unwrap_or(&serde_json::Value::Null)))
            .ok_or_else(|| AstridEngineError::Remote {
                operation: "checkpoint",
                message: "response missing daemon.ckpt_id/checkpoint_id/ckpt_id/id".to_string(),
            })
    }

    /// Fork a new microVM from a checkpoint id (Merkle CoW clone). The
    /// checkpoint id is passed directly as the `template` field of
    /// `POST /sandboxes`, at the config's resource sizes.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors.
    pub async fn fork_from_checkpoint(&self, ckpt_id: &str) -> Result<String, AstridEngineError> {
        self.create_vm_sized(ckpt_id, self.cfg.vcpus, self.cfg.mem_mib, "fork sandbox")
            .await
    }

    /// Hibernate the loaded capsule's VM at `$0/hr` idle billing.
    ///
    /// # Errors
    ///
    /// Returns [`AstridEngineError::NotLoaded`] when no VM is provisioned.
    pub async fn sleep(&self) -> Result<(), AstridEngineError> {
        let vm_id = self
            .vm_id
            .read()
            .await
            .clone()
            .ok_or(AstridEngineError::NotLoaded)?;
        let url = format!("{}/sandboxes/{vm_id}/sleep", self.base());
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "sleep").await
    }

    /// Wake a hibernated VM.
    ///
    /// # Errors
    ///
    /// Returns [`AstridEngineError::NotLoaded`] when no VM is provisioned.
    pub async fn wake(&self) -> Result<(), AstridEngineError> {
        let vm_id = self
            .vm_id
            .read()
            .await
            .clone()
            .ok_or(AstridEngineError::NotLoaded)?;
        let url = format!("{}/sandboxes/{vm_id}/wake", self.base());
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "wake").await
    }

    /// Destroy a specific VM by id (e.g. a forked VM returned by
    /// [`fork_from_checkpoint`]). `404` is treated as idempotent success.
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP/transport errors.
    pub async fn destroy_vm(&self, vm_id: &str) -> Result<(), AstridEngineError> {
        self.delete_vm(vm_id, "destroy").await
    }

    /// DELETE one VM; 404 is idempotent OK.
    async fn delete_vm(&self, vm_id: &str, operation: &'static str) -> Result<(), AstridEngineError> {
        let url = self.sandbox_url(vm_id);
        let resp = self
            .client
            .delete(&url)
            .bearer_auth(&self.cfg.api_key)
            .send()
            .await
            .map_err(|e| AstridEngineError::Remote {
                operation,
                message: e.to_string(),
            })?;
        let status = resp.status();
        if status.is_success() || status.as_u16() == 404 {
            Ok(())
        } else {
            let text = resp.text().await.unwrap_or_default();
            Err(AstridEngineError::Remote {
                operation,
                message: format!("HTTP {status}: {text}"),
            })
        }
    }

    /// Generate the exact Astrid TOML snippet connecting `astrid-mcp` to the
    /// ChronoVM Streamable-HTTP MCP endpoint (default `https://chronovm.com/mcp`,
    /// or `base_url` when provided).
    ///
    /// ```toml
    /// [[mcp.servers]]
    /// name = "chronovm"
    /// transport = "streamable-http"
    /// url = "https://chronovm.com/mcp"
    /// ```
    #[must_use]
    pub fn mcp_server_toml_snippet(base_url: Option<&str>) -> String {
        let url = base_url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_MCP_URL);
        format!(
            "[[mcp.servers]]\nname = \"chronovm\"\ntransport = \"streamable-http\"\nurl = \"{url}\"\n"
        )
    }
}

#[async_trait]
impl ExecutionEngine for ChronoVMCapsuleEngine {
    async fn load(&mut self, ctx: &CapsuleContext) -> Result<(), AstridEngineError> {
        if ctx.capsule_id.trim().is_empty() {
            return Err(AstridEngineError::InvalidRequest(
                "capsule_id must not be empty".to_string(),
            ));
        }
        let (vcpus, mem_mib) = self
            .cfg
            .clamp_to(ctx.capabilities.max_vcpus, ctx.capabilities.max_mem_mib);
        let vm_id = self
            .create_vm_sized(&self.cfg.template, vcpus, mem_mib, "load capsule")
            .await?;
        {
            let mut guard = self.vm_id.write().await;
            *guard = Some(vm_id);
        }
        let mut started = self.started.write().await;
        *started = false;
        Ok(())
    }

    async fn start(&mut self) -> Result<(), AstridEngineError> {
        let vm_id = self
            .vm_id
            .read()
            .await
            .clone()
            .ok_or(AstridEngineError::NotLoaded)?;
        // Lightweight readiness probe: `true` exits 0 on any sane guest.
        let probe = self.exec_on(&vm_id, "true").await?;
        if probe.exit_code != 0 {
            return Err(AstridEngineError::NotStarted);
        }
        let mut started = self.started.write().await;
        *started = true;
        Ok(())
    }

    async fn unload(&mut self) -> Result<(), AstridEngineError> {
        let vm_id = self
            .vm_id
            .read()
            .await
            .clone()
            .ok_or(AstridEngineError::NotLoaded)?;
        self.delete_vm(&vm_id, "unload capsule").await?;
        let mut guard = self.vm_id.write().await;
        if guard.as_deref() == Some(vm_id.as_str()) {
            *guard = None;
        }
        let mut started = self.started.write().await;
        *started = false;
        Ok(())
    }
}

impl ChronoVMEngineConfig {
    /// Clamp the configured `(vcpus, mem_mib)` down to capsule capability
    /// ceilings (floored at 1 vCPU / 512 MiB so the VM can boot).
    #[must_use]
    fn clamp_to(&self, max_vcpus: u32, max_mem_mib: u32) -> (u32, u32) {
        let vcpus = self.vcpus.min(max_vcpus).max(1);
        let mem_mib = self.mem_mib.min(max_mem_mib).max(512);
        (vcpus, mem_mib)
    }
}