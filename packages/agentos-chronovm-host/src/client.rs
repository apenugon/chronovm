//! ChronoVM Edge REST client: config, wire payloads, JSON normalization and
//! the POSIX shell-rendering helpers shared by the agentos HostExecution impl.
use std::env;

use serde::{Deserialize, Serialize};

use crate::error::ChronoVmError;

/// Default ChronoVM Edge REST base URL.
pub const DEFAULT_BASE_URL: &str = "https://chronovm.com";

/// Environment variable name for the ChronoVM API key.
pub const API_KEY_ENV: &str = "CHRONOVM_API_KEY";

/// Environment variable name for overriding the ChronoVM Edge base URL.
pub const BASE_URL_ENV: &str = "CHRONOVM_BASE_URL";

/// Default sandbox template on ChronoVM Edge.
pub const DEFAULT_TEMPLATE: &str = "base";

/// Default vCPU count for newly created sandboxes.
pub const DEFAULT_VCPUS: u32 = 2;

/// Default memory (MiB) for newly created sandboxes.
pub const DEFAULT_MEM_MIB: u32 = 2048;

/// Default timeout in seconds for exec commands.
pub const DEFAULT_EXEC_TIMEOUT_SECS: u32 = 60;

/// Adapter exit sentinel emitted by the in-VM wrapper so the inner command's
/// exit code survives ChronoVM's own daemon framing.
pub const EXIT_SENTINEL_PREFIX: &str = "__AGENTOS_CVM_EXIT__:";

/// Marker appended by ChronoVM's guest daemon after the wrapper script
/// completes.
pub const CMD_DONE_PREFIX: &str = "__CMD_DONE__:";

/// Sentinel emitted when no exit sentinel is found at all.
pub const UNKNOWN_EXIT_CODE: i32 = 0;

/// Configuration for the ChronoVM agentos host.
#[derive(Debug, Clone)]
pub struct ChronoVmConfig {
    /// Full base URL of the ChronoVM Edge REST API (default
    /// [`DEFAULT_BASE_URL`]).
    pub base_url: String,
    /// Bearer API key.
    pub api_key: String,
    /// Template id used when provisioning new sandboxes.
    pub template: String,
    /// vCPU count for newly created sandboxes.
    pub vcpus: u32,
    /// Memory (MiB) for newly created sandboxes.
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
    /// `None` when unset/empty, `Some(trimmed)` when present.
    #[must_use]
    pub fn from_lookup(key: &str) -> Option<String> {
        env::var(key)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    /// Build a config from environment variables, falling back to
    /// [`DEFAULT_BASE_URL`].
    ///
    /// # Errors
    ///
    /// Returns [`ChronoVmError::MissingApiKey`] when [`API_KEY_ENV`] is
    /// unset or empty.
    pub fn from_env() -> Result<Self, ChronoVmError> {
        let api_key = Self::from_lookup(API_KEY_ENV).ok_or(ChronoVmError::MissingApiKey)?;
        let base_url =
            Self::from_lookup(BASE_URL_ENV).unwrap_or_else(|| DEFAULT_BASE_URL.to_string());
        Ok(Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key,
            template: DEFAULT_TEMPLATE.to_string(),
            vcpus: DEFAULT_VCPUS,
            mem_mib: DEFAULT_MEM_MIB,
        })
    }

    /// Builder: override the template.
    #[must_use]
    pub fn with_template(mut self, template: impl Into<String>) -> Self {
        self.template = template.into();
        self
    }

    /// Builder: override vcpus.
    #[must_use]
    pub fn with_vcpus(mut self, v: u32) -> Self {
        self.vcpus = v;
        self
    }

    /// Builder: override mem_mib.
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
    ///
    /// CRITICAL: The live Edge puts the public sandbox id at top-level
    /// `vm_id` (e.g. `sbx-...`); `daemon.vm_id` is internally tenant-prefixed.
    /// So top-level wins.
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

/// Render `env` pairs as `export KEY=VALUE` shell preamble lines.
///
/// Keys and values are individually shell-quoted, so arbitrary bytes survive.
/// Entries are sorted by key for deterministic rendering (callers pass a
/// `BTreeMap`, which is already ordered; this keeps the helper total).
#[must_use]
pub fn render_env_prelude(env: &[(String, String)]) -> String {
    let mut pairs: Vec<&(String, String)> = env.iter().collect();
    pairs.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = String::new();
    for (key, value) in pairs {
        if key.is_empty() {
            continue;
        }
        out.push_str(&format!(
            "export {}={}\n",
            shell_quote(key),
            shell_quote(value)
        ));
    }
    out
}

/// Render an `argv` vector as a POSIX shell command line, quoting every
/// element. An empty argv renders as `:` (a no-op).
#[must_use]
pub fn render_argv(argv: &[String]) -> String {
    if argv.is_empty() {
        return ":".to_string();
    }
    argv.iter()
        .map(|a| shell_quote(a))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Build a POSIX shell preamble with an optional `timeout` prefix and `cd`
/// into `cwd` if provided.
///
/// CRITICAL: `timeout` MUST come BEFORE `cd` so the timeout process is never
/// killed before it can set up the environment, and `cd` MUST use the
/// `cd <cwd> && ...` form so `timeout` never tries to exec the shell
/// builtin `cd`.
#[must_use]
pub fn build_command_with_timeout(cwd: Option<&str>, timeout_secs: u32) -> String {
    let mut result = String::new();
    if timeout_secs > 0 {
        result.push_str(&format!("timeout {timeout_secs} "));
    }
    if let Some(dir) = cwd {
        if !dir.is_empty() {
            result.push_str(&format!("cd {} && ", shell_quote(dir)));
        }
    }
    result
}

/// Wrap `cmd` with the `__AGENTOS_CVM_EXIT__` exit-code sentinel footer.
///
/// ```text
/// (cmd)
/// __rc=$?; printf '\n__AGENTOS_CVM_EXIT__:%s\n' "$__rc"
/// ```
///
/// CRITICAL: The `%s` format specifier MUST NOT be quoted (e.g. `'%s'` is
/// wrong); use `%s` followed by `"$__rc"` outside quotes.
#[must_use]
pub fn build_wrapped_command(cmd: &str) -> String {
    format!(
        "({cmd})\n__rc=$?; printf '\\n{EXIT_SENTINEL_PREFIX}%s\\n' \"$__rc\""
    )
}

/// Extract the exit code from a raw output blob and strip BOTH sentinels.
///
/// `__AGENTOS_CVM_EXIT__:<code>` (adapter wrapper) takes precedence over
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

/// Decode base64 payload (with or without whitespace/newlines) into bytes.
/// Invalid characters are ignored so both wrapped and unwrapped base64 decode
/// identically.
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

/// Pull the checkpoint id out of a checkpoint response: `daemon.ckpt_id`
/// first (the live Edge nests it there), then top-level `ckpt_id`,
/// `checkpoint_id`, `id`.
#[must_use]
pub fn extract_checkpoint_id(resp: &serde_json::Value) -> Option<String> {
    fn pick(v: &serde_json::Value) -> Option<String> {
        v.as_str().map(ToOwned::to_owned).filter(|s| !s.is_empty())
    }
    fn first_id(v: &serde_json::Value) -> Option<String> {
        ["ckpt_id", "checkpoint_id", "id"]
            .iter()
            .filter_map(|k| pick(v.get(k).unwrap_or(&serde_json::Value::Null)))
            .next()
    }
    resp.get("daemon")
        .and_then(first_id)
        .or_else(|| first_id(resp))
}