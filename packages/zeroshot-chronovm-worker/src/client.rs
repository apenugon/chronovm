//! ChronoVM Edge REST client: configuration, wire payloads, JSON
//! normalization, and the POSIX shell helpers shared by the zeroshot
//! cluster worker backend.
//!
//! Every rule in this module exists because the live ChronoVM Edge API
//! behaves a specific way; the doc comments record the exact wire shape so a
//! future refactor cannot silently regress it.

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
pub const EXIT_SENTINEL_PREFIX: &str = "__ZS_CVM_EXIT__:";

/// Marker appended by the ChronoVM guest daemon after the wrapper script
/// completes.
pub const CMD_DONE_PREFIX: &str = "__CMD_DONE__:";

/// Exit code reported when no sentinel is present at all.
pub const UNKNOWN_EXIT_CODE: i32 = 0;

/// Configuration for the zeroshot ChronoVM worker backend.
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

    /// Safe environment lookup helper for tests and callers: returns `None`
    /// when unset/empty, `Some(trimmed)` when present.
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

    /// Builder: override the vCPU count.
    #[must_use]
    pub fn with_vcpus(mut self, v: u32) -> Self {
        self.vcpus = v;
        self
    }

    /// Builder: override the memory (MiB).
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

/// Nested `daemon` object in a create response.
#[derive(Debug, Deserialize)]
pub struct DaemonCreate {
    #[serde(default)]
    vm_id: Option<String>,
}

/// Request body for `POST /edge/v1/sandboxes/{id}/exec`.
///
/// CRITICAL: the field is `command` — never `cmd`.
#[derive(Debug, Clone, Serialize)]
pub struct ExecRequestPayload {
    /// Shell command to run.
    pub command: String,
}

/// Decoded `POST /edge/v1/sandboxes/{id}/exec` response.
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

/// Nested `daemon` object returned by ChronoVM Edge `/exec`.
#[derive(Debug, Deserialize)]
pub struct DaemonExec {
    #[serde(default)]
    clean_stdout: Option<String>,
    #[serde(default)]
    stdout: Option<String>,
    #[serde(default)]
    stderr: Option<String>,
    #[serde(default)]
    exit_code: Option<i32>,
}

impl CreateSandboxResponse {
    /// Extract the public sandbox id from the response.
    ///
    /// Wire rule: ALWAYS parse top-level `vm_id` -> `sandbox_id` -> `id`
    /// FIRST (NEVER prefer `daemon.vm_id`!).
    #[must_use]
    pub fn extract_sandbox_id(&self) -> Option<String> {
        fn pick(v: &Option<String>) -> Option<String> {
            v.as_ref()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        }
        pick(&self.vm_id)
            .or_else(|| pick(&self.sandbox_id))
            .or_else(|| pick(&self.id))
            .or_else(|| self.daemon.as_ref().and_then(|d| pick(&d.vm_id)))
    }
}

impl ExecResponse {
    /// Extract stdout from the response (`daemon.clean_stdout` / `daemon.stdout` or top-level `stdout`).
    #[must_use]
    pub fn stdout(&self) -> &str {
        self.stdout
            .as_deref()
            .or_else(|| {
                self.daemon
                    .as_ref()
                    .and_then(|d| d.clean_stdout.as_deref().or(d.stdout.as_deref()))
            })
            .unwrap_or("")
    }

    /// Extract stderr from the response.
    #[must_use]
    pub fn stderr(&self) -> &str {
        self.stderr
            .as_deref()
            .or_else(|| self.daemon.as_ref().and_then(|d| d.stderr.as_deref()))
            .unwrap_or("")
    }

    /// Extract exit code from the response.
    #[must_use]
    pub fn exit_code(&self) -> i32 {
        self.exit_code
            .or_else(|| self.daemon.as_ref().and_then(|d| d.exit_code))
            .unwrap_or(UNKNOWN_EXIT_CODE)
    }
}

// ---- POSIX shell helpers ----

/// Shell-quote a value for safe interpolation into a POSIX shell command.
///
/// Uses single quotes with the standard `'\''` escape for embedded
/// single quotes.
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
/// CRITICAL: whenever `timeout_secs` is set, ALWAYS wrap `cd && cmd` inside
/// `timeout <secs> sh -c <shell_quoted_inner>` so POSIX `timeout` NEVER tries
/// to exec the shell builtin `cd` directly!
#[must_use]
pub fn build_command_with_timeout(cmd: &str, cwd: Option<&str>, timeout_secs: Option<u64>) -> String {
    let inner = match cwd.map(str::trim).filter(|s| !s.is_empty()) {
        Some(dir) => format!("cd {} && {cmd}", shell_quote(dir)),
        None => cmd.to_string(),
    };
    if let Some(secs) = timeout_secs.filter(|&s| s > 0) {
        format!("timeout {secs} sh -c {}", shell_quote(&inner))
    } else {
        inner
    }
}

/// Wrap `cmd` with the `__ZS_CVM_EXIT__` exit-code sentinel footer.
///
/// ```text
/// (cmd)
/// __rc=$?; printf '\n__ZS_CVM_EXIT__:%s\n' "$__rc"
/// ```
///
/// CRITICAL: the `printf` format MUST use `%s` with `"$__rc"` as a separate
/// argv — never `$__rc` inside single quotes!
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

/// Render a base64 file-read script: base64-encode the file to stdout.
///
/// ```text
/// base64 <quoted>
/// ```
#[must_use]
pub fn build_read_file_script(path: &str) -> String {
    format!("base64 {}", shell_quote(path))
}

/// Extract the exit code from a raw stdout blob and strip BOTH sentinels.
///
/// `__ZS_CVM_EXIT__:<code>` (adapter wrapper) takes precedence over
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

/// Extract a checkpoint id from a `POST .../checkpoint` JSON response.
///
/// Prefers `daemon.ckpt_id` (the live Edge shape), falling back to top-level
/// `ckpt_id` / `checkpoint_id` / `id`.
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