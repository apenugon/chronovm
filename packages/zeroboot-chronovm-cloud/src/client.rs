//! ChronoVM Edge REST client helpers for Zeroboot cloud overflow.

use std::env;

use serde::{Deserialize, Serialize};

use crate::error::Error;

/// Default ChronoVM Edge REST base URL.
pub const DEFAULT_BASE_URL: &str = "https://chronovm.com";
/// Environment variable name for the ChronoVM API key.
pub const API_KEY_ENV: &str = "CHRONOVM_API_KEY";
/// Environment variable name for overriding the base URL.
pub const BASE_URL_ENV: &str = "CHRONOVM_BASE_URL";
/// Environment variable name for overriding the default workspace directory.
pub const WORKSPACE_DIR_ENV: &str = "CHRONOVM_WORKSPACE_DIR";
/// Default sandbox template.
pub const DEFAULT_TEMPLATE: &str = "coding-agent";
/// Default vCPU count.
pub const DEFAULT_VCPUS: u32 = 2;
/// Default memory (MiB).
pub const DEFAULT_MEM_MIB: u32 = 2048;
/// Default absolute workspace directory inside the microVM.
pub const DEFAULT_WORKSPACE_DIR: &str = "/workspace";
/// Zeroboot exit sentinel emitted by the guest daemon wrapper.
pub const EXIT_SENTINEL_PREFIX: &str = "__ZEROBOOT_CVM_EXIT__:";
/// Guest daemon marker.
pub const CMD_DONE_PREFIX: &str = "__CMD_DONE__:";
/// Exit code assumed when no sentinel is present.
pub const UNKNOWN_EXIT_CODE: i32 = 0;

/// Configuration for ChronoVM-backed Zeroboot cloud overflow.
#[derive(Debug, Clone)]
pub struct ChronoVmConfig {
    /// Base URL of the ChronoVM Edge REST API.
    pub base_url: String,
    /// Bearer API key.
    pub api_key: String,
    /// Template id.
    pub template: String,
    /// Default vCPU count.
    pub vcpus: u32,
    /// Default memory (MiB).
    pub mem_mib: u32,
    /// Default workspace directory.
    pub workspace_dir: String,
}

impl ChronoVmConfig {
    /// Build a config with explicit values and defaults.
    #[must_use]
    pub fn new(base_url: impl Into<String>, api_key: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            api_key: api_key.into(),
            template: DEFAULT_TEMPLATE.to_string(),
            vcpus: DEFAULT_VCPUS,
            mem_mib: DEFAULT_MEM_MIB,
            workspace_dir: DEFAULT_WORKSPACE_DIR.to_string(),
        }
    }

    /// Safe environment lookup helper (trims, filters empty).
    #[must_use]
    pub fn from_lookup(key: &str) -> Option<String> {
        env::var(key)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    /// Build config from env vars.
    ///
    /// # Errors
    /// Returns [`Error::MissingApiKey`] when `CHRONOVM_API_KEY` is unset or blank.
    pub fn from_env() -> Result<Self, Error> {
        let api_key = Self::from_lookup(API_KEY_ENV).ok_or(Error::MissingApiKey)?;
        let base_url =
            Self::from_lookup(BASE_URL_ENV).unwrap_or_else(|| DEFAULT_BASE_URL.to_string());
        let workspace_dir = Self::from_lookup(WORKSPACE_DIR_ENV)
            .unwrap_or_else(|| DEFAULT_WORKSPACE_DIR.to_string());
        Ok(Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key,
            template: DEFAULT_TEMPLATE.to_string(),
            vcpus: DEFAULT_VCPUS,
            mem_mib: DEFAULT_MEM_MIB,
            workspace_dir,
        })
    }

    /// Override template.
    #[must_use]
    pub fn with_template(mut self, template: impl Into<String>) -> Self {
        self.template = template.into();
        self
    }

    /// Override vCPU count.
    #[must_use]
    pub fn with_vcpus(mut self, v: u32) -> Self {
        self.vcpus = v;
        self
    }

    /// Override memory (MiB).
    #[must_use]
    pub fn with_mem_mib(mut self, mib: u32) -> Self {
        self.mem_mib = mib;
        self
    }

    /// Override workspace dir.
    #[must_use]
    pub fn with_workspace_dir(mut self, dir: impl Into<String>) -> Self {
        self.workspace_dir = dir.into();
        self
    }
}

/// Request body for create/fork.
#[derive(Debug, Clone, Serialize)]
pub struct CreateSandboxRequest {
    /// Template id or checkpoint id.
    pub template: String,
    /// vCPU count.
    pub vcpus: u32,
    /// Memory in MiB.
    pub mem_mib: u32,
}

/// Create/fork response.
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

/// Nested daemon create object.
#[derive(Debug, Deserialize)]
pub struct DaemonCreate {
    #[serde(default)]
    vm_id: Option<String>,
}

impl CreateSandboxResponse {
    /// Extract sandbox id with top-level priority, daemon fallback last.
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

/// Request body for exec.
#[derive(Debug, Clone, Serialize)]
pub struct ExecRequestPayload {
    /// Shell command to run.
    pub command: String,
}

/// Exec response.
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

/// Nested daemon exec object.
#[derive(Debug, Deserialize)]
pub struct DaemonExec {
    /// Clean stdout with daemon bookkeeping stripped.
    #[serde(default)]
    pub clean_stdout: Option<String>,
    /// Raw stdout.
    #[serde(default)]
    pub stdout: Option<String>,
    /// Raw stderr.
    #[serde(default)]
    pub stderr: Option<String>,
    /// Daemon-reported exit code.
    #[serde(default)]
    pub exit_code: Option<i32>,
}

/// Normalized exec outcome.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ExecOutcome {
    /// Clean stdout (sentinels stripped).
    pub stdout: String,
    /// Raw stderr.
    pub stderr: String,
    /// Exit code.
    pub exit_code: i32,
}

impl ExecOutcome {
    /// True when the command exited successfully.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

impl ExecResponse {
    /// Resolve raw stdout, preferring the daemon clean stream.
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

    /// Resolve raw stderr.
    #[must_use]
    pub fn raw_stderr(&self) -> String {
        self.daemon
            .as_ref()
            .and_then(|d| d.stderr.as_deref())
            .or(self.stderr.as_deref())
            .unwrap_or_default()
            .to_string()
    }

    /// Resolve daemon exit code with top-level fallback.
    #[must_use]
    pub fn daemon_exit_code(&self) -> i32 {
        self.daemon
            .as_ref()
            .and_then(|d| d.exit_code)
            .or(self.exit_code)
            .unwrap_or(UNKNOWN_EXIT_CODE)
    }

    /// Normalize into [`ExecOutcome`], preferring the sentinel exit code when
    /// the raw stdout carries one.
    #[must_use]
    pub fn into_outcome(self) -> ExecOutcome {
        let stdout_raw = self.raw_stdout();
        let sentinel_present = stdout_raw.contains(EXIT_SENTINEL_PREFIX)
            || stdout_raw.contains(CMD_DONE_PREFIX);
        let (clean_stdout, sentinel_code) = extract_exit_code(&stdout_raw);
        let exit_code = if sentinel_present {
            sentinel_code
        } else {
            self.daemon_exit_code()
        };
        ExecOutcome {
            stdout: clean_stdout,
            stderr: self.raw_stderr(),
            exit_code,
        }
    }
}

/// Quote a value for POSIX sh single-quoted literals.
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

/// Build POSIX `export KEY='VALUE'` env preamble lines.
#[must_use]
pub fn build_env_exports(env: &std::collections::HashMap<String, String>) -> String {
    let mut lines: Vec<String> = env
        .iter()
        .map(|(k, v)| format!("export {}={}", shell_quote(k), shell_quote(v)))
        .collect();
    lines.sort();
    if lines.is_empty() {
        String::new()
    } else {
        lines.join("\n")
    }
}

/// Build a `cd` + timeout + env-wrapped shell command.
#[must_use]
pub fn build_command_with_timeout(
    cmd: &str,
    cwd: Option<&str>,
    env: Option<&std::collections::HashMap<String, String>>,
    timeout_secs: Option<u64>,
) -> String {
    let env_preamble = env
        .map(build_env_exports)
        .filter(|s| !s.is_empty())
        .map(|s| format!("{s}\n"))
        .unwrap_or_default();

    let inner = match cwd.map(str::trim).filter(|s| !s.is_empty()) {
        Some(dir) => format!("cd {} && {cmd}", shell_quote(dir)),
        None => cmd.to_string(),
    };

    let with_env = if env_preamble.is_empty() {
        inner
    } else {
        format!("{}{}", env_preamble, inner)
    };

    if let Some(secs) = timeout_secs.filter(|&s| s > 0) {
        format!("timeout {secs} sh -c {}", shell_quote(&with_env))
    } else {
        with_env
    }
}

/// Wrap a command so the guest prints the Zeroboot exit sentinel.
#[must_use]
pub fn build_wrapped_command(cmd: &str) -> String {
    format!(
        "({cmd})\n__rc=$?; printf '\\n{EXIT_SENTINEL_PREFIX}%s\\n' \"$__rc\""
    )
}

/// Base64 file-write script.
#[must_use]
pub fn build_write_file_script(path: &str, base64_payload: &str) -> String {
    let quoted_path = shell_quote(path);
    let quoted_b64 = shell_quote(base64_payload);
    format!(
        "mkdir -p \"$(dirname {quoted_path})\" && printf '%s' {quoted_b64} | base64 -d > {quoted_path}"
    )
}

/// Base64 file-read script.
#[must_use]
pub fn build_read_file_script(path: &str) -> String {
    format!("base64 {}", shell_quote(path))
}

/// `mkdir -p` script.
#[must_use]
pub fn build_mkdir_script(path: &str) -> String {
    format!("mkdir -p {}", shell_quote(path))
}

/// Extract and strip sentinel exit codes from raw stdout.
///
/// Recognizes the Zeroboot sentinel first, then the generic guest daemon
/// marker. All sentinel lines are removed from the returned clean stdout.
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

/// Decode base64, tolerating embedded whitespace (guest `base64` wraps lines).
#[must_use]
pub fn decode_base64_lenient(payload: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    let cleaned: String = payload.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if cleaned.is_empty() {
        return Some(Vec::new());
    }
    base64::engine::general_purpose::STANDARD.decode(cleaned).ok()
}

/// Encode base64 as a single line.
#[must_use]
pub fn encode_base64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Extract a checkpoint id from a raw JSON checkpoint response.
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

/// Map an HTTP status error into the crate error taxonomy.
#[must_use]
pub fn map_status_error(status: reqwest::StatusCode, body: &str, operation: &'static str) -> Error {
    match status.as_u16() {
        401 | 403 => Error::Denied(format!("ChronoVM {operation}: HTTP {status}: {body}")),
        404 => Error::Unavailable(format!("ChronoVM {operation}: HTTP {status}: {body}")),
        409 => Error::Invalid(format!("ChronoVM {operation}: HTTP {status}: {body}")),
        429 | 503 => Error::Unavailable(format!("ChronoVM {operation}: HTTP {status}: {body}")),
        _ => Error::Http {
            operation,
            message: format!("HTTP {status}: {body}"),
        },
    }
}

/// Map a transport error into the crate error taxonomy.
#[must_use]
pub fn map_transport_error(e: reqwest::Error, operation: &'static str) -> Error {
    if e.is_connect() {
        Error::Unavailable(format!("ChronoVM {operation} connect failed: {e}"))
    } else {
        Error::Http {
            operation,
            message: e.to_string(),
        }
    }
}

/// True for timeout-like exits (`timeout(1)` SIGTERM and SIGKILL codes).
#[must_use]
pub const fn is_timeout_exit(exit_code: i32) -> bool {
    exit_code == 124 || exit_code == 137
}