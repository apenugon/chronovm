#![forbid(unsafe_code)]
//! Pure-Rust `ToolExecutor` adapter (Adapter #66, 17th pure-Rust crate!)
//! for [ultraworkers/claw-code](https://github.com/ultraworkers/claw-code)
//! (`rust/crates/runtime/src/conversation.rs`), backed by **ChronoVM**
//! bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs.
//!
//! This crate re-declares a minimal, self-contained mirror of claw-code's
//! core [`ToolExecutor`] / [`ToolError`] types — so downstream code can depend
//! on this single crate without pulling in the whole claw-code workspace —
//! while cleanly complementing claw-code's native tool executors with
//! hardware KVM microVM isolation, Merkle copy-on-write checkpointing, and
//! `$0/hr` idle hibernation.
//!
//! # ChronoVM Edge REST
//!
//! Every tool lifecycle call goes through the ChronoVM Edge REST API
//! (default base URL `https://chronovm.com/edge/v1`, overridable via
//! [`BASE_URL_ENV`] or [`ChronoVMExecutorConfig::base_url`]):
//!
//! - `POST   /sandboxes`                    — create (`{"template","vcpus","mem_mib"}`;
//!   forking passes the checkpoint id as `template`)
//! - `POST   /sandboxes/{id}/exec`          — run a shell command (field `command`)
//! - `POST   /sandboxes/{id}/checkpoint`    — Merkle CoW checkpoint (SINGULAR path, body `{}`)
//! - `POST   /sandboxes/{id}/sleep`         — hibernate, `$0/hr` (body `{}`)
//! - `POST   /sandboxes/{id}/wake`          — resume (body `{}`)
//! - `DELETE /sandboxes/{id}`               — destroy (404 is idempotent OK)
//!
//! # ToolExecutor mapping
//!
//! - `bash` / `shell` / `run_command` — run a shell command in KVM microVM,
//!   returns JSON `{ "stdout", "stderr", "exit_code" }`
//! - `read_file` — lossless base64 read from KVM microVM
//! - `write_file` — lossless base64 write with `mkdir -p` in KVM microVM
//! - `checkpoint` — return JSON `{ "checkpoint_id": "..." }`
//! - `fork` — fork via `template: checkpoint_id`, return `{ "vm_id": "..." }`
//! - `sleep` / `wake` — `$0/hr` idle sleep / wake
//! - Unknown tool → `Err(ToolError::new(...))`
//!
//! # Exec framing
//!
//! `exec` wraps the caller's command:
//!
//! ```text
//! (cmd)
//! __rc=$?; printf '\n__CLAW_EXIT__:%s\n' "$__rc"
//! ```
//!
//! Both the adapter's `__CLAW_EXIT__:<code>` sentinel AND ChronoVM's guest
//! daemon `__CMD_DONE__:<code>` marker are stripped from the clean stdout.
//! Precedence: `__CLAW_EXIT__` wins over `__CMD_DONE__` and over the daemon's
//! `exit_code` JSON field.
//!
//! # Base64 lossless file I/O
//!
//! Guest stdout strips raw `\t` and non-ASCII UTF-8, so files are always
//! round-tripped via base64 with `mkdir -p` using pure Rust base64 encode/decode.
//!
//! # Purity
//!
//! - **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only.
//! - **Zero `unsafe`** (not even in tests).
//! - **Zero warnings** under `cargo clippy --all-targets -- -D warnings`.

use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::env;

// =====================================================================
// claw-code core type mirror (rust/crates/runtime/src/conversation.rs)
// =====================================================================

/// Errors raised by the ChronoVM tool executor.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub struct ToolError {
    message: String,
}

impl ToolError {
    /// Create a new `ToolError` with the given message.
    #[must_use]
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    /// Get the error message.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl std::fmt::Display for ToolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// Synchronous tool execution trait. Mirrors claw-code's `ToolExecutor`
/// (`rust/crates/runtime/src/conversation.rs`).
pub trait ToolExecutor: Send {
    /// Execute a tool by name with JSON input, returning a JSON result.
    ///
    /// # Errors
    ///
    /// Propagates tool execution errors (unknown tool, transport failures, etc.).
    fn execute(&mut self, tool_name: &str, input: &str) -> Result<String, ToolError>;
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
const CLAW_EXIT_PREFIX: &str = "__CLAW_EXIT__:";

/// Marker appended by ChronoVM's guest daemon after the wrapper script
/// completes.
const CMD_DONE_PREFIX: &str = "__CMD_DONE__:";

/// Sentinel emitted when no exit sentinel is found at all.
const UNKNOWN_EXIT_CODE: i32 = 0;

/// Configuration for [`ChronoVMToolExecutor`].
#[derive(Debug, Clone)]
pub struct ChronoVMExecutorConfig {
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

impl ChronoVMExecutorConfig {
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
    /// Returns [`ToolError`] when [`API_KEY_ENV`] is unset or empty.
    pub fn from_env() -> Result<Self, ToolError> {
        let api_key = Self::from_lookup(API_KEY_ENV).ok_or_else(|| {
            ToolError::new(format!(
                "ChronoVM API key not set (set {API_KEY_ENV} or pass api_key explicitly)"
            ))
        })?;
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

// ---- Pure Rust base64 (zero deps) ----

/// Encode bytes to base64 (standard alphabet with padding).
#[must_use]
pub fn base64_encode(input: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let chunks = input.as_chunks::<3>();
    
    for chunk in chunks.0 {
        let a = chunk[0];
        let b = chunk[1];
        let c = chunk[2];
        out.push(ALPHABET[(a >> 2) as usize] as char);
        out.push(ALPHABET[(((a & 0x03) << 4) | (b >> 4)) as usize] as char);
        out.push(ALPHABET[(((b & 0x0F) << 2) | (c >> 6)) as usize] as char);
        out.push(ALPHABET[(c & 0x3F) as usize] as char);
    }
    
    let rem = chunks.1;
    match rem.len() {
        1 => {
            let a = rem[0];
            out.push(ALPHABET[(a >> 2) as usize] as char);
            out.push(ALPHABET[((a & 0x03) << 4) as usize] as char);
            out.push('=');
            out.push('=');
        }
        2 => {
            let a = rem[0];
            let b = rem[1];
            out.push(ALPHABET[(a >> 2) as usize] as char);
            out.push(ALPHABET[(((a & 0x03) << 4) | (b >> 4)) as usize] as char);
            out.push(ALPHABET[((b & 0x0F) << 2) as usize] as char);
            out.push('=');
        }
        _ => {}
    }
    
    out
}

/// Decode base64 string to bytes (standard alphabet with padding).
///
/// Returns `None` if the input contains invalid characters.
#[must_use]
pub fn base64_decode(input: &str) -> Option<Vec<u8>> {
    const ALPHABET: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buffer = 0u32;
    let mut bits_collected = 0u32;
    
    for ch in input.chars() {
        if ch == '=' {
            break;
        }
        let value = ALPHABET.find(ch)? as u32;
        buffer = (buffer << 6) | value;
        bits_collected += 6;
        
        if bits_collected >= 8 {
            bits_collected -= 8;
            out.push((buffer >> bits_collected) as u8);
            buffer &= (1 << bits_collected) - 1;
        }
    }
    
    Some(out)
}

/// Wrap `cmd` with the `__CLAW_EXIT__` exit-code sentinel footer.
///
/// ```text
/// (cmd)
/// __rc=$?; printf '\n__CLAW_EXIT__:%s\n' "$__rc"
/// ```
#[must_use]
pub fn build_wrapped_command(cmd: &str) -> String {
    format!(
        "({cmd})\n__rc=$?; printf '\\n{CLAW_EXIT_PREFIX}%s\\n' \"$__rc\""
    )
}

/// Extract the exit code from a raw stdout blob and strip BOTH sentinels.
///
/// `__CLAW_EXIT__:<code>` (adapter wrapper) takes precedence over
/// `__CMD_DONE__:<code>` (ChronoVM guest daemon). Missing sentinels default
/// to exit code `0`.
#[must_use]
pub fn extract_exit_code(raw: &str) -> (String, i32) {
    let mut code: Option<i32> = None;
    let mut lines: Vec<&str> = Vec::with_capacity(4);
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(CLAW_EXIT_PREFIX) {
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

// =====================================================================
// AsyncChronoVMExecutor core
// =====================================================================

/// Async ChronoVM tool executor with persistent lazily provisioned microVM.
pub struct AsyncChronoVMExecutor {
    cfg: ChronoVMExecutorConfig,
    client: Client,
    vm_id: tokio::sync::RwLock<Option<String>>,
}

impl AsyncChronoVMExecutor {
    /// Build an async executor with an explicit config.
    ///
    /// # Errors
    ///
    /// Returns [`ToolError`] if the HTTP client cannot be constructed.
    pub fn new(cfg: ChronoVMExecutorConfig) -> Result<Self, ToolError> {
        let client = Client::builder()
            .user_agent(concat!(
                "claw-code-chronovm-executor/",
                env!("CARGO_PKG_VERSION")
            ))
            // The mock test harness answers one request per connection
            // (`Connection: close`), and ChronoVM Edge calls are short-lived
            // request/response pairs — disable pooling so every call gets a
            // fresh connection deterministically.
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| ToolError::new(format!("http client: {e}")))?;
        Ok(Self {
            cfg,
            client,
            vm_id: tokio::sync::RwLock::new(None),
        })
    }

    /// Build an executor from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVMExecutorConfig::from_env`] and HTTP client errors.
    pub fn from_env() -> Result<Self, ToolError> {
        Self::new(ChronoVMExecutorConfig::from_env()?)
    }

    /// The persisted VM id for the currently provisioned microVM, if any.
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
    ) -> Result<T, ToolError> {
        let resp = client
            .request(method, url)
            .bearer_auth(api_key)
            .json(body)
            .send()
            .await
            .map_err(|e| ToolError::new(format!("ChronoVM {operation} failed: {e}")))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(ToolError::new(format!("ChronoVM {operation} failed: HTTP {status}: {text}")));
        }
        resp.json::<T>()
            .await
            .map_err(|e| ToolError::new(format!("ChronoVM {operation} decode: {e}")))
    }

    /// Send a JSON request with an empty `{}` body and ignore the response
    /// shape (used for `sleep` / `wake` probes that only validate the HTTP
    /// status).
    async fn send_empty_body(
        client: &Client,
        url: &str,
        api_key: &str,
        operation: &'static str,
    ) -> Result<(), ToolError> {
        let resp = client
            .post(url)
            .bearer_auth(api_key)
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|e| ToolError::new(format!("ChronoVM {operation} failed: {e}")))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(ToolError::new(format!("ChronoVM {operation} failed: HTTP {status}: {text}")));
        }
        Ok(())
    }

    /// Create a new VM from the configured template.
    async fn create_vm(&self) -> Result<String, ToolError> {
        let body = CreateSandboxRequest {
            template: self.cfg.template.as_str(),
            vcpus: self.cfg.vcpus,
            mem_mib: self.cfg.mem_mib,
        };
        let resp: CreateSandboxResponse =
            Self::send_json(
                &self.client,
                reqwest::Method::POST,
                &self.sandboxes_url(),
                &self.cfg.api_key,
                &body,
                "create sandbox",
            )
            .await?;
        resp.resolved_vm_id().ok_or_else(|| {
            ToolError::new("create sandbox response missing vm_id/id/daemon.vm_id")
        })
    }

    /// Ensure a persistent VM exists and return its id, provisioning one
    /// lazily on first use.
    async fn ensure_vm(&self) -> Result<String, ToolError> {
        {
            let guard = self.vm_id.read().await;
            if let Some(id) = guard.as_ref() {
                return Ok(id.clone());
            }
        }
        let id = self.create_vm().await?;
        {
            let mut guard = self.vm_id.write().await;
            *guard = Some(id.clone());
        }
        Ok(id)
    }

    /// Run an exec call against `vm_id` and normalize the response.
    async fn exec_on(&self, vm_id: &str, wrapped: &str) -> Result<(String, String, i32), ToolError> {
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

        // Precedence: __CLAW_EXIT__ > __CMD_DONE__ > daemon.exit_code > 0.
        let exit_code = if stdout_raw.contains(CLAW_EXIT_PREFIX) || stdout_raw.contains(CMD_DONE_PREFIX) {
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

        Ok((clean_stdout, stderr, exit_code))
    }

    /// Execute a shell command inside the VM, provisioning lazily if needed.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors.
    pub async fn exec(&self, command: &str) -> Result<(String, String, i32), ToolError> {
        let vm_id = self.ensure_vm().await?;
        let wrapped = build_wrapped_command(command);
        self.exec_on(&vm_id, &wrapped).await
    }

    /// Execute a command inside a specific VM by id.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors.
    pub async fn exec_in_vm(&self, vm_id: &str, command: &str) -> Result<(String, String, i32), ToolError> {
        let wrapped = build_wrapped_command(command);
        self.exec_on(vm_id, &wrapped).await
    }

    /// Read a file from the VM via base64 (lossless, handles non-ASCII and tabs).
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors or file read failures.
    pub async fn read_file(&self, path: &str) -> Result<Vec<u8>, ToolError> {
        let cmd = format!("base64 < '{}'", path.replace('\'', r"'\''"));
        let (stdout, _, exit_code) = self.exec(&cmd).await?;
        if exit_code != 0 {
            return Err(ToolError::new(format!("read_file failed with exit code {exit_code}")));
        }
        base64_decode(stdout.trim())
            .ok_or_else(|| ToolError::new("read_file: invalid base64 output"))
    }

    /// Write a file to the VM via base64 (lossless, creates parent dirs).
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors or file write failures.
    pub async fn write_file(&self, path: &str, content: &[u8]) -> Result<(), ToolError> {
        let encoded = base64_encode(content);
        let parent = std::path::Path::new(path)
            .parent()
            .and_then(|p| p.to_str())
            .unwrap_or("/");
        let cmd = format!(
            "mkdir -p '{}'; echo '{}' | base64 -d > '{}'",
            parent.replace('\'', r"'\''"),
            encoded,
            path.replace('\'', r"'\''")
        );
        let (_, _, exit_code) = self.exec(&cmd).await?;
        if exit_code != 0 {
            return Err(ToolError::new(format!("write_file failed with exit code {exit_code}")));
        }
        Ok(())
    }

    /// Take a Merkle copy-on-write checkpoint of the active VM and return its
    /// id.
    ///
    /// # Errors
    ///
    /// Returns [`ToolError`] when no VM was provisioned; propagates HTTP/decode errors.
    pub async fn checkpoint(&self) -> Result<String, ToolError> {
        let vm_id = self
            .current_vm_id()
            .await
            .ok_or_else(|| ToolError::new("checkpoint: no active VM"))?;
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
            .ok_or_else(|| {
                ToolError::new("checkpoint response missing daemon.ckpt_id/checkpoint_id/ckpt_id/id")
            })
    }

    /// Fork a new microVM from a checkpoint id (Merkle CoW clone).
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors.
    pub async fn fork_from_checkpoint(&self, ckpt_id: &str) -> Result<String, ToolError> {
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
        resp.resolved_vm_id().ok_or_else(|| {
            ToolError::new("fork sandbox response missing vm_id/id/daemon.vm_id")
        })
    }

    /// Hibernate the active VM at `$0/hr` idle billing.
    ///
    /// # Errors
    ///
    /// Returns [`ToolError`] when no VM is provisioned.
    pub async fn sleep(&self) -> Result<(), ToolError> {
        let vm_id = self
            .current_vm_id()
            .await
            .ok_or_else(|| ToolError::new("sleep: no active VM"))?;
        let url = format!("{}/sandboxes/{vm_id}/sleep", self.base());
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "sleep").await
    }

    /// Wake a hibernated VM.
    ///
    /// # Errors
    ///
    /// Returns [`ToolError`] when no VM is provisioned.
    pub async fn wake(&self) -> Result<(), ToolError> {
        let vm_id = self
            .current_vm_id()
            .await
            .ok_or_else(|| ToolError::new("wake: no active VM"))?;
        let url = format!("{}/sandboxes/{vm_id}/wake", self.base());
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "wake").await
    }

    /// Destroy the active VM. `404` is treated as idempotent success.
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP/transport errors.
    pub async fn destroy(&self) -> Result<(), ToolError> {
        let vm_id = self
            .current_vm_id()
            .await
            .ok_or_else(|| ToolError::new("destroy: no active VM"))?;
        self.destroy_vm(&vm_id).await
    }

    /// Destroy a specific VM by id. `404` is treated as idempotent success.
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP/transport errors.
    pub async fn destroy_vm(&self, vm_id: &str) -> Result<(), ToolError> {
        let url = self.sandbox_url(vm_id);
        let resp = self
            .client
            .delete(&url)
            .bearer_auth(&self.cfg.api_key)
            .send()
            .await
            .map_err(|e| ToolError::new(format!("ChronoVM destroy failed: {e}")))?;
        let status = resp.status();
        if status.is_success() || status.as_u16() == 404 {
            // Clear the cached vm_id if it matches.
            {
                let mut guard = self.vm_id.write().await;
                if guard.as_deref() == Some(vm_id) {
                    *guard = None;
                }
            }
            Ok(())
        } else {
            let text = resp.text().await.unwrap_or_default();
            Err(ToolError::new(format!("ChronoVM destroy failed: HTTP {status}: {text}")))
        }
    }
}

// =====================================================================
// ChronoVMToolExecutor (sync ToolExecutor wrapper)
// =====================================================================

/// Synchronous ChronoVM tool executor that wraps [`AsyncChronoVMExecutor`]
/// with a dedicated `tokio::runtime::Runtime`.
pub struct ChronoVMToolExecutor {
    runtime: tokio::runtime::Runtime,
    executor: AsyncChronoVMExecutor,
}

impl ChronoVMToolExecutor {
    /// Build a sync tool executor with an explicit config and a dedicated
    /// single-threaded Tokio runtime.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVMExecutorConfig::from_env`] and HTTP client errors.
    pub fn new(cfg: ChronoVMExecutorConfig) -> Result<Self, ToolError> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| ToolError::new(format!("tokio runtime: {e}")))?;
        let executor = AsyncChronoVMExecutor::new(cfg)?;
        Ok(Self { runtime, executor })
    }

    /// Build a sync tool executor from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVMExecutorConfig::from_env`] and HTTP client errors.
    pub fn from_env() -> Result<Self, ToolError> {
        Self::new(ChronoVMExecutorConfig::from_env()?)
    }

    /// Return the currently active microVM id, if provisioned.
    #[must_use]
    pub fn current_vm_id(&self) -> Option<String> {
        self.runtime.block_on(self.executor.current_vm_id())
    }

    /// Destroy the active microVM (404 treated as idempotent success).
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors or missing-VM error.
    pub fn destroy(&self) -> Result<(), ToolError> {
        self.runtime.block_on(self.executor.destroy())
    }
}

impl ToolExecutor for ChronoVMToolExecutor {
    fn execute(&mut self, tool_name: &str, input: &str) -> Result<String, ToolError> {
        self.runtime.block_on(async {
            let input_json: serde_json::Value = serde_json::from_str(input)
                .map_err(|e| ToolError::new(format!("invalid JSON input: {e}")))?;

            match tool_name {
                "bash" | "shell" | "run_command" => {
                    let command = input_json
                        .get("command")
                        .and_then(|v| v.as_str())
                        .ok_or_else(|| ToolError::new("bash tool requires {\"command\":\"...\"}"))?;
                    let (stdout, stderr, exit_code) = self.executor.exec(command).await?;
                    let result = serde_json::json!({
                        "stdout": stdout,
                        "stderr": stderr,
                        "exit_code": exit_code,
                    });
                    serde_json::to_string(&result)
                        .map_err(|e| ToolError::new(format!("serialize result: {e}")))
                }
                "read_file" => {
                    let path = input_json
                        .get("path")
                        .and_then(|v| v.as_str())
                        .ok_or_else(|| ToolError::new("read_file tool requires {\"path\":\"...\"}"))?;
                    let bytes = self.executor.read_file(path).await?;
                    let encoded = base64_encode(&bytes);
                    let result = match String::from_utf8(bytes) {
                        Ok(text) => serde_json::json!({
                            "path": path,
                            "content": text,
                            "content_base64": encoded,
                            "encoding": "utf-8",
                        }),
                        Err(_) => serde_json::json!({
                            "path": path,
                            "content": encoded,
                            "content_base64": encoded,
                            "encoding": "base64",
                        }),
                    };
                    serde_json::to_string(&result)
                        .map_err(|e| ToolError::new(format!("serialize result: {e}")))
                }
                "write_file" => {
                    let path = input_json
                        .get("path")
                        .and_then(|v| v.as_str())
                        .ok_or_else(|| ToolError::new("write_file tool requires {\"path\":\"...\"}"))?;
                    let content_str = input_json
                        .get("content")
                        .and_then(|v| v.as_str())
                        .ok_or_else(|| ToolError::new("write_file tool requires {\"content\":\"...\"}"))?;
                    let encoding = input_json
                        .get("encoding")
                        .and_then(|v| v.as_str())
                        .unwrap_or("utf-8");
                    let bytes = if encoding.eq_ignore_ascii_case("base64") {
                        base64_decode(content_str)
                            .ok_or_else(|| ToolError::new("write_file: invalid base64 content"))?
                    } else {
                        content_str.as_bytes().to_vec()
                    };
                    self.executor.write_file(path, &bytes).await?;
                    let result = serde_json::json!({
                        "path": path,
                        "ok": true,
                    });
                    serde_json::to_string(&result)
                        .map_err(|e| ToolError::new(format!("serialize result: {e}")))
                }
                "checkpoint" => {
                    let ckpt_id = self.executor.checkpoint().await?;
                    let result = serde_json::json!({
                        "checkpoint_id": ckpt_id,
                    });
                    serde_json::to_string(&result)
                        .map_err(|e| ToolError::new(format!("serialize result: {e}")))
                }
                "fork" => {
                    let ckpt_id = input_json
                        .get("checkpoint_id")
                        .and_then(|v| v.as_str())
                        .ok_or_else(|| ToolError::new("fork tool requires {\"checkpoint_id\":\"...\"}"))?;
                    let vm_id = self.executor.fork_from_checkpoint(ckpt_id).await?;
                    let result = serde_json::json!({
                        "vm_id": vm_id,
                    });
                    serde_json::to_string(&result)
                        .map_err(|e| ToolError::new(format!("serialize result: {e}")))
                }
                "sleep" => {
                    self.executor.sleep().await?;
                    let result = serde_json::json!({
                        "ok": true,
                    });
                    serde_json::to_string(&result)
                        .map_err(|e| ToolError::new(format!("serialize result: {e}")))
                }
                "wake" => {
                    self.executor.wake().await?;
                    let result = serde_json::json!({
                        "ok": true,
                    });
                    serde_json::to_string(&result)
                        .map_err(|e| ToolError::new(format!("serialize result: {e}")))
                }
                unknown => Err(ToolError::new(format!("unknown tool: {unknown}"))),
            }
        })
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod executor_tests;