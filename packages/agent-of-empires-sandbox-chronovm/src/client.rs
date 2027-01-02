// ChronoVM Edge REST client: config, wire payloads, JSON normalization and
// the POSIX shell-quoting helpers shared by the backend.
use std::collections::BTreeMap;
use std::env;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::ChronoVmError;

/// Default ChronoVM Edge REST base URL. Trailing `/edge/v1` is appended by
/// the client if absent, but the public default keeps parity with the docs.
pub const DEFAULT_BASE_URL: &str = "https://chronovm.com";

/// Environment variable name for the ChronoVM API key.
pub const API_KEY_ENV: &str = "CHRONOVM_API_KEY";

/// Environment variable name for overriding the ChronoVM Edge base URL.
pub const BASE_URL_ENV: &str = "CHRONOVM_BASE_URL";

/// Environment variable name for the sandbox template.
pub const TEMPLATE_ENV: &str = "CHRONOVM_TEMPLATE";

/// Environment variable name for the sandbox vCPU count.
pub const VCPUS_ENV: &str = "CHRONOVM_VCPUS";

/// Environment variable name for the sandbox memory (MiB).
pub const MEM_MIB_ENV: &str = "CHRONOVM_MEM_MIB";

/// Environment variable name for the remote working directory.
pub const REMOTE_CWD_ENV: &str = "CHRONOVM_REMOTE_CWD";

/// Environment variable name for the sandbox id prefix.
pub const SANDBOX_PREFIX_ENV: &str = "CHRONOVM_SANDBOX_PREFIX";

/// Default sandbox template on ChronoVM Edge.
pub const DEFAULT_TEMPLATE: &str = "coding-agent";

/// Default vCPU count for newly created sandboxes.
pub const DEFAULT_VCPUS: u32 = 4;

/// Default memory (MiB) for newly created sandboxes.
pub const DEFAULT_MEM_MIB: u32 = 4096;

/// Prefix used for lazily provisioned sandboxes by [`crate::backend::ChronoVmSandboxBackend`].
pub const DEFAULT_SANDBOX_PREFIX: &str = "aoe-sandbox-";

/// Adapter exit sentinel emitted by the in-VM wrapper so the inner command's
/// exit code survives ChronoVM's own daemon framing.
pub const EXIT_SENTINEL_PREFIX: &str = "__AOE_CVM_EXIT__:";

/// Marker appended by ChronoVM's guest daemon after the wrapper script
/// completes.
pub const CMD_DONE_PREFIX: &str = "__CMD_DONE__:";

/// Sentinel emitted when no exit sentinel is found at all.
pub const UNKNOWN_EXIT_CODE: i32 = 0;

/// Configuration for the ChronoVM sandbox backend.
#[derive(Debug, Clone)]
pub struct ChronoVmConfig {
    /// Full base URL of the ChronoVM Edge REST API (default
    /// [`DEFAULT_BASE_URL`]).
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

impl ChronoVmConfig {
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
    /// Returns [`ChronoVmError::MissingApiKey`] when [`API_KEY_ENV`] is
    /// unset or empty.
    pub fn from_env() -> Result<Self, ChronoVmError> {
        let api_key = Self::from_lookup(API_KEY_ENV).ok_or(ChronoVmError::MissingApiKey)?;
        let base_url = Self::from_lookup(BASE_URL_ENV).unwrap_or_else(|| DEFAULT_BASE_URL.to_string());
        let template = Self::from_lookup(TEMPLATE_ENV).unwrap_or_else(|| DEFAULT_TEMPLATE.to_string());
        let vcpus = Self::from_lookup(VCPUS_ENV)
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(DEFAULT_VCPUS);
        let mem_mib = Self::from_lookup(MEM_MIB_ENV)
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(DEFAULT_MEM_MIB);
        Ok(Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key,
            template,
            vcpus,
            mem_mib,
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

/// Request body for `POST /edge/v1/sandboxes` (create and fork).
#[derive(Debug, Clone, Serialize)]
pub struct CreateSandboxRequest {
    /// Template id (or checkpoint id when forking).
    pub template: String,
    /// vCPU count.
    pub vcpus: u32,
    /// Memory in MiB.
    pub mem_mib: u32,
}

impl CreateSandboxRequest {
    /// Build a create request from a template and the config defaults.
    #[must_use]
    pub fn from_template(template: impl Into<String>, cfg: &ChronoVmConfig) -> Self {
        Self {
            template: template.into(),
            vcpus: cfg.vcpus,
            mem_mib: cfg.mem_mib,
        }
    }
}

/// Decoded `POST /edge/v1/sandboxes` response.
#[derive(Debug, Deserialize)]
pub struct CreateSandboxResponse {
    #[serde(default)]
    vm_id: Option<String>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    sandbox_id: Option<String>,
    #[serde(default)]
    daemon: Option<DaemonCreate>,
}

#[derive(Debug, Deserialize)]
struct DaemonCreate {
    #[serde(default)]
    vm_id: Option<String>,
    #[serde(default)]
    sandbox_id: Option<String>,
}

impl CreateSandboxResponse {
    /// Resolve the sandbox id: top-level `vm_id`, then `sandbox_id`, then
    /// `id`, then `daemon.vm_id` / `daemon.sandbox_id`.
    #[must_use]
    pub fn resolved_sandbox_id(self) -> Option<String> {
        self.vm_id
            .or(self.sandbox_id)
            .or(self.id)
            .or_else(|| self.daemon.as_ref().and_then(|d| d.vm_id.clone()))
            .or_else(|| self.daemon.as_ref().and_then(|d| d.sandbox_id.clone()))
            .filter(|s| !s.is_empty())
    }
}

/// Request body for `POST /edge/v1/sandboxes/{id}/exec`. The field MUST be
/// named `command`, never `cmd`.
#[derive(Debug, Serialize)]
pub struct ExecRequestPayload<'a> {
    /// The shell command to run.
    pub command: &'a str,
}

/// Decoded `POST /edge/v1/sandboxes/{id}/exec` response. Live Edge nests
/// output inside `daemon`, so both shapes are supported.
#[derive(Debug, Deserialize)]
pub struct ExecResponse {
    #[serde(default)]
    stdout: Option<String>,
    #[serde(default)]
    stderr: Option<String>,
    #[serde(default)]
    exit_code: Option<i32>,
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

impl ExecResponse {
    /// Raw stdout: prefer `daemon.clean_stdout`, then `daemon.stdout`, then
    /// top-level `stdout`.
    #[must_use]
    pub fn raw_stdout(&self) -> String {
        if let Some(d) = self.daemon.as_ref() {
            if let Some(s) = d.clean_stdout.as_deref() {
                return s.to_string();
            }
            if let Some(s) = d.stdout.as_deref() {
                return s.to_string();
            }
        }
        self.stdout.clone().unwrap_or_default()
    }

    /// Raw stderr: prefer `daemon.stderr`, then top-level `stderr`.
    #[must_use]
    pub fn raw_stderr(&self) -> String {
        self.daemon
            .as_ref()
            .and_then(|d| d.stderr.as_deref())
            .or(self.stderr.as_deref())
            .unwrap_or_default()
            .to_string()
    }

    /// Exit code fallback when no sentinel is present: `daemon.exit_code`,
    /// then top-level `exit_code`, then [`UNKNOWN_EXIT_CODE`].
    #[must_use]
    pub fn daemon_exit_code(&self) -> i32 {
        self.daemon
            .as_ref()
            .and_then(|d| d.exit_code)
            .or(self.exit_code)
            .unwrap_or(UNKNOWN_EXIT_CODE)
    }

    /// Whether the raw stdout carried either exit sentinel.
    #[must_use]
    pub fn has_sentinel(&self) -> bool {
        let raw = self.raw_stdout();
        raw.contains(EXIT_SENTINEL_PREFIX) || raw.contains(CMD_DONE_PREFIX)
    }
}

/// Quote `val` for POSIX `sh`: wrap in single quotes, escaping embedded
/// single quotes as `'\''`.
#[must_use]
pub fn shell_quote(val: &str) -> String {
    let mut out = String::with_capacity(val.len() + 2);
    out.push('\'');
    for ch in val.chars() {
        if ch == '\'' {
            out.push_str(r"'\''");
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

/// Render an env map into a sorted, deterministic prefix of POSIX
/// `export KEY='escaped_val';` statements. Invalid key names are skipped
/// (never interpolated raw), preventing shell injection through the env map.
#[must_use]
pub fn render_env_prefix(env: &BTreeMap<String, String>) -> String {
    let mut out = String::new();
    for (key, value) in env {
        if !valid_env_key(key) {
            continue;
        }
        out.push_str("export ");
        out.push_str(key);
        out.push('=');
        out.push_str(&shell_quote(value));
        out.push(';');
    }
    out
}

/// Wrap `cmd` with validated env exports plus the `__AOE_CVM_EXIT__`
/// exit-code sentinel footer.
///
/// ```text
/// (export K='v'; cmd)
/// __rc=$?; printf '\n__AOE_CVM_EXIT__:%s\n' "$__rc"
/// ```
#[must_use]
pub fn build_wrapped_command(cmd: &str, env: &BTreeMap<String, String>) -> String {
    let prefix = render_env_prefix(env);
    format!(
        "({prefix}{cmd})\n__rc=$?; printf '\\n{EXIT_SENTINEL_PREFIX}%s\\n' \"$__rc\""
    )
}

/// Render `program` + `args` as a single POSIX shell command line with each
/// token safely single-quoted.
#[must_use]
pub fn render_command_line(program: &Path, args: &[String]) -> String {
    let mut parts = Vec::with_capacity(args.len() + 1);
    parts.push(shell_quote(&program.to_string_lossy()));
    for arg in args {
        parts.push(shell_quote(arg));
    }
    parts.join(" ")
}

/// Extract the exit code from a raw stdout blob and strip BOTH sentinels.
///
/// `__AOE_CVM_EXIT__:<code>` (adapter wrapper) takes precedence over
/// `__CMD_DONE__:<code>` (ChronoVM guest daemon). Missing sentinels default
/// to exit code `0`.
#[must_use]
pub fn extract_exit_code(raw: &str) -> (String, i32) {
    let mut code: Option<i32> = None;
    let mut lines: Vec<&str> = Vec::with_capacity(4);
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(EXIT_SENTINEL_PREFIX) {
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

/// Normalize a raw base64 payload (with or without whitespace/newlines) into
/// decoded bytes. Invalid characters are ignored so both wrapped and
/// unwrapped base64 decode identically.
#[must_use]
pub fn decode_base64_lenient(payload: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    let cleaned: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
    if cleaned.is_empty() {
        return Some(Vec::new());
    }
    base64::engine::general_purpose::STANDARD
        .decode(cleaned)
        .ok()
}

/// Encode bytes as standard base64 (single line).
#[must_use]
pub fn encode_base64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}