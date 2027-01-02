//! ChronoVM Edge REST client: config, wire payloads, JSON normalization and
//! the POSIX shell helpers shared by the ACP terminal dispatcher.
use std::env;

use serde::{Deserialize, Serialize};

use crate::error::Error;

/// Default ChronoVM Edge REST base URL.
pub const DEFAULT_BASE_URL: &str = "https://chronovm.com";

/// Environment variable name for the ChronoVM API key.
pub const API_KEY_ENV: &str = "CHRONOVM_API_KEY";

/// Environment variable name for overriding the ChronoVM Edge base URL.
pub const BASE_URL_ENV: &str = "CHRONOVM_BASE_URL";

/// Default sandbox template on ChronoVM Edge (2 vCPU / 2 GiB, cheapest tier).
pub const DEFAULT_TEMPLATE: &str = "coding-agent";

/// Default vCPU count for newly created sandboxes.
pub const DEFAULT_VCPUS: u32 = 2;

/// Default memory (MiB) for newly created sandboxes.
pub const DEFAULT_MEM_MIB: u32 = 2048;

/// Adapter exit sentinel emitted by the in-VM wrapper so the inner command's
/// exit code survives ChronoVM's own daemon framing.
pub const EXIT_SENTINEL_PREFIX: &str = "__ACP_CVM_EXIT__:";

/// Marker appended by ChronoVM's guest daemon after the wrapper script
/// completes.
pub const CMD_DONE_PREFIX: &str = "__CMD_DONE__:";

/// Sentinel emitted when no exit sentinel is found at all.
pub const UNKNOWN_EXIT_CODE: i32 = 0;

/// Poll interval used while waiting for a terminal process to exit.
pub const WAIT_POLL_INTERVAL_MS: u64 = 100;

/// Configuration for the ACP ChronoVM dispatcher.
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
    /// Build a config with explicit values, normalizing trailing slashes and
    /// filling defaults for `template` / `vcpus` / `mem_mib`.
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
    /// Returns [`Error::MissingApiKey`] when [`API_KEY_ENV`] is unset or
    /// empty.
    pub fn from_env() -> Result<Self, Error> {
        let api_key = Self::from_lookup(API_KEY_ENV).ok_or(Error::MissingApiKey)?;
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
///
/// CRITICAL: the fields are `template` / `vcpus` / `mem_mib` — never
/// `vcpu` or `memory_mb`.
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
    /// Resolve the sandbox id: top-level `vm_id` → `sandbox_id` → `id`
    /// FIRST; `daemon.vm_id` / `daemon.sandbox_id` only as a last-resort
    /// fallback.
    ///
    /// CRITICAL: the live Edge puts the public sandbox id at top-level
    /// `vm_id` (e.g. `sbx-...`); `daemon.vm_id` is internally tenant-prefixed,
    /// so it must NEVER win over the top-level fields.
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

/// Build a POSIX shell command with an optional `timeout` prefix and `cd`
/// into `cwd` if provided, followed by the inner command.
///
/// ```text
/// timeout <secs> sh -c 'cd <cwd> && <cmd>'
/// ```
///
/// Wraps `cd && cmd` inside `sh -c` whenever `timeout` is active so POSIX
/// `timeout` never tries to exec the shell builtin `cd` directly.
#[must_use]
pub fn build_command_with_timeout(cmd: &str, cwd: Option<&str>, timeout_secs: Option<u64>) -> String {
    let inner = if let Some(dir) = cwd {
        format!("cd {} && {cmd}", shell_quote(dir))
    } else {
        cmd.to_string()
    };
    if let Some(secs) = timeout_secs.filter(|&s| s > 0) {
        format!("timeout {secs} sh -c {}", shell_quote(&inner))
    } else {
        inner
    }
}

/// Wrap `cmd` with the `__ACP_CVM_EXIT__` exit-code sentinel footer.
///
/// ```text
/// (cmd)
/// __rc=$?; printf '\n__ACP_CVM_EXIT__:%s\n' "$__rc"
/// ```
///
/// CRITICAL: the `printf` format MUST use `%s` with `"$__rc"` passed as a
/// separate argument — never `$__rc` interpolated inside single quotes
/// (which would print the literal text `$__rc`).
#[must_use]
pub fn build_wrapped_command(cmd: &str) -> String {
    format!(
        "({cmd})\n__rc=$?; printf '\\n{EXIT_SENTINEL_PREFIX}%s\\n' \"$__rc\""
    )
}

/// Render a base64 file-write script: create the parent directory, decode
/// the base64 payload, and redirect it to the target path.
///
/// ```text
/// mkdir -p "$(dirname <quoted>)" && printf '%s' <quoted-b64> | base64 -d > <quoted>
/// ```
#[must_use]
pub fn build_write_file_script(path: &str, base64_payload: &str) -> String {
    let quoted_path = shell_quote(path);
    let quoted_b64 = shell_quote(base64_payload);
    format!(
        "mkdir -p \"$(dirname {quoted_path})\" && printf '%s' {quoted_b64} | base64 -d > {quoted_path}"
    )
}

/// Render a base64 file-read script (whole file): base64-encode the file to
/// stdout.
///
/// ```text
/// base64 <quoted>
/// ```
#[must_use]
pub fn build_read_file_script(path: &str) -> String {
    format!("base64 {}", shell_quote(path))
}

/// Render a base64 file-read script with 1-based line/limit slicing applied
/// in-VM (so large files never cross the wire in full):
///
/// ```text
/// sed -n '<start>,<end>p' <quoted> | base64
/// ```
///
/// `line` is a 1-based inclusive start; `limit` caps the number of lines.
/// `None` values open the range (`start` omitted, `end` = `$`).
#[must_use]
pub fn build_read_file_script_sliced(path: &str, line: Option<u32>, limit: Option<u32>) -> String {
    let quoted_path = shell_quote(path);
    let start = line.map(|l| l.to_string()).unwrap_or_else(|| "1".to_string());
    let end = match (line, limit) {
        (_, Some(n)) => (u64::from(line.unwrap_or(1)) + u64::from(n).saturating_sub(1)).to_string(),
        _ => "$".to_string(),
    };
    format!("sed -n '{start},{end}p' {quoted_path} | base64")
}

/// Extract the exit code from a raw stdout blob and strip BOTH sentinels.
///
/// `__ACP_CVM_EXIT__:<code>` (adapter wrapper) takes precedence over
/// `__CMD_DONE__:<code>` (ChronoVM guest daemon). Missing sentinels default
/// to exit code `0`.
#[must_use]
pub fn extract_exit_code(raw: &str) -> (String, i32) {
    let mut code: Option<i32> = None;
    let mut lines: Vec<&str> = Vec::new();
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
/// decoded bytes. ALL ASCII whitespace is stripped before decoding because
/// Linux `base64` wraps at 76 columns by default.
#[must_use]
pub fn decode_base64_lenient(payload: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    let cleaned: String = payload
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect();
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

/// Truncate `output` to at most `limit` BYTES on a UTF-8 boundary,
/// reporting whether truncation actually happened.
#[must_use]
pub fn truncate_to_byte_limit(output: &str, limit: Option<u64>) -> (String, bool) {
    let Some(limit) = limit.filter(|&l| l > 0) else {
        return (output.to_string(), false);
    };
    let limit = limit as usize;
    if output.len() <= limit {
        return (output.to_string(), false);
    }
    // Slice on a char boundary at or below `limit`.
    let mut cut = limit;
    while cut > 0 && !output.is_char_boundary(cut) {
        cut -= 1;
    }
    (output[..cut].to_string(), true)
}

/// Extract a checkpoint id from a `POST .../checkpoint` JSON response.
///
/// Prefers `daemon.ckpt_id` (the live Edge shape), falling back to
/// top-level `ckpt_id` / `checkpoint_id` / `id`.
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