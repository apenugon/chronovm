#![forbid(unsafe_code)]

//! Pure-Rust `EnvironmentProvider` adapter (Adapter #67, Pure-Rust Crate
//! #18!) for [openai/codex](https://github.com/openai/codex)
//! (`codex-rs/exec-server/src/environment_provider.rs`), backed by
//! **ChronoVM** bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs.
//!
//! This crate re-declares a minimal, self-contained mirror of Codex exec's
//! core [`EnvironmentProvider`] / [`EnvironmentProviderSnapshot`] /
//! [`EnvironmentProviderEntry`] / [`EnvironmentDefault`] /
//! [`ExecProviderError`] types — so downstream code can depend on this single
//! crate without pulling in the whole `codex-rs/exec-server` workspace —
//! while wiring Codex exec sessions into dedicated, hardware-isolated
//! ChronoVM KVM microVMs with Merkle copy-on-write checkpointing,
//! fork-from-checkpoint parallel branch cloning, and `$0/hr` idle
//! hibernation.
//!
//! # ChronoVM Edge REST
//!
//! Every sandbox lifecycle call goes through the ChronoVM Edge REST API
//! (default base URL `https://chronovm.com/edge/v1`, overridable via
//! [`BASE_URL_ENV`] or [`ChronoVMExecConfig::base_url`]):
//!
//! - `POST   /sandboxes`                    — create (`{"template","vcpus","mem_mib"}`;
//!   forking passes the checkpoint id as `template`)
//! - `POST   /sandboxes/{id}/exec`          — run a shell command (field `command`)
//! - `POST   /sandboxes/{id}/checkpoint`    — Merkle CoW checkpoint (SINGULAR path, body `{}`)
//! - `POST   /sandboxes/{id}/sleep`         — hibernate, `$0/hr` (body `{}`)
//! - `POST   /sandboxes/{id}/wake`          — resume (body `{}`)
//! - `DELETE /sandboxes/{id}`               — destroy (404 is idempotent OK)
//!
//! # EnvironmentProvider mapping
//!
//! - [`EnvironmentProvider::snapshot`] advertises the configured ChronoVM
//!   microVM environments (e.g. `"chronovm-coding-agent"`,
//!   `"chronovm-desktop-agent"`) with the `include_local` toggle.
//! - [`ChronoVMEnvironmentProvider::connect_client`] hands out a
//!   [`ChronoVMExecClient`] bound to the same Edge configuration for
//!   creating and driving actual Codex exec session microVMs.
//!
//! # Exec framing
//!
//! `exec` renders the caller's `env` map into a deterministic, injection-safe
//! prefix of sorted POSIX `export KEY='escaped_val';` statements (env key
//! names validated against `[A-Za-z_][A-Za-z0-9_]*`), then wraps the command:
//!
//! ```text
//! (export K='v'; cmd)
//! __rc=$?; printf '\n__CDX_EXIT__:%s\n' "$__rc"
//! ```
//!
//! Both the adapter's `__CDX_EXIT__:<code>` sentinel AND ChronoVM's guest
//! daemon `__CMD_DONE__:<code>` marker are stripped from the clean stdout.
//! Precedence: `__CDX_EXIT__` wins over `__CMD_DONE__` and over the daemon's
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
mod tests;

use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::env;
use std::future::Future;
use std::pin::Pin;

// =====================================================================
// Codex exec-server core type mirror
// (codex-rs/exec-server/src/environment_provider.rs)
// =====================================================================

/// Boxed future returned by [`EnvironmentProvider::snapshot`], mirroring
/// Codex's `EnvironmentProviderFuture` alias:
///
/// ```text
/// pub type EnvironmentProviderFuture<'a> =
///     Pin<Box<dyn Future<Output = Result<EnvironmentProviderSnapshot, ExecProviderError>> + Send + 'a>>;
/// ```
pub type EnvironmentProviderFuture<'a> = Pin<
    Box<dyn Future<Output = Result<EnvironmentProviderSnapshot, ExecProviderError>> + Send + 'a>,
>;

/// Which execution environment a Codex session should run in. Mirrors
/// Codex's `EnvironmentDefault`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum EnvironmentDefault {
    /// Use the environment explicitly requested by the session.
    #[default]
    Requested,
    /// Always fall back to the local (host) environment.
    Local,
    /// Always fall back to the named remote environment id.
    Remote(String),
}

/// One advertised remote execution environment. Mirrors Codex's
/// `EnvironmentProviderEntry`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvironmentProviderEntry {
    /// Unique environment id, e.g. `"chronovm-coding-agent"`.
    pub id: String,
    /// Base URL Codex clients reach this environment through (informational;
    /// the ChronoVM Edge REST endpoint for provider-built clients).
    pub base_url: String,
    /// ChronoVM sandbox template backing this environment, e.g.
    /// `"coding-agent"`.
    pub template: String,
    /// vCPU count for microVMs provisioned from this environment.
    pub vcpus: u32,
    /// Memory (MiB) for microVMs provisioned from this environment.
    pub mem_mib: u32,
}

/// The advertised environment set. Mirrors Codex's
/// `EnvironmentProviderSnapshot`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvironmentProviderSnapshot {
    /// The advertised remote environments.
    pub environments: Vec<EnvironmentProviderEntry>,
    /// Which environment is the default.
    pub default_env: EnvironmentDefault,
    /// Whether the local host environment may be used.
    pub include_local: bool,
}

/// Errors raised by the ChronoVM environment provider / exec client.
/// Mirrors Codex's `ExecProviderError` surface.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ExecProviderError {
    /// The ChronoVM API key is missing or empty (env lookup failed).
    #[error("ChronoVM API key not set (set {API_KEY_ENV} or pass api_key explicitly; get a free key at https://chronovm.com/studio?tab=billing)")]
    MissingApiKey,
    /// The HTTP client could not be constructed.
    #[error("http client: {0}")]
    HttpSetup(String),
    /// A remote ChronoVM Edge request failed (transport or HTTP status).
    #[error("ChronoVM {operation} failed: {message}")]
    Remote {
        /// The operation that failed, e.g. `create vm`.
        operation: &'static str,
        /// Transport or provider-level message.
        message: String,
    },
    /// The client expected an active VM but none exists.
    #[error("no active VM (call create_vm() or exec() first)")]
    NoActiveVm,
    /// A request/response payload was invalid (bad env key, missing id, ...).
    #[error("invalid request: {0}")]
    InvalidRequest(String),
}

/// Async environment advertisement trait. Mirrors Codex's
/// `EnvironmentProvider` (`codex-rs/exec-server/src/environment_provider.rs`):
///
/// ```text
/// pub trait EnvironmentProvider: Send + Sync {
///     fn snapshot(&self) -> EnvironmentProviderFuture<'_>;
/// }
/// ```
pub trait EnvironmentProvider: Send + Sync {
    /// Produce the current environment snapshot. Must be `Send`, so
    /// implementors return a boxed pinned future rather than using
    /// `async_trait`'s desugaring.
    fn snapshot(&self) -> EnvironmentProviderFuture<'_>;
}

/// The result of an exec call inside a ChronoVM microVM.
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

/// Default Streamable-HTTP MCP endpoint used by the Codex config snippet.
pub const DEFAULT_MCP_URL: &str = "https://chronovm.com/mcp";

/// Environment variable name for the ChronoVM API key.
pub const API_KEY_ENV: &str = "CHRONOVM_API_KEY";

/// Environment variable name for overriding the ChronoVM Edge base URL.
pub const BASE_URL_ENV: &str = "CHRONOVM_BASE_URL";

/// Environment variable name for overriding the default sandbox template.
pub const TEMPLATE_ENV: &str = "CHRONOVM_TEMPLATE";

/// Default sandbox template on ChronoVM Edge.
pub const DEFAULT_TEMPLATE: &str = "coding-agent";

/// Default vCPU count for newly created microVMs.
pub const DEFAULT_VCPUS: u32 = 4;

/// Default memory (MiB) for newly created microVMs.
pub const DEFAULT_MEM_MIB: u32 = 4096;

/// Adapter exit sentinel emitted by the in-VM wrapper so the inner command's
/// exit code survives ChronoVM's own daemon framing.
const CDX_EXIT_PREFIX: &str = "__CDX_EXIT__:";

/// Marker appended by ChronoVM's guest daemon after the wrapper script
/// completes.
const CMD_DONE_PREFIX: &str = "__CMD_DONE__:";

/// Sentinel emitted when no exit sentinel is found at all.
const UNKNOWN_EXIT_CODE: i32 = 0;

/// Configuration for [`ChronoVMExecClient`] and
/// [`ChronoVMEnvironmentProvider`].
#[derive(Debug, Clone)]
pub struct ChronoVMExecConfig {
    /// Full base URL of the ChronoVM Edge REST API (default
    /// [`DEFAULT_BASE_URL`], including the `/edge/v1` version path).
    pub base_url: String,
    /// Bearer API key.
    pub api_key: String,
    /// Sandbox template (defaults to [`DEFAULT_TEMPLATE`]).
    pub template: String,
    /// vCPU count for newly created microVMs.
    pub vcpus: u32,
    /// Memory in MiB for newly created microVMs.
    pub mem_mib: u32,
}

impl ChronoVMExecConfig {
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
    /// Returns [`ExecProviderError::MissingApiKey`] when [`API_KEY_ENV`] is
    /// unset or empty.
    pub fn from_env() -> Result<Self, ExecProviderError> {
        let api_key = Self::from_lookup(API_KEY_ENV).ok_or(ExecProviderError::MissingApiKey)?;
        let base_url =
            Self::from_lookup(BASE_URL_ENV).unwrap_or_else(|| DEFAULT_BASE_URL.to_string());
        let template = Self::from_lookup(TEMPLATE_ENV).unwrap_or_else(|| DEFAULT_TEMPLATE.to_string());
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

/// Wrap `cmd` with validated env exports plus the `__CDX_EXIT__` exit-code
/// sentinel footer.
///
/// ```text
/// (export K='v'; cmd)
/// __rc=$?; printf '\n__CDX_EXIT__:%s\n' "$__rc"
/// ```
///
/// # Errors
///
/// Currently infallible (invalid env keys are skipped, not rejected);
/// returns [`Result`] for future validation extensions.
pub fn build_wrapped_command(
    cmd: &str,
    env: &HashMap<String, String>,
) -> Result<String, ExecProviderError> {
    let prefix = render_env_prefix(env);
    Ok(format!(
        "({prefix}{cmd})\n__rc=$?; printf '\\n{CDX_EXIT_PREFIX}%s\\n' \"$__rc\""
    ))
}

/// Extract the exit code from a raw stdout blob and strip BOTH sentinels.
///
/// `__CDX_EXIT__:<code>` (adapter wrapper) takes precedence over
/// `__CMD_DONE__:<code>` (ChronoVM guest daemon). Missing sentinels default
/// to exit code `0`.
#[must_use]
pub fn extract_exit_code(raw: &str) -> (String, i32) {
    let mut code: Option<i32> = None;
    let mut lines: Vec<&str> = Vec::with_capacity(4);
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(CDX_EXIT_PREFIX) {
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

/// Shared Edge HTTP plumbing for [`ChronoVMExecClient`].
fn base_of(cfg: &ChronoVMExecConfig) -> String {
    cfg.base_url.trim_end_matches('/').to_string()
}

fn sandboxes_url(cfg: &ChronoVMExecConfig) -> String {
    format!("{}/sandboxes", base_of(cfg))
}

fn sandbox_url(cfg: &ChronoVMExecConfig, vm_id: &str) -> String {
    format!("{}/sandboxes/{vm_id}", base_of(cfg))
}

async fn send_json<T: serde::de::DeserializeOwned>(
    client: &Client,
    method: reqwest::Method,
    url: &str,
    api_key: &str,
    body: &impl Serialize,
    operation: &'static str,
) -> Result<T, ExecProviderError> {
    let resp = client
        .request(method, url)
        .bearer_auth(api_key)
        .json(body)
        .send()
        .await
        .map_err(|e| ExecProviderError::Remote {
            operation,
            message: e.to_string(),
        })?;
    let status = resp.status();
    if !status.is_success() {
        let text = resp.text().await.unwrap_or_default();
        return Err(ExecProviderError::Remote {
            operation,
            message: format!("HTTP {status}: {text}"),
        });
    }
    resp.json::<T>()
        .await
        .map_err(|e| ExecProviderError::Remote {
            operation,
            message: format!("decode: {e}"),
        })
}

async fn send_empty_body(
    client: &Client,
    url: &str,
    api_key: &str,
    operation: &'static str,
) -> Result<(), ExecProviderError> {
    let resp = client
        .post(url)
        .bearer_auth(api_key)
        .json(&serde_json::json!({}))
        .send()
        .await
        .map_err(|e| ExecProviderError::Remote {
            operation,
            message: e.to_string(),
        })?;
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(ExecProviderError::Remote {
            operation,
            message: format!("HTTP {status}: {text}"),
        });
    }
    Ok(())
}

async fn delete_vm(client: &Client, cfg: &ChronoVMExecConfig, vm_id: &str) -> Result<(), ExecProviderError> {
    let url = sandbox_url(cfg, vm_id);
    let resp = client
        .delete(&url)
        .bearer_auth(&cfg.api_key)
        .send()
        .await
        .map_err(|e| ExecProviderError::Remote {
            operation: "destroy",
            message: e.to_string(),
        })?;
    let status = resp.status();
    if status.is_success() || status.as_u16() == 404 {
        Ok(())
    } else {
        let text = resp.text().await.unwrap_or_default();
        Err(ExecProviderError::Remote {
            operation: "destroy",
            message: format!("HTTP {status}: {text}"),
        })
    }
}

async fn exec_on(
    client: &Client,
    cfg: &ChronoVMExecConfig,
    vm_id: &str,
    wrapped: &str,
) -> Result<ExecOutput, ExecProviderError> {
    let url = format!("{}/sandboxes/{vm_id}/exec", base_of(cfg));
    let body = ExecRequestPayload { command: wrapped };
    let resp: ExecResponse = send_json(
        client,
        reqwest::Method::POST,
        &url,
        &cfg.api_key,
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

    // Precedence: __CDX_EXIT__ > __CMD_DONE__ > daemon.exit_code > 0.
    // A sentinel hit always beats the daemon JSON field.
    let exit_code = if stdout_raw.contains(CDX_EXIT_PREFIX) || stdout_raw.contains(CMD_DONE_PREFIX)
    {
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

/// Async ChronoVM Edge KVM microVM client for Codex exec sessions.
///
/// Covers the full microVM lifecycle Codex exec needs:
/// [`create_vm`](ChronoVMExecClient::create_vm),
/// [`exec`](ChronoVMExecClient::exec),
/// [`exec_in_vm`](ChronoVMExecClient::exec_in_vm),
/// [`checkpoint`](ChronoVMExecClient::checkpoint) (Merkle CoW snapshot for
/// parallel Codex thread branches!),
/// [`fork_from_checkpoint`](ChronoVMExecClient::fork_from_checkpoint),
/// [`sleep`](ChronoVMExecClient::sleep) (`$0/hr`),
/// [`wake`](ChronoVMExecClient::wake),
/// [`destroy`](ChronoVMExecClient::destroy), and
/// [`destroy_vm`](ChronoVMExecClient::destroy_vm).
pub struct ChronoVMExecClient {
    cfg: ChronoVMExecConfig,
    client: Client,
    /// The active VM this client drives (set by `create_vm`/`exec`,
    /// cleared by `destroy`).
    vm_id: tokio::sync::RwLock<Option<String>>,
}

impl ChronoVMExecClient {
    /// Build a client with an explicit config.
    ///
    /// # Errors
    ///
    /// Returns [`ExecProviderError::HttpSetup`] if the HTTP client cannot be
    /// constructed.
    pub fn new(cfg: ChronoVMExecConfig) -> Result<Self, ExecProviderError> {
        let client = Client::builder()
            .user_agent(concat!(
                "codex-chronovm-exec-provider/",
                env!("CARGO_PKG_VERSION")
            ))
            // The mock test harness answers one request per connection
            // (`Connection: close`), and ChronoVM Edge calls are short-lived
            // request/response pairs — disable pooling so every call gets a
            // fresh connection deterministically.
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| ExecProviderError::HttpSetup(e.to_string()))?;
        Ok(Self {
            cfg,
            client,
            vm_id: tokio::sync::RwLock::new(None),
        })
    }

    /// Build a client from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVMExecConfig::from_env`] and HTTP client errors.
    pub fn from_env() -> Result<Self, ExecProviderError> {
        Self::new(ChronoVMExecConfig::from_env()?)
    }

    /// The Edge config this client talks to.
    #[must_use]
    pub fn config(&self) -> &ChronoVMExecConfig {
        &self.cfg
    }

    /// The active VM id, if one is provisioned.
    #[must_use]
    pub async fn active_vm_id(&self) -> Option<String> {
        self.vm_id.read().await.clone()
    }

    /// Create a new microVM from the configured template and make it the
    /// client's active VM.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors and reports a missing `vm_id` / `id` /
    /// `daemon.vm_id` in the response as [`ExecProviderError::Remote`].
    pub async fn create_vm(&self) -> Result<String, ExecProviderError> {
        let body = CreateSandboxRequest {
            template: self.cfg.template.as_str(),
            vcpus: self.cfg.vcpus,
            mem_mib: self.cfg.mem_mib,
        };
        let resp: CreateSandboxResponse = send_json(
            &self.client,
            reqwest::Method::POST,
            &sandboxes_url(&self.cfg),
            &self.cfg.api_key,
            &body,
            "create vm",
        )
        .await?;
        let id = resp.resolved_vm_id().ok_or_else(|| ExecProviderError::Remote {
            operation: "create vm",
            message: "response missing vm_id/id/daemon.vm_id".to_string(),
        })?;
        {
            let mut guard = self.vm_id.write().await;
            *guard = Some(id.clone());
        }
        Ok(id)
    }

    /// Create a microVM from an explicit template (used by
    /// [`fork_from_checkpoint`](Self::fork_from_checkpoint) with a
    /// checkpoint id) without touching the client's active VM.
    async fn create_vm_from_template(
        &self,
        template: &str,
        operation: &'static str,
    ) -> Result<String, ExecProviderError> {
        let body = CreateSandboxRequest {
            template,
            vcpus: self.cfg.vcpus,
            mem_mib: self.cfg.mem_mib,
        };
        let resp: CreateSandboxResponse = send_json(
            &self.client,
            reqwest::Method::POST,
            &sandboxes_url(&self.cfg),
            &self.cfg.api_key,
            &body,
            operation,
        )
        .await?;
        resp.resolved_vm_id().ok_or_else(|| ExecProviderError::Remote {
            operation,
            message: "response missing vm_id/id/daemon.vm_id".to_string(),
        })
    }

    /// Ensure an active VM exists and return its id, provisioning one
    /// lazily on first use.
    async fn ensure_vm(&self) -> Result<String, ExecProviderError> {
        {
            let guard = self.vm_id.read().await;
            if let Some(id) = guard.as_ref() {
                return Ok(id.clone());
            }
        }
        self.create_vm().await
    }

    /// Run a shell command inside the client's active VM (provisioning one
    /// lazily on first use) with sorted, injection-safe POSIX `env` exports
    /// and the `__CDX_EXIT__` sentinel footer.
    ///
    /// A non-zero exit code is **not** an error — it is returned in
    /// [`ExecOutput::exit_code`].
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors.
    pub async fn exec(
        &self,
        command: &str,
        env: &HashMap<String, String>,
    ) -> Result<ExecOutput, ExecProviderError> {
        let vm_id = self.ensure_vm().await?;
        let wrapped = build_wrapped_command(command, env)?;
        exec_on(&self.client, &self.cfg, &vm_id, &wrapped).await
    }

    /// Run a shell command inside a specific VM by id (e.g. a forked VM
    /// returned by [`fork_from_checkpoint`](Self::fork_from_checkpoint)),
    /// without provisioning or tracking state.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors.
    pub async fn exec_in_vm(
        &self,
        vm_id: &str,
        command: &str,
        env: &HashMap<String, String>,
    ) -> Result<ExecOutput, ExecProviderError> {
        let wrapped = build_wrapped_command(command, env)?;
        exec_on(&self.client, &self.cfg, vm_id, &wrapped).await
    }

    /// Take a Merkle copy-on-write checkpoint of the active VM and return
    /// its id — snapshot a Codex thread state so parallel agent branches
    /// can each fork their own microVM. Reads `daemon.ckpt_id` /
    /// `daemon.checkpoint_id` / `daemon.id` / top-level `ckpt_id` /
    /// `checkpoint_id` / `id`.
    ///
    /// # Errors
    ///
    /// Returns [`ExecProviderError::NoActiveVm`] when no VM is provisioned;
    /// propagates HTTP/decode errors.
    pub async fn checkpoint(&self) -> Result<String, ExecProviderError> {
        let vm_id = self
            .active_vm_id()
            .await
            .ok_or(ExecProviderError::NoActiveVm)?;
        let url = format!("{}/sandboxes/{vm_id}/checkpoint", base_of(&self.cfg));
        let resp: serde_json::Value = send_json(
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
            .ok_or_else(|| ExecProviderError::Remote {
                operation: "checkpoint",
                message: "response missing daemon.ckpt_id/checkpoint_id/ckpt_id/id".to_string(),
            })
    }

    /// Fork a new microVM from a checkpoint id (Merkle CoW clone) at the
    /// config's resource sizes. The checkpoint id is passed directly as the
    /// `template` field of `POST /sandboxes`.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors.
    pub async fn fork_from_checkpoint(&self, ckpt_id: &str) -> Result<String, ExecProviderError> {
        self.create_vm_from_template(ckpt_id, "fork vm").await
    }

    /// Hibernate the active VM at `$0/hr` idle billing.
    ///
    /// # Errors
    ///
    /// Returns [`ExecProviderError::NoActiveVm`] when no VM is provisioned.
    pub async fn sleep(&self) -> Result<(), ExecProviderError> {
        let vm_id = self
            .active_vm_id()
            .await
            .ok_or(ExecProviderError::NoActiveVm)?;
        let url = format!("{}/sandboxes/{vm_id}/sleep", base_of(&self.cfg));
        send_empty_body(&self.client, &url, &self.cfg.api_key, "sleep").await
    }

    /// Wake a hibernated VM.
    ///
    /// # Errors
    ///
    /// Returns [`ExecProviderError::NoActiveVm`] when no VM is provisioned.
    pub async fn wake(&self) -> Result<(), ExecProviderError> {
        let vm_id = self
            .active_vm_id()
            .await
            .ok_or(ExecProviderError::NoActiveVm)?;
        let url = format!("{}/sandboxes/{vm_id}/wake", base_of(&self.cfg));
        send_empty_body(&self.client, &url, &self.cfg.api_key, "wake").await
    }

    /// Destroy the active VM. `404` is treated as idempotent success.
    /// Clears the tracked VM id.
    ///
    /// # Errors
    ///
    /// Returns [`ExecProviderError::NoActiveVm`] when no VM is provisioned.
    pub async fn destroy(&self) -> Result<(), ExecProviderError> {
        let vm_id = self
            .active_vm_id()
            .await
            .ok_or(ExecProviderError::NoActiveVm)?;
        delete_vm(&self.client, &self.cfg, &vm_id).await?;
        {
            let mut guard = self.vm_id.write().await;
            if guard.as_deref() == Some(vm_id.as_str()) {
                *guard = None;
            }
        }
        Ok(())
    }

    /// Destroy a specific VM by id (e.g. a forked VM returned by
    /// [`fork_from_checkpoint`](Self::fork_from_checkpoint)) without
    /// touching the client's active VM. `404` is idempotent success.
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP/transport errors.
    pub async fn destroy_vm(&self, vm_id: &str) -> Result<(), ExecProviderError> {
        delete_vm(&self.client, &self.cfg, vm_id).await
    }

    /// Generate the exact `~/.codex/config.toml` snippet registering the
    /// ChronoVM Streamable-HTTP MCP server with Codex:
    ///
    /// ```toml
    /// [mcp_servers.chronovm]
    /// url = "https://chronovm.com/mcp"
    /// bearer_token_env_var = "CHRONOVM_API_KEY"
    /// ```
    ///
    /// An empty / whitespace-only `url` falls back to [`DEFAULT_MCP_URL`].
    #[must_use]
    pub fn codex_mcp_toml_snippet(url: Option<&str>) -> String {
        let url = url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_MCP_URL);
        format!(
            "[mcp_servers.chronovm]\nurl = \"{url}\"\nbearer_token_env_var = \"{API_KEY_ENV}\"\n"
        )
    }
}

// =====================================================================
// ChronoVMEnvironmentProvider
// =====================================================================

/// A declarative definition of one advertised ChronoVM environment.
#[derive(Debug, Clone)]
pub struct ChronoVMEnvironmentSpec {
    /// Environment id advertised to Codex, e.g.
    /// `"chronovm-coding-agent"`.
    pub id: String,
    /// ChronoVM sandbox template backing this environment, e.g.
    /// `"coding-agent"`.
    pub template: String,
    /// vCPU count for microVMs provisioned from this environment.
    pub vcpus: u32,
    /// Memory (MiB) for microVMs provisioned from this environment.
    pub mem_mib: u32,
}

/// ChronoVM-backed Codex [`EnvironmentProvider`]: advertises configured
/// ChronoVM microVM environments and hands out
/// [`ChronoVMExecClient`]s bound to the same Edge configuration.
pub struct ChronoVMEnvironmentProvider {
    cfg: ChronoVMExecConfig,
    environments: Vec<ChronoVMEnvironmentSpec>,
    default_env: EnvironmentDefault,
    include_local: bool,
}

impl ChronoVMEnvironmentProvider {
    /// Build a provider from an explicit config, default environment specs
    /// (`"chronovm-coding-agent"` on the `"coding-agent"` template plus
    /// `"chronovm-desktop-agent"` on the `"desktop-agent"` template),
    /// `EnvironmentDefault::Requested`, and `include_local = true`.
    ///
    /// # Errors
    ///
    /// Returns [`ExecProviderError::HttpSetup`] if the HTTP client cannot be
    /// constructed.
    pub fn new(cfg: ChronoVMExecConfig) -> Result<Self, ExecProviderError> {
        // Fail fast on a malformed client so connect_client() never surprises.
        let _probe_client = Client::builder()
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| ExecProviderError::HttpSetup(e.to_string()))?;
        Ok(Self {
            cfg,
            environments: default_environment_specs(),
            default_env: EnvironmentDefault::Requested,
            include_local: true,
        })
    }

    /// Build a provider from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVMExecConfig::from_env`] and HTTP client errors.
    pub fn from_env() -> Result<Self, ExecProviderError> {
        Self::new(ChronoVMExecConfig::from_env()?)
    }

    /// Replace the advertised environment list.
    #[must_use]
    pub fn with_environments(mut self, environments: Vec<ChronoVMEnvironmentSpec>) -> Self {
        self.environments = environments;
        self
    }

    /// Set the default environment.
    #[must_use]
    pub fn with_default_env(mut self, default_env: EnvironmentDefault) -> Self {
        self.default_env = default_env;
        self
    }

    /// Toggle whether the local host environment may be used.
    #[must_use]
    pub fn with_include_local(mut self, include_local: bool) -> Self {
        self.include_local = include_local;
        self
    }

    /// The Edge config used by [`connect_client`](Self::connect_client).
    #[must_use]
    pub fn config(&self) -> &ChronoVMExecConfig {
        &self.cfg
    }

    /// Hand out a [`ChronoVMExecClient`] bound to this provider's Edge
    /// configuration (same base URL, API key, template, and resource
    /// defaults) for driving Codex exec session microVMs.
    ///
    /// # Errors
    ///
    /// Returns [`ExecProviderError::HttpSetup`] if the HTTP client cannot be
    /// constructed.
    pub fn connect_client(&self) -> Result<ChronoVMExecClient, ExecProviderError> {
        ChronoVMExecClient::new(self.cfg.clone())
    }
}

/// The default advertised ChronoVM environments.
#[must_use]
pub fn default_environment_specs() -> Vec<ChronoVMEnvironmentSpec> {
    vec![
        ChronoVMEnvironmentSpec {
            id: "chronovm-coding-agent".to_string(),
            template: "coding-agent".to_string(),
            vcpus: DEFAULT_VCPUS,
            mem_mib: DEFAULT_MEM_MIB,
        },
        ChronoVMEnvironmentSpec {
            id: "chronovm-desktop-agent".to_string(),
            template: "desktop-agent".to_string(),
            vcpus: DEFAULT_VCPUS,
            mem_mib: DEFAULT_MEM_MIB,
        },
    ]
}

impl EnvironmentProvider for ChronoVMEnvironmentProvider {
    fn snapshot(&self) -> EnvironmentProviderFuture<'_> {
        Box::pin(async move {
            let environments = self
                .environments
                .iter()
                .map(|spec| EnvironmentProviderEntry {
                    id: spec.id.clone(),
                    base_url: base_of(&self.cfg),
                    template: spec.template.clone(),
                    vcpus: spec.vcpus,
                    mem_mib: spec.mem_mib,
                })
                .collect();
            Ok(EnvironmentProviderSnapshot {
                environments,
                default_env: self.default_env.clone(),
                include_local: self.include_local,
            })
        })
    }
}