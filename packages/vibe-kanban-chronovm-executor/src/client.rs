// ChronoVM Edge REST client: config, wire payloads, JSON normalization and
// the POSIX shell-quoting helpers shared by the executor.
use std::collections::BTreeMap;
use std::env;

use serde::{Deserialize, Serialize};

use crate::error::ExecutorError;

/// Default ChronoVM Edge REST base URL.
pub const DEFAULT_BASE_URL: &str = "https://chronovm.com";

/// Environment variable name for the ChronoVM API key.
pub const API_KEY_ENV: &str = "CHRONOVM_API_KEY";

/// Environment variable name for overriding the ChronoVM Edge base URL.
pub const BASE_URL_ENV: &str = "CHRONOVM_BASE_URL";

/// Default sandbox template.
pub const DEFAULT_TEMPLATE: &str = "coding-agent";

/// Default vCPU count.
pub const DEFAULT_VCPUS: u32 = 4;

/// Default memory (MiB).
pub const DEFAULT_MEM_MIB: u32 = 4096;

/// Exit sentinel prefix.
pub const EXIT_SENTINEL_PREFIX: &str = "__VK_CVM_EXIT__:";

/// ChronoVM daemon exit marker.
pub const CMD_DONE_PREFIX: &str = "__CMD_DONE__:";

/// Sentinel emitted when no exit sentinel is found at all.
pub const UNKNOWN_EXIT_CODE: i32 = 0;

/// Configuration for the ChronoVM-backed executor.
#[derive(Debug, Clone)]
pub struct ChronoVmConfig {
    /// Full base URL of the ChronoVM Edge REST API.
    pub base_url: String,
    /// Bearer API key.
    pub api_key: String,
    /// Sandbox template.
    pub template: String,
    /// vCPU count.
    pub vcpus: u32,
    /// Memory in MiB.
    pub mem_mib: u32,
    /// Agent command to invoke (e.g., "claude").
    pub agent_command: String,
}

impl ChronoVmConfig {
    /// Build a config with explicit values.
    #[must_use]
    pub fn new(base_url: impl Into<String>, api_key: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            api_key: api_key.into(),
            template: DEFAULT_TEMPLATE.to_string(),
            vcpus: DEFAULT_VCPUS,
            mem_mib: DEFAULT_MEM_MIB,
            agent_command: "claude".to_string(),
        }
    }

    /// Safe environment lookup helper.
    #[must_use]
    pub fn from_lookup(key: &str) -> Option<String> {
        env::var(key)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    /// Build a config from environment variables.
    ///
    /// # Errors
    ///
    /// Returns [`ExecutorError::MissingApiKey`] when [`API_KEY_ENV`] is unset.
    pub fn from_env() -> Result<Self, ExecutorError> {
        let api_key = Self::from_lookup(API_KEY_ENV).ok_or(ExecutorError::MissingApiKey)?;
        let base_url =
            Self::from_lookup(BASE_URL_ENV).unwrap_or_else(|| DEFAULT_BASE_URL.to_string());
        let template = Self::from_lookup("CHRONOVM_TEMPLATE")
            .unwrap_or_else(|| DEFAULT_TEMPLATE.to_string());
        let vcpus = Self::from_lookup("CHRONOVM_VCPUS")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(DEFAULT_VCPUS);
        let mem_mib = Self::from_lookup("CHRONOVM_MEM_MIB")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(DEFAULT_MEM_MIB);
        Ok(Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key,
            template,
            vcpus,
            mem_mib,
            agent_command: "claude".to_string(),
        })
    }
}

// ---- Wire payloads ----

/// Request body for `POST /edge/v1/sandboxes`.
#[derive(Debug, Clone, Serialize)]
pub struct CreateSandboxRequest {
    /// Template id or checkpoint id.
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
    /// Resolve the sandbox id.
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

/// Request body for exec.
#[derive(Debug, Serialize)]
pub struct ExecRequestPayload<'a> {
    /// The shell command to run.
    pub command: &'a str,
}

/// Decoded exec response.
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
    /// Raw stdout.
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

    /// Raw stderr.
    #[must_use]
    pub fn raw_stderr(&self) -> String {
        self.daemon
            .as_ref()
            .and_then(|d| d.stderr.as_deref())
            .or(self.stderr.as_deref())
            .unwrap_or_default()
            .to_string()
    }

    /// Exit code fallback.
    #[must_use]
    pub fn daemon_exit_code(&self) -> i32 {
        self.daemon
            .as_ref()
            .and_then(|d| d.exit_code)
            .or(self.exit_code)
            .unwrap_or(UNKNOWN_EXIT_CODE)
    }
}

/// Quote for POSIX `sh`.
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

/// Validate env key.
#[must_use]
pub fn valid_env_key(key: &str) -> bool {
    let mut chars = key.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Render env map to export statements.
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

/// Wrap command with env and sentinel footer.
#[must_use]
pub fn build_wrapped_command(cmd: &str, env: &BTreeMap<String, String>) -> String {
    let prefix = render_env_prefix(env);
    format!(
        "({prefix}{cmd})\n__rc=$?; printf '\\n{EXIT_SENTINEL_PREFIX}%s\\n' \"$__rc\""
    )
}

/// Extract exit code from raw stdout and strip sentinels.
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

/// Lenient base64 decode.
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

/// Encode as base64.
#[must_use]
pub fn encode_base64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}
// Extra builder methods for ChronoVmConfig
impl ChronoVmConfig {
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

    /// Set the agent command.
    #[must_use]
    pub fn with_agent_command(mut self, cmd: impl Into<String>) -> Self {
        self.agent_command = cmd.into();
        self
    }
}
