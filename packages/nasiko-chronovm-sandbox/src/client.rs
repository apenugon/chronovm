// ChronoVM Edge REST client: config, wire payloads, JSON normalization and
// the POSIX shell-quoting helpers shared by the sandbox manager.
use std::env;

use serde::{Deserialize, Serialize};

use crate::error::ChronoVmError;

/// Default ChronoVM Edge REST base URL.
pub const DEFAULT_BASE_URL: &str = "https://chronovm.com";

/// Environment variable name for the ChronoVM API key.
pub const API_KEY_ENV: &str = "CHRONOVM_API_KEY";

/// Environment variable name for overriding the ChronoVM Edge base URL.
pub const BASE_URL_ENV: &str = "CHRONOVM_BASE_URL";

/// Environment variable name for the sandbox template id.
pub const TEMPLATE_ENV: &str = "CHRONOVM_TEMPLATE";

/// Environment variable name for the in-VM workspace root.
pub const WORKSPACE_DIR_ENV: &str = "CHRONOVM_WORKSPACE_DIR";

/// Default sandbox template on ChronoVM Edge (2 vCPU / 2 GiB, cheapest tier).
pub const DEFAULT_TEMPLATE: &str = "coding-agent";

/// Default vCPU count for newly created sandboxes.
pub const DEFAULT_VCPUS: u32 = 2;

/// Default memory (MiB) for newly created sandboxes.
pub const DEFAULT_MEM_MIB: u32 = 2048;

/// Default in-VM workspace root (matches ChronoVM's `coding-agent` template).
pub const DEFAULT_WORKSPACE_DIR: &str = "/work";

/// Adapter exit sentinel emitted by the in-VM wrapper so the inner command's
/// exit code survives ChronoVM's own daemon framing.
pub const EXIT_SENTINEL_PREFIX: &str = "__NASIKO_CVM_EXIT__:";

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
    /// Template id used when provisioning new sandboxes.
    pub template: String,
    /// vCPU count for newly created sandboxes.
    pub vcpus: u32,
    /// Memory (MiB) for newly created sandboxes.
    pub mem_mib: u32,
    /// Absolute in-VM workspace root that relative paths are confined to.
    pub workspace_dir: String,
}

impl ChronoVmConfig {
    /// Build a config with explicit values, normalizing trailing slashes and
    /// filling defaults for `template` / `vcpus` / `mem_mib` / `workspace_dir`.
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

    /// Safe environment lookup helper for tests and callers: returns
    /// `None` when unset/empty, `Some(trimmed)` when present.
    #[must_use]
    pub fn from_lookup(key: &str) -> Option<String> {
        env::var(key)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    /// Build a config from environment variables (`CHRONOVM_API_KEY`,
    /// `CHRONOVM_BASE_URL`, `CHRONOVM_TEMPLATE`, `CHRONOVM_WORKSPACE_DIR`),
    /// falling back to the crate defaults.
    ///
    /// # Errors
    ///
    /// Returns [`ChronoVmError::MissingApiKey`] when [`API_KEY_ENV`] is
    /// unset or empty.
    pub fn from_env() -> Result<Self, ChronoVmError> {
        let api_key = Self::from_lookup(API_KEY_ENV).ok_or(ChronoVmError::MissingApiKey)?;
        let base_url =
            Self::from_lookup(BASE_URL_ENV).unwrap_or_else(|| DEFAULT_BASE_URL.to_string());
        let template =
            Self::from_lookup(TEMPLATE_ENV).unwrap_or_else(|| DEFAULT_TEMPLATE.to_string());
        let workspace_dir = Self::from_lookup(WORKSPACE_DIR_ENV)
            .unwrap_or_else(|| DEFAULT_WORKSPACE_DIR.to_string());
        Ok(Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key,
            template,
            vcpus: DEFAULT_VCPUS,
            mem_mib: DEFAULT_MEM_MIB,
            workspace_dir,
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

    /// Builder: override the in-VM workspace root.
    #[must_use]
    pub fn with_workspace_dir(mut self, dir: impl Into<String>) -> Self {
        self.workspace_dir = dir.into();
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
    /// So top-level wins and `daemon.*` is the LAST fallback.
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

/// Wrap `cmd` with the `__NASIKO_CVM_EXIT__` exit-code sentinel footer.
///
/// The `printf` format uses `%s` (never the raw variable inside single
/// quotes) so the exit code is interpolated by the shell, not quoted
/// literally.
///
/// ```text
/// (cmd)
/// __rc=$?; printf '\n__NASIKO_CVM_EXIT__:%s\n' "$__rc"
/// ```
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

/// Render a `find`-based recursive listing script that emits relative
/// paths up to `depth` levels below `root`.
///
/// `depth = None` means unlimited; `depth = Some(d)` limits to `d` levels.
/// Output is one path per line, sorted, with the root itself excluded.
#[must_use]
pub fn build_list_dir_script(root: &str, depth: Option<usize>) -> String {
    let quoted_root = shell_quote(root);
    let depth_arg = match depth {
        Some(d) => format!("-maxdepth {d}"),
        None => String::new(),
    };
    format!(
        "cd {quoted_root} && find . -mindepth 1 {depth_arg} | sed 's|^\\./||' | sort"
    )
}

/// Extract the exit code from a raw stdout blob and strip BOTH sentinels.
///
/// `__NASIKO_CVM_EXIT__:<code>` (adapter wrapper) takes precedence over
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

/// Apply a line range (1-based, inclusive) to file content, producing the
/// Nasiko display format `N: line`.
///
/// Returns `Err` when the range is invalid:
/// - `start == 0` or `end == 0`
/// - `start > end`
/// - `end` exceeds the number of lines in the file
///
/// `start` and `end` are 1-based and inclusive.
#[must_use = "a line range result should be used or inspected"]
pub fn format_line_range(content: &str, range: (usize, usize)) -> Result<String, String> {
    let (start, end) = range;
    if start == 0 || end == 0 {
        return Err(format!("line range must be 1-based, got {start}..={end}"));
    }
    if start > end {
        return Err(format!(
            "line range start ({start}) must be <= end ({end})"
        ));
    }
    let lines: Vec<&str> = content.lines().collect();
    let total = lines.len();
    if end > total && total > 0 {
        return Err(format!(
            "line range end ({end}) exceeds file length ({total} lines)"
        ));
    }
    let mut out = String::new();
    for (idx, line) in lines.iter().enumerate() {
        let line_num = idx + 1;
        if line_num >= start && line_num <= end {
            out.push_str(&format!("{line_num}: {line}\n"));
        }
    }
    Ok(out)
}

/// Render relative `find`-style directory listing into the Nasiko display
/// format: one path per line, sorted. Trailing slashes (emitted by `find`
/// for directories) are stripped for clean output.
///
/// `raw_output` is the newline-delimited output of the `find` command
/// (already relative, root excluded).
#[must_use]
pub fn format_dir_listing(raw_output: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    for line in raw_output.lines() {
        let trimmed = line.trim().trim_end_matches('/');
        if trimmed.is_empty() {
            continue;
        }
        lines.push(trimmed.to_string());
    }
    lines.sort();
    lines.dedup();
    if lines.is_empty() {
        return String::new();
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}