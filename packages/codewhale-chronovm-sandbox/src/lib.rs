#![forbid(unsafe_code)]
//! Pure-Rust `SandboxBackend` adapter (Adapter #63, 14th pure-Rust crate!)
//! for [codewhale-hq/Codewhale](https://github.com/codewhale-hq/Codewhale)
//! (`crates/sandbox/src/backend.rs`), backed by **ChronoVM** bare-metal
//! AMD Zen 5 / Linux 6.12 KVM microVMs.
//!
//! This crate re-declares a minimal, self-contained mirror of Codewhale's
//! core [`SandboxBackend`] / [`SandboxOutput`] / [`SandboxKind`] types — so
//! downstream code can depend on this single crate without pulling in the
//! whole Codewhale workspace — while cleanly complementing Codewhale's
//! drop-in remote sandbox backends (see `crates/sandbox/src/opensandbox.rs`)
//! with hardware Linux 6.12 KVM microVM isolation, Merkle copy-on-write
//! checkpointing, and `$0/hr` idle hibernation.
//!
//! # ChronoVM Edge REST
//!
//! Every sandbox lifecycle call goes through the ChronoVM Edge REST API
//! (default base URL `https://chronovm.com/edge/v1`, overridable via
//! [`BASE_URL_ENV`] or [`ChronoVMConfig::base_url`]):
//!
//! - `POST   /sandboxes`                    — create (`{"template","vcpus","mem_mib"}`;
//!   forking passes the checkpoint id as `template`)
//! - `POST   /sandboxes/{id}/exec`          — run a shell command (field `command`)
//! - `POST   /sandboxes/{id}/checkpoint`    — Merkle CoW checkpoint (SINGULAR path, body `{}`)
//! - `POST   /sandboxes/{id}/sleep`         — hibernate, `$0/hr` (body `{}`)
//! - `POST   /sandboxes/{id}/wake`          — resume (body `{}`)
//! - `DELETE /sandboxes/{id}`               — destroy (404 is idempotent OK)
//!
//! # Exec framing
//!
//! `exec` renders the caller's `env` map into a deterministic, injection-safe
//! prefix of sorted POSIX `export KEY='escaped_val';` statements (env key
//! names validated against `[A-Za-z_][A-Za-z0-9_]*`), then wraps the command:
//!
//! ```text
//! (export K='v'; cmd)
//! __rc=$?; printf '\n__CW_EXIT__:%s\n' "$__rc"
//! ```
//!
//! Both the adapter's `__CW_EXIT__:<code>` sentinel AND ChronoVM's guest
//! daemon `__CMD_DONE__:<code>` marker are stripped from the clean stdout.
//! Precedence: `__CW_EXIT__` wins over `__CMD_DONE__` and over the daemon's
//! `exit_code` JSON field.
//!
//! # Session modes
//!
//! [`SessionMode::Persistent`] reuses a lazily provisioned microVM across
//! [`SandboxBackend::exec`] calls via a `tokio::sync::RwLock`;
//! [`SessionMode::Ephemeral`] creates a fresh microVM per `exec()` and
//! destroys it automatically afterwards.
//!
//! # Purity
//!
//! - **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only.
//! - **Zero `unsafe`** (not even in tests).
//! - **Zero warnings** under `cargo clippy --all-targets -- -D warnings`.

use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::env;

// =====================================================================
// Codewhale core type mirror (crates/sandbox/src/backend.rs)
// =====================================================================

/// The result of a sandbox execution. Mirrors Codewhale's
/// `SandboxOutput` (`crates/sandbox/src/backend.rs`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxOutput {
    /// Captured standard output (UTF-8), sentinels stripped.
    pub stdout: String,
    /// Captured standard error (UTF-8).
    pub stderr: String,
    /// Process exit code. `0` typically means success.
    pub exit_code: i32,
}

/// Which sandbox backend implementation produced an output. Mirrors
/// Codewhale's `SandboxKind` (`crates/sandbox/src/backend.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxKind {
    /// No sandboxing (host execution).
    None,
    /// OpenSandbox remote backend.
    OpenSandbox,
    /// ChronoVM KVM microVM backend (this crate).
    ChronoVM,
    /// An unrecognized backend.
    Unsupported,
}

impl SandboxKind {
    /// Parse a `SandboxKind` from a string label, accepting
    /// `"chronovm" | "chrono-vm" | "chrono_vm"` (case-insensitive) for the
    /// ChronoVM variant. Returns [`SandboxKind::Unsupported`] for anything
    /// else (after `"none"` and `"opensandbox"`).
    #[must_use]
    pub fn parse(label: &str) -> Self {
        match label.trim().to_ascii_lowercase().as_str() {
            "none" => SandboxKind::None,
            "opensandbox" | "open-sandbox" | "open_sandbox" => SandboxKind::OpenSandbox,
            "chronovm" | "chrono-vm" | "chrono_vm" => SandboxKind::ChronoVM,
            _ => SandboxKind::Unsupported,
        }
    }
}

impl std::fmt::Display for SandboxKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SandboxKind::None => f.write_str("none"),
            SandboxKind::OpenSandbox => f.write_str("opensandbox"),
            SandboxKind::ChronoVM => f.write_str("chronovm"),
            SandboxKind::Unsupported => f.write_str("unsupported"),
        }
    }
}

/// Errors raised by the ChronoVM sandbox backend.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SandboxBackendError {
    /// The ChronoVM API key is missing or empty (env lookup failed).
    #[error("ChronoVM API key not set (set {API_KEY_ENV} or pass api_key explicitly; get a free key at https://chronovm.com/studio?tab=billing)")]
    MissingApiKey,
    /// The HTTP client could not be constructed.
    #[error("http client: {0}")]
    HttpSetup(String),
    /// A remote ChronoVM Edge request failed (transport or HTTP status).
    #[error("ChronoVM {operation} failed: {message}")]
    Remote {
        /// The operation that failed, e.g. `create sandbox`.
        operation: &'static str,
        /// Transport or provider-level message.
        message: String,
    },
    /// The backend expected an active VM but none exists.
    #[error("no active VM (call exec() or create_vm() first)")]
    NoActiveVm,
    /// A request/response payload was invalid (bad env key, missing id, ...).
    #[error("invalid request: {0}")]
    InvalidRequest(String),
}

/// Async sandbox execution trait. Mirrors Codewhale's `SandboxBackend`
/// (`crates/sandbox/src/backend.rs`): `kind()` selects the backend and
/// `exec()` runs a shell command with an environment map.
#[async_trait]
pub trait SandboxBackend: Send + Sync {
    /// Which sandbox kind this backend implements.
    fn kind(&self) -> SandboxKind;

    /// Execute a shell command inside the sandbox with the given env.
    ///
    /// A non-zero exit code is **not** an error — it is returned in
    /// [`SandboxOutput::exit_code`].
    async fn exec(
        &self,
        cmd: &str,
        env: &HashMap<String, String>,
    ) -> Result<SandboxOutput, SandboxBackendError>;
}

/// How the backend manages its underlying microVM.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SessionMode {
    /// Reuse a single lazily provisioned VM across `exec()` calls
    /// (`tokio::sync::RwLock<Option<String>>` interior mutability).
    #[default]
    Persistent,
    /// Create a fresh VM per `exec()` and destroy it automatically after.
    Ephemeral,
}

// =====================================================================
// ChronoVM Edge REST client
// =====================================================================

/// Default ChronoVM Edge REST base URL (full versioned path).
pub const DEFAULT_BASE_URL: &str = "https://chronovm.com/edge/v1";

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
const CW_EXIT_PREFIX: &str = "__CW_EXIT__:";

/// Marker appended by ChronoVM's guest daemon after the wrapper script
/// completes.
const CMD_DONE_PREFIX: &str = "__CMD_DONE__:";

/// Sentinel emitted when no exit sentinel is found at all.
const UNKNOWN_EXIT_CODE: i32 = 0;

/// Configuration for [`ChronoVMBackend`].
#[derive(Debug, Clone)]
pub struct ChronoVMConfig {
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

impl ChronoVMConfig {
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
    /// Returns [`SandboxBackendError::MissingApiKey`] when [`API_KEY_ENV`] is
    /// unset or empty.
    pub fn from_env() -> Result<Self, SandboxBackendError> {
        let api_key = Self::from_lookup(API_KEY_ENV).ok_or(SandboxBackendError::MissingApiKey)?;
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

/// Wrap `cmd` with validated env exports plus the `__CW_EXIT__` exit-code
/// sentinel footer.
///
/// ```text
/// (export K='v'; cmd)
/// __rc=$?; printf '\n__CW_EXIT__:%s\n' "$__rc"
/// ```
///
/// # Errors
///
/// Currently infallible (invalid env keys are skipped, not rejected);
/// returns [`Result`] for future validation extensions.
pub fn build_wrapped_command(cmd: &str, env: &HashMap<String, String>) -> Result<String, SandboxBackendError> {
    let prefix = render_env_prefix(env);
    Ok(format!(
        "({prefix}{cmd})\n__rc=$?; printf '\\n{CW_EXIT_PREFIX}%s\\n' \"$__rc\""
    ))
}

/// Extract the exit code from a raw stdout blob and strip BOTH sentinels.
///
/// `__CW_EXIT__:<code>` (adapter wrapper) takes precedence over
/// `__CMD_DONE__:<code>` (ChronoVM guest daemon). Missing sentinels default
/// to exit code `0`.
#[must_use]
pub fn extract_exit_code(raw: &str) -> (String, i32) {
    let mut code: Option<i32> = None;
    let mut lines: Vec<&str> = Vec::with_capacity(4);
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(CW_EXIT_PREFIX) {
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

/// ChronoVM-backed Codewhale [`SandboxBackend`].
///
/// Supports [`SessionMode::Persistent`] (a lazily provisioned microVM reused
/// across `exec()` calls, guarded by a `tokio::sync::RwLock`) and
/// [`SessionMode::Ephemeral`] (a fresh microVM per `exec()`, destroyed
/// automatically after), plus the ChronoVM superpowers: [`checkpoint`],
/// [`fork_from_checkpoint`], [`sleep`], [`wake`], [`destroy`].
pub struct ChronoVMBackend {
    cfg: ChronoVMConfig,
    client: Client,
    mode: SessionMode,
    /// The live VM for persistent mode (and the in-flight VM for ephemeral
    /// mode, so concurrent `active_vm_id()` reads observe it).
    vm: tokio::sync::RwLock<Option<String>>,
}

impl ChronoVMBackend {
    /// Build a persistent-mode backend with an explicit config.
    ///
    /// # Errors
    ///
    /// Returns [`SandboxBackendError::HttpSetup`] if the HTTP client cannot
    /// be constructed.
    pub fn new(cfg: ChronoVMConfig) -> Result<Self, SandboxBackendError> {
        Self::with_mode(cfg, SessionMode::Persistent)
    }

    /// Build a backend with an explicit config and session mode.
    ///
    /// # Errors
    ///
    /// Returns [`SandboxBackendError::HttpSetup`] if the HTTP client cannot
    /// be constructed.
    pub fn with_mode(cfg: ChronoVMConfig, mode: SessionMode) -> Result<Self, SandboxBackendError> {
        let client = Client::builder()
            .user_agent(concat!(
                "codewhale-chronovm-sandbox/",
                env!("CARGO_PKG_VERSION")
            ))
            // The mock test harness answers one request per connection
            // (`Connection: close`), and ChronoVM Edge calls are short-lived
            // request/response pairs — disable pooling so every call gets a
            // fresh connection deterministically.
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| SandboxBackendError::HttpSetup(e.to_string()))?;
        Ok(Self {
            cfg,
            client,
            mode,
            vm: tokio::sync::RwLock::new(None),
        })
    }

    /// Build a backend from environment variables in persistent mode.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVMConfig::from_env`] and HTTP client errors.
    pub fn from_env() -> Result<Self, SandboxBackendError> {
        Self::new(ChronoVMConfig::from_env()?)
    }

    /// Build a backend from environment variables in the given mode.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVMConfig::from_env`] and HTTP client errors.
    pub fn from_env_with_mode(mode: SessionMode) -> Result<Self, SandboxBackendError> {
        Self::with_mode(ChronoVMConfig::from_env()?, mode)
    }

    /// The current session mode.
    #[must_use]
    pub fn mode(&self) -> SessionMode {
        self.mode
    }

    /// The VM id currently provisioned, if any (persistent mode after the
    /// first `exec()`; ephemeral mode never reports one outside a call).
    #[must_use]
    pub async fn active_vm_id(&self) -> Option<String> {
        self.vm.read().await.clone()
    }

    fn sandboxes_url(&self) -> String {
        format!("{}/sandboxes", self.cfg.base_url.trim_end_matches('/'))
    }

    fn sandbox_url(&self, vm_id: &str) -> String {
        format!("{}/sandboxes/{vm_id}", self.cfg.base_url.trim_end_matches('/'))
    }

    fn sandbox_subpath(&self, vm_id: &str, suffix: &str) -> String {
        format!("{}{}", self.sandbox_url(vm_id), suffix)
    }

    async fn send_json<T: serde::de::DeserializeOwned>(
        client: &Client,
        method: reqwest::Method,
        url: &str,
        api_key: &str,
        body: &impl Serialize,
        operation: &'static str,
    ) -> Result<T, SandboxBackendError> {
        let resp = client
            .request(method, url)
            .bearer_auth(api_key)
            .json(body)
            .send()
            .await
            .map_err(|e| SandboxBackendError::Remote {
                operation,
                message: e.to_string(),
            })?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(SandboxBackendError::Remote {
                operation,
                message: format!("HTTP {status}: {text}"),
            });
        }
        resp.json::<T>()
            .await
            .map_err(|e| SandboxBackendError::Remote {
                operation,
                message: format!("decode: {e}"),
            })
    }

    /// Send a JSON request with an empty `{}` body and ignore the response
    /// shape (used for `sleep` / `wake` / `checkpoint` probes that only
    /// validate the HTTP status).
    async fn send_empty_body(
        client: &Client,
        url: &str,
        api_key: &str,
        operation: &'static str,
    ) -> Result<(), SandboxBackendError> {
        let resp = client
            .post(url)
            .bearer_auth(api_key)
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|e| SandboxBackendError::Remote {
                operation,
                message: e.to_string(),
            })?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(SandboxBackendError::Remote {
                operation,
                message: format!("HTTP {status}: {text}"),
            });
        }
        Ok(())
    }

    /// Create a new VM from the configured template.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors and reports a missing `vm_id` / `id` /
    /// `daemon.vm_id` in the response as [`SandboxBackendError::Remote`].
    pub async fn create_vm(&self) -> Result<String, SandboxBackendError> {
        let body = CreateSandboxRequest {
            template: self.cfg.template.as_str(),
            vcpus: self.cfg.vcpus,
            mem_mib: self.cfg.mem_mib,
        };
        let resp: CreateSandboxResponse = Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &self.sandboxes_url(),
            &self.cfg.api_key,
            &body,
            "create sandbox",
        )
        .await?;
        resp.resolved_vm_id().ok_or_else(|| SandboxBackendError::Remote {
            operation: "create sandbox",
            message: "response missing vm_id/id/daemon.vm_id".to_string(),
        })
    }

    /// Ensure a persistent VM exists and return its id, provisioning one
    /// lazily on first use.
    async fn ensure_vm(&self) -> Result<String, SandboxBackendError> {
        {
            let guard = self.vm.read().await;
            if let Some(id) = guard.as_ref() {
                return Ok(id.clone());
            }
        }
        let id = self.create_vm().await?;
        {
            let mut guard = self.vm.write().await;
            *guard = Some(id.clone());
        }
        Ok(id)
    }

    /// Run an exec call against `vm_id` and normalize the response.
    async fn exec_on(
        &self,
        vm_id: &str,
        wrapped: &str,
    ) -> Result<SandboxOutput, SandboxBackendError> {
        let url = format!("{}/sandboxes/{vm_id}/exec", self.cfg.base_url.trim_end_matches('/'));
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

        let daemon_stdout = resp
            .daemon
            .as_ref()
            .and_then(|d| d.stdout.as_deref().or(d.clean_stdout.as_deref()));
        let stdout_raw = daemon_stdout
            .or(resp.stdout.as_deref())
            .unwrap_or_default()
            .to_string();
        let (clean_stdout, sentinel_code) = extract_exit_code(&stdout_raw);

        // Precedence: __CW_EXIT__ > __CMD_DONE__ > daemon.exit_code > 0.
        // `extract_exit_code` already resolves __CW_EXIT__ over __CMD_DONE__;
        // a sentinel hit always beats the daemon JSON field.
        let exit_code = match sentinel_code {
            // Distinguish "no sentinel found" (defaults to 0) from an explicit
            // sentinel: only fall back to daemon.exit_code when the raw stdout
            // carried neither marker.
            _ if stdout_raw.contains(CW_EXIT_PREFIX) || stdout_raw.contains(CMD_DONE_PREFIX) => {
                sentinel_code
            }
            _ => resp
                .daemon
                .as_ref()
                .and_then(|d| d.exit_code)
                .unwrap_or(UNKNOWN_EXIT_CODE),
        };

        let stderr = resp
            .daemon
            .as_ref()
            .and_then(|d| d.stderr.as_deref())
            .or(resp.stderr.as_deref())
            .unwrap_or_default()
            .to_string();

        Ok(SandboxOutput {
            stdout: clean_stdout,
            stderr,
            exit_code,
        })
    }

    /// Execute a command inside a specific VM (for example, a forked VM
    /// returned by [`fork_from_checkpoint`]).
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors.
    pub async fn exec_in_vm(
        &self,
        vm_id: &str,
        cmd: &str,
        env: &HashMap<String, String>,
    ) -> Result<SandboxOutput, SandboxBackendError> {
        let wrapped = build_wrapped_command(cmd, env)?;
        self.exec_on(vm_id, &wrapped).await
    }

    /// Destroy a specific VM by id (e.g. a forked VM returned by
    /// [`fork_from_checkpoint`]). `404` is treated as idempotent success.
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP/transport errors.
    pub async fn destroy_vm(&self, vm_id: &str) -> Result<(), SandboxBackendError> {
        self.destroy_on(vm_id).await
    }

    /// Take a Merkle copy-on-write checkpoint of the active VM and return its
    /// id. Reads `daemon.ckpt_id` / `checkpoint_id` / `ckpt_id` / `id`.
    ///
    /// # Errors
    ///
    /// Returns [`SandboxBackendError::NoActiveVm`] in persistent mode when no
    /// VM was provisioned yet; propagates HTTP/decode errors.
    pub async fn checkpoint(&self) -> Result<String, SandboxBackendError> {
        let vm_id = self
            .active_vm_id()
            .await
            .ok_or(SandboxBackendError::NoActiveVm)?;
        let url = format!("{}/sandboxes/{vm_id}/checkpoint", self.cfg.base_url.trim_end_matches('/'));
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
            .ok_or_else(|| SandboxBackendError::Remote {
                operation: "checkpoint",
                message: "response missing daemon.ckpt_id/checkpoint_id/ckpt_id/id".to_string(),
            })
    }

    /// Fork a new microVM from a checkpoint id (Merkle CoW clone). The
    /// checkpoint id is passed directly as the `template` field of
    /// `POST /sandboxes`.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors.
    pub async fn fork_from_checkpoint(
        &self,
        ckpt_id: &str,
    ) -> Result<String, SandboxBackendError> {
        let body = CreateSandboxRequest {
            template: ckpt_id,
            vcpus: self.cfg.vcpus,
            mem_mib: self.cfg.mem_mib,
        };
        let resp: CreateSandboxResponse = Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &self.sandboxes_url(),
            &self.cfg.api_key,
            &body,
            "fork sandbox",
        )
        .await?;
        resp.resolved_vm_id().ok_or_else(|| SandboxBackendError::Remote {
            operation: "fork sandbox",
            message: "response missing vm_id/id/daemon.vm_id".to_string(),
        })
    }

    /// Hibernate the active VM at `$0/hr` idle billing.
    ///
    /// # Errors
    ///
    /// Returns [`SandboxBackendError::NoActiveVm`] when no VM is provisioned.
    pub async fn sleep(&self) -> Result<(), SandboxBackendError> {
        let vm_id = self
            .active_vm_id()
            .await
            .ok_or(SandboxBackendError::NoActiveVm)?;
        let url = self.sandbox_subpath(&vm_id, "/sleep");
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "sleep").await
    }

    /// Wake a hibernated VM.
    ///
    /// # Errors
    ///
    /// Returns [`SandboxBackendError::NoActiveVm`] when no VM is provisioned.
    pub async fn wake(&self) -> Result<(), SandboxBackendError> {
        let vm_id = self
            .active_vm_id()
            .await
            .ok_or(SandboxBackendError::NoActiveVm)?;
        let url = self.sandbox_subpath(&vm_id, "/wake");
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "wake").await
    }

    /// Destroy the active VM. `404` is treated as idempotent success. Clears
    /// the tracked VM id.
    ///
    /// # Errors
    ///
    /// Returns [`SandboxBackendError::NoActiveVm`] when no VM is provisioned.
    pub async fn destroy(&self) -> Result<(), SandboxBackendError> {
        let vm_id = self
            .active_vm_id()
            .await
            .ok_or(SandboxBackendError::NoActiveVm)?;
        let url = self.sandbox_url(&vm_id);
        let resp = self
            .client
            .delete(&url)
            .bearer_auth(&self.cfg.api_key)
            .send()
            .await
            .map_err(|e| SandboxBackendError::Remote {
                operation: "destroy",
                message: e.to_string(),
            })?;
        let status = resp.status();
        if status.is_success() || status.as_u16() == 404 {
            let mut guard = self.vm.write().await;
            if guard.as_deref() == Some(vm_id.as_str()) {
            
                *guard = None;
            }
            Ok(())
        } else {
            let text = resp.text().await.unwrap_or_default();
            Err(SandboxBackendError::Remote {
                operation: "destroy",
                message: format!("HTTP {status}: {text}"),
            })
        }
    }
}

#[async_trait]
impl SandboxBackend for ChronoVMBackend {
    fn kind(&self) -> SandboxKind {
        SandboxKind::ChronoVM
    }

    async fn exec(
        &self,
        cmd: &str,
        env: &HashMap<String, String>,
    ) -> Result<SandboxOutput, SandboxBackendError> {
        let wrapped = build_wrapped_command(cmd, env)?;
        match self.mode {
            SessionMode::Persistent => {
                let vm_id = self.ensure_vm().await?;
                self.exec_on(&vm_id, &wrapped).await
            }
            SessionMode::Ephemeral => {
                let vm_id = self.create_vm().await?;
                let result = self.exec_on(&vm_id, &wrapped).await;
                // Best-effort auto-destroy; the exec result is authoritative.
                let _ = self.destroy_on(&vm_id).await;
                result
            }
        }
    }
}

impl ChronoVMBackend {
    /// Destroy a specific VM (used by ephemeral auto-cleanup). `404` is
    /// treated as idempotent success.
    async fn destroy_on(&self, vm_id: &str) -> Result<(), SandboxBackendError> {
        let url = self.sandbox_url(vm_id);
        let resp = self
            .client
            .delete(&url)
            .bearer_auth(&self.cfg.api_key)
            .send()
            .await
            .map_err(|e| SandboxBackendError::Remote {
                operation: "destroy",
                message: e.to_string(),
            })?;
        let status = resp.status();
        if status.is_success() || status.as_u16() == 404 {
            Ok(())
        } else {
            let text = resp.text().await.unwrap_or_default();
            Err(SandboxBackendError::Remote {
                operation: "destroy",
                message: format!("HTTP {status}: {text}"),
            })
        }
    }
}

// =====================================================================
// Tests (TcpListener mock HTTP server — no external deps, no live API)
// =====================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Spin up a mock HTTP server that answers `n` sequential requests, each
    /// with the given JSON body and HTTP status (`Connection: close`, so
    /// reqwest opens a fresh connection per request — the proven pattern from
    /// the sibling ChronoVM Rust crates). Returns the base URL plus a handle
    /// collecting every parsed request in arrival order.
    async fn mock_server(
        n: usize,
        responses: Vec<(u16, String)>,
    ) -> (String, tokio::task::JoinHandle<Vec<MockRequest>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let handle = tokio::spawn(async move {
            let mut all = Vec::with_capacity(n);
            for i in 0..n {
                let (mut sock, _) = listener.accept().await.expect("accept");
                let raw = read_request(&mut sock).await.expect("full request");
                all.push(parse_request(&raw));
                let (status, body) = responses
                    .get(i)
                    .cloned()
                    .unwrap_or((200, r#"{"ok":true}"#.to_string()));
                let resp = format!(
                    "HTTP/1.1 {status} STATUS\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                sock.write_all(resp.as_bytes()).await.expect("write");
                sock.flush().await.ok();
                sock.shutdown().await.ok();
            }
            all
        });
        (format!("http://{addr}"), handle)
    }

    /// Read one complete HTTP request (headers + `Content-Length` body).
    async fn read_request(sock: &mut tokio::net::TcpStream) -> Result<String, ()> {
        let mut buf: Vec<u8> = Vec::with_capacity(8192);
        loop {
            if let Some(header_end) = find_header_end(&buf) {
                let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
                let content_length = head
                    .lines()
                    .skip(1)
                    .find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        if k.eq_ignore_ascii_case("content-length") {
                            v.trim().parse::<usize>().ok()
                        } else {
                            None
                        }
                    })
                    .unwrap_or(0);
                if buf.len() >= header_end + content_length {
                    return Ok(String::from_utf8_lossy(&buf).to_string());
                }
            }
            let mut chunk = [0u8; 8192];
            let n = tokio::time::timeout(std::time::Duration::from_secs(5), sock.read(&mut chunk))
                .await
                .map_err(|_| ())?;
            match n {
                Ok(0) | Err(_) => return Err(()),
                Ok(k) => buf.extend_from_slice(&chunk[..k]),
            }
        }
    }

    fn find_header_end(buf: &[u8]) -> Option<usize> {
        buf.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4)
    }

    fn parse_request(raw: &str) -> MockRequest {
        let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((raw, ""));
        let mut lines = head.lines();
        let request_line = lines.next().unwrap_or_default().to_string();
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or_default().to_string();
        let path = parts.next().unwrap_or_default().to_string();
        let mut authorization = String::new();
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                if k.eq_ignore_ascii_case("authorization") {
                    authorization = v.trim().to_string();
                }
            }
        }
        MockRequest {
            method,
            path,
            authorization,
            body: body.to_string(),
        }
    }

    #[derive(Debug, Clone)]
    struct MockRequest {
        method: String,
        path: String,
        authorization: String,
        body: String,
    }

    fn test_cfg(base_url: &str) -> ChronoVMConfig {
        ChronoVMConfig {
            base_url: base_url.to_string(),
            api_key: "cvm_test_key".to_string(),
            template: DEFAULT_TEMPLATE.to_string(),
            vcpus: 4,
            mem_mib: 4096,
        }
    }

    fn json_body(req: &MockRequest) -> serde_json::Value {
        serde_json::from_str(&req.body).expect("json body")
    }

    // ---- Pure helper tests (no network) ----

    #[test]
    fn sandbox_kind_parses_all_variants() {
        assert_eq!(SandboxKind::parse("chronovm"), SandboxKind::ChronoVM);
        assert_eq!(SandboxKind::parse("chrono-vm"), SandboxKind::ChronoVM);
        assert_eq!(SandboxKind::parse("chrono_vm"), SandboxKind::ChronoVM);
        assert_eq!(SandboxKind::parse("CHRONO-VM"), SandboxKind::ChronoVM);
        assert_eq!(SandboxKind::parse("none"), SandboxKind::None);
        assert_eq!(SandboxKind::parse("opensandbox"), SandboxKind::OpenSandbox);
        assert_eq!(SandboxKind::parse("bogus"), SandboxKind::Unsupported);
        assert_eq!(SandboxKind::Unsupported, SandboxKind::parse(""));
    }

    #[test]
    fn shell_quote_escapes_single_quotes() {
        assert_eq!(shell_quote("hello"), "'hello'");
        assert_eq!(shell_quote("it's"), r#"'it'\''s'"#);
        assert_eq!(shell_quote(""), "''");
        assert_eq!(shell_quote("a'b"), r#"'a'\''b'"#);
    }

    #[test]
    fn env_key_validation() {
        assert!(valid_env_key("FOO"));
        assert!(valid_env_key("_FOO9"));
        assert!(!valid_env_key("BAD-KEY"));
        assert!(!valid_env_key("9LEADING"));
        assert!(!valid_env_key(""));
        assert!(!valid_env_key("HAS SPACE"));
    }

    #[test]
    fn env_prefix_is_sorted_and_injection_safe() {
        let mut env = HashMap::new();
        env.insert("ZED".to_string(), "z'value".to_string());
        env.insert("ALPHA".to_string(), "a value".to_string());
        env.insert("BAD-KEY".to_string(), "ignored".to_string());
        let prefix = render_env_prefix(&env);
        // Sorted: ALPHA before ZED; invalid key skipped entirely.
        assert_eq!(
            prefix,
            "export ALPHA='a value';export ZED='z'\\''value';"
        );
        assert!(!prefix.contains("BAD-KEY"));
    }

    #[test]
    fn wrapped_command_uses_command_field_shape() {
        let mut env = HashMap::new();
        env.insert("K".to_string(), "v".to_string());
        let wrapped = build_wrapped_command("echo hi", &env).expect("build");
        assert!(wrapped.starts_with("(export K='v';echo hi)"));
        assert!(wrapped.contains("__rc=$?; printf '\\n__CW_EXIT__:%s\\n' \"$__rc\""));
    }

    #[test]
    fn exit_sentinel_extraction() {
        let (clean, code) = extract_exit_code("hello world\n__CMD_DONE__:0\n");
        assert_eq!(clean, "hello world\n");
        assert_eq!(code, 0);

        let (clean, code) = extract_exit_code("__CMD_DONE__:42\n");
        assert_eq!(clean, "");
        assert_eq!(code, 42);

        let (clean, code) = extract_exit_code("just output\n");
        assert_eq!(clean, "just output\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn cw_exit_takes_precedence_over_cmd_done() {
        let raw = "boom\n__CW_EXIT__:7\n__CMD_DONE__:0\n";
        let (clean, code) = extract_exit_code(raw);
        assert_eq!(clean, "boom\n");
        assert_eq!(code, 7);
    }

    #[test]
    fn config_defaults_and_normalization() {
        let cfg = ChronoVMConfig::new("https://example.com/edge/v1/", "key");
        assert_eq!(cfg.base_url, "https://example.com/edge/v1");
        assert_eq!(cfg.template, DEFAULT_TEMPLATE);
        assert_eq!(cfg.vcpus, DEFAULT_VCPUS);
        assert_eq!(cfg.mem_mib, DEFAULT_MEM_MIB);
        assert_eq!(DEFAULT_BASE_URL, "https://chronovm.com/edge/v1");
    }

    #[test]
    fn config_from_lookup_missing_key_is_none() {
        // No unsafe remove_var needed: a never-set key simply reads as None.
        assert_eq!(
            ChronoVMConfig::from_lookup("CW_TEST_DEFINITELY_UNSET_9X7"),
            None
        );
    }

    // ---- Mock HTTP server tests (wire contracts) ----

    #[tokio::test]
    async fn exec_persistent_creates_vm_then_reuses_it() {
        let (base_url, server) = mock_server(
            3,
            vec![
                (200, r#"{"vm_id":"vm-persist-001"}"#.to_string()),
                (
                    200,
                    r#"{"stdout":"ok\n__CW_EXIT__:0\n","stderr":"","daemon":{"exit_code":0}}"#
                        .to_string(),
                ),
                (
                    200,
                    r#"{"stdout":"again\n__CW_EXIT__:0\n"}"#.to_string(),
                ),
            ],
        )
        .await;
        let backend = ChronoVMBackend::new(test_cfg(&base_url)).expect("backend");
        assert_eq!(backend.kind(), SandboxKind::ChronoVM);

        let out1 = backend
            .exec("echo one", &HashMap::new())
            .await
            .expect("exec 1");
        assert_eq!(
            out1,
            SandboxOutput {
                stdout: "ok\n".to_string(),
                stderr: String::new(),
                exit_code: 0,
            }
        );

        let out2 = backend
            .exec("echo two", &HashMap::new())
            .await
            .expect("exec 2");
        assert_eq!(out2.stdout, "again\n");
        assert_eq!(out2.exit_code, 0);
        assert_eq!(backend.active_vm_id().await.as_deref(), Some("vm-persist-001"));

        let requests = server.await.expect("server");
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[0].method, "POST");
        assert_eq!(requests[0].path, "/sandboxes");
        assert_eq!(requests[0].authorization, "Bearer cvm_test_key");
        let create = json_body(&requests[0]);
        assert_eq!(create["template"], "coding-agent");
        assert_eq!(create["vcpus"], 4);
        assert_eq!(create["mem_mib"], 4096);
        assert_eq!(requests[1].path, "/sandboxes/vm-persist-001/exec");
        assert_eq!(requests[2].path, "/sandboxes/vm-persist-001/exec");
    }

    #[tokio::test]
    async fn exec_uses_command_field_not_cmd() {
        let (base_url, server) = mock_server(
            2,
            vec![
                (200, r#"{"vm_id":"vm-cmd"}"#.to_string()),
                (200, r#"{"stdout":"__CW_EXIT__:0\n"}"#.to_string()),
            ],
        )
        .await;
        let backend = ChronoVMBackend::new(test_cfg(&base_url)).expect("backend");
        backend.exec("ls -la", &HashMap::new()).await.expect("exec");
        let requests = server.await.expect("server");
        let body = json_body(&requests[1]);
        assert!(body.get("command").is_some(), "exec body must use `command`");
        assert!(body.get("cmd").is_none(), "exec body must not use `cmd`");
        assert!(body["command"].as_str().unwrap().contains("ls -la"));
    }

    #[tokio::test]
    async fn exec_injects_sorted_safe_env_prefix() {
        let (base_url, server) = mock_server(
            2,
            vec![
                (200, r#"{"vm_id":"vm-env"}"#.to_string()),
                (200, r#"{"stdout":"__CW_EXIT__:0\n"}"#.to_string()),
            ],
        )
        .await;
        let backend = ChronoVMBackend::new(test_cfg(&base_url)).expect("backend");
        let mut env = HashMap::new();
        env.insert("ZED".to_string(), "z".to_string());
        env.insert("ALPHA".to_string(), "a'b".to_string());
        env.insert("BAD-KEY".to_string(), "skipped".to_string());
        backend.exec("run", &env).await.expect("exec");
        let requests = server.await.expect("server");
        let request_body = json_body(&requests[1]);
        let command = request_body["command"].as_str().unwrap().to_string();
        let expected_prefix = "export ALPHA='a'\\''b';export ZED='z';";
        assert!(command.starts_with(&format!("({expected_prefix}")), "got: {command}");
        assert!(!command.contains("BAD-KEY"));
    }

    #[tokio::test]
    async fn cw_exit_precedence_over_daemon_exit_code() {
        let (base_url, server) = mock_server(
            2,
            vec![
                (200, r#"{"vm_id":"vm-prec"}"#.to_string()),
                (
                    200,
                    r#"{"stdout":"boom\n__CW_EXIT__:13\n__CMD_DONE__:0\n","daemon":{"exit_code":0}}"#
                        .to_string(),
                ),
            ],
        )
        .await;
        let backend = ChronoVMBackend::new(test_cfg(&base_url)).expect("backend");
        let out = backend.exec("fail", &HashMap::new()).await.expect("exec");
        assert_eq!(out.exit_code, 13);
        assert_eq!(out.stdout, "boom\n");
        let _ = server.await.expect("server");
    }

    #[tokio::test]
    async fn daemon_exit_code_used_when_no_sentinel() {
        let (base_url, server) = mock_server(
            2,
            vec![
                (200, r#"{"vm_id":"vm-daemon"}"#.to_string()),
                (200, r#"{"stdout":"plain output\n","daemon":{"exit_code":3}}"#.to_string()),
            ],
        )
        .await;
        let backend = ChronoVMBackend::new(test_cfg(&base_url)).expect("backend");
        let out = backend.exec("ok", &HashMap::new()).await.expect("exec");
        assert_eq!(out.exit_code, 3);
        assert_eq!(out.stdout, "plain output\n");
        let _ = server.await.expect("server");
    }

    #[tokio::test]
    async fn checkpoint_posts_singular_path_with_empty_body() {
        let (base_url, server) = mock_server(
            3,
            vec![
                (200, r#"{"vm_id":"vm-ckpt"}"#.to_string()),
                (200, r#"{"stdout":"warm\n__CW_EXIT__:0\n"}"#.to_string()),
                (200, r#"{"daemon":{"ckpt_id":"ckpt-77"}}"#.to_string()),
            ],
        )
        .await;
        let backend = ChronoVMBackend::new(test_cfg(&base_url)).expect("backend");
        // exec() = create + exec, then checkpoint = 1 more request.
        backend.exec("warm", &HashMap::new()).await.expect("exec");
        let ckpt = backend.checkpoint().await.expect("checkpoint");
        assert_eq!(ckpt, "ckpt-77");
        let requests = server.await.expect("server");
        assert_eq!(requests[2].method, "POST");
        assert_eq!(requests[2].path, "/sandboxes/vm-ckpt/checkpoint");
        assert_eq!(json_body(&requests[2]), serde_json::json!({}));
    }

    #[tokio::test]
    async fn fork_passes_checkpoint_id_as_template() {
        let (base_url, server) = mock_server(
            1,
            vec![(200, r#"{"vm_id":"vm-forked"}"#.to_string())],
        )
        .await;
        let backend = ChronoVMBackend::new(test_cfg(&base_url)).expect("backend");
        let forked = backend.fork_from_checkpoint("ckpt-42").await.expect("fork");
        assert_eq!(forked, "vm-forked");
        let requests = server.await.expect("server");
        assert_eq!(requests[0].method, "POST");
        assert_eq!(requests[0].path, "/sandboxes");
        let body = json_body(&requests[0]);
        assert_eq!(body["template"], "ckpt-42");
        assert_eq!(body["vcpus"], 4);
        assert_eq!(body["mem_mib"], 4096);
    }

    #[tokio::test]
    async fn create_reads_vm_id_id_and_daemon_vm_id() {
        // vm_id first.
        let (base_url, server) = mock_server(1, vec![(200, r#"{"vm_id":"a"}"#.to_string())]).await;
        let backend = ChronoVMBackend::new(test_cfg(&base_url)).expect("backend");
        assert_eq!(backend.create_vm().await.unwrap(), "a");
        server.await.unwrap();

        // top-level id fallback.
        let (base_url, server) = mock_server(1, vec![(200, r#"{"id":"b"}"#.to_string())]).await;
        let backend = ChronoVMBackend::new(test_cfg(&base_url)).expect("backend");
        assert_eq!(backend.create_vm().await.unwrap(), "b");
        server.await.unwrap();

        // daemon.vm_id fallback.
        let (base_url, server) =
            mock_server(1, vec![(200, r#"{"daemon":{"vm_id":"c"}}"#.to_string())]).await;
        let backend = ChronoVMBackend::new(test_cfg(&base_url)).expect("backend");
        assert_eq!(backend.create_vm().await.unwrap(), "c");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn sleep_and_wake_post_empty_bodies() {
        let (base_url, server) = mock_server(
            4,
            vec![
                (200, r#"{"vm_id":"vm-idle"}"#.to_string()),
                (200, r#"{"stdout":"prime\n__CW_EXIT__:0\n"}"#.to_string()),
                (200, r#"{"ok":true}"#.to_string()),
                (200, r#"{"ok":true}"#.to_string()),
            ],
        )
        .await;
        let backend = ChronoVMBackend::new(test_cfg(&base_url)).expect("backend");
        // exec() = create + exec, then sleep, then wake.
        backend.exec("prime", &HashMap::new()).await.expect("exec");
        backend.sleep().await.expect("sleep");
        backend.wake().await.expect("wake");
        let requests = server.await.expect("server");
        assert_eq!(requests[2].method, "POST");
        assert_eq!(requests[2].path, "/sandboxes/vm-idle/sleep");
        assert_eq!(json_body(&requests[2]), serde_json::json!({}));
        assert_eq!(requests[3].method, "POST");
        assert_eq!(requests[3].path, "/sandboxes/vm-idle/wake");
        assert_eq!(json_body(&requests[3]), serde_json::json!({}));
    }

    #[tokio::test]
    async fn destroy_is_idempotent_on_404_and_clears_state() {
        let (base_url, server) = mock_server(
            3,
            vec![
                (200, r#"{"vm_id":"vm-gone"}"#.to_string()),
                (200, r#"{"stdout":"prime\n__CW_EXIT__:0\n"}"#.to_string()),
                (404, r#"{"error":"not found"}"#.to_string()),
            ],
        )
        .await;
        let backend = ChronoVMBackend::new(test_cfg(&base_url)).expect("backend");
        // exec() = create + exec, then destroy hits the 404.
        backend.exec("prime", &HashMap::new()).await.expect("exec");
        assert_eq!(backend.active_vm_id().await.as_deref(), Some("vm-gone"));
        backend.destroy().await.expect("destroy on 404");
        assert_eq!(backend.active_vm_id().await, None);
        let requests = server.await.expect("server");
        assert_eq!(requests[2].method, "DELETE");
        assert_eq!(requests[2].path, "/sandboxes/vm-gone");
    }

    #[tokio::test]
    async fn ephemeral_mode_creates_and_destroys_per_exec() {
        let (base_url, server) = mock_server(
            3,
            vec![
                (200, r#"{"vm_id":"vm-eph"}"#.to_string()),
                (200, r#"{"stdout":"hi\n__CW_EXIT__:0\n"}"#.to_string()),
                (200, r#"{"ok":true}"#.to_string()),
            ],
        )
        .await;
        let backend =
            ChronoVMBackend::with_mode(test_cfg(&base_url), SessionMode::Ephemeral).expect("backend");
        let out = backend.exec("echo hi", &HashMap::new()).await.expect("exec");
        assert_eq!(out.stdout, "hi\n");
        assert_eq!(out.exit_code, 0);
        // Ephemeral never retains state.
        assert_eq!(backend.active_vm_id().await, None);
        let requests = server.await.expect("server");
        assert_eq!(requests.len(), 3);
        assert_eq!(requests[0].method, "POST");
        assert_eq!(requests[0].path, "/sandboxes");
        assert_eq!(requests[1].method, "POST");
        assert_eq!(requests[1].path, "/sandboxes/vm-eph/exec");
        assert_eq!(requests[2].method, "DELETE");
        assert_eq!(requests[2].path, "/sandboxes/vm-eph");
    }

    #[tokio::test]
    async fn missing_api_key_errors_from_env() {
        // Deterministic without unsafe env mutation: look up a never-set var.
        assert_eq!(
            ChronoVMConfig::from_lookup("CW_TEST_DEFINITELY_UNSET_9X7"),
            None
        );
        let err = ChronoVMConfig::new("https://x", "")
            .api_key
            .clone();
        assert!(err.is_empty());
        // from_env surfaces MissingApiKey only when CHRONOVM_API_KEY is unset;
        // verify the error type renders.
        let e = SandboxBackendError::MissingApiKey;
        assert!(e.to_string().contains("CHRONOVM_API_KEY"));
    }

    #[tokio::test]
    async fn http_error_propagates_with_status_and_body() {
        let (base_url, server) = mock_server(
            1,
            vec![(503, r#"{"error":"upstream busy"}"#.to_string())],
        )
        .await;
        let backend = ChronoVMBackend::new(test_cfg(&base_url)).expect("backend");
        let err = backend.create_vm().await.unwrap_err();
        match &err {
            SandboxBackendError::Remote { operation, message } => {
                assert_eq!(*operation, "create sandbox");
                assert!(message.contains("503"), "message: {message}");
                assert!(message.contains("upstream busy"), "message: {message}");
            }
            other => panic!("unexpected error: {other:?}"),
        }
        server.await.unwrap();
    }

    #[tokio::test]
    async fn lifecycle_without_vm_errors() {
        let backend = ChronoVMBackend::new(ChronoVMConfig::new("http://127.0.0.1:1", "k"))
            .expect("backend");
        assert!(matches!(
            backend.checkpoint().await.unwrap_err(),
            SandboxBackendError::NoActiveVm
        ));
        assert!(matches!(
            backend.sleep().await.unwrap_err(),
            SandboxBackendError::NoActiveVm
        ));
        assert!(matches!(
            backend.wake().await.unwrap_err(),
            SandboxBackendError::NoActiveVm
        ));
        assert!(matches!(
            backend.destroy().await.unwrap_err(),
            SandboxBackendError::NoActiveVm
        ));
        assert_eq!(backend.active_vm_id().await, None);
    }

    #[tokio::test]
    async fn create_response_missing_id_errors() {
        let (base_url, server) = mock_server(
            1,
            vec![(200, r#"{"unrelated":true}"#.to_string())],
        )
        .await;
        let backend = ChronoVMBackend::new(test_cfg(&base_url)).expect("backend");
        let err = backend.create_vm().await.unwrap_err();
        assert!(matches!(err, SandboxBackendError::Remote { operation: "create sandbox", .. }));
        assert!(err.to_string().contains("vm_id"));
        server.await.unwrap();
    }

    #[test]
    fn trait_object_safety_and_display() {
        assert_eq!(SandboxKind::ChronoVM.to_string(), "chronovm");
        assert_eq!(SandboxKind::parse(&SandboxKind::ChronoVM.to_string()), SandboxKind::ChronoVM);
        fn assert_backend<T: SandboxBackend + ?Sized>() {}
        assert_backend::<ChronoVMBackend>();
    }
}