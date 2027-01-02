//! ChronoVM Edge REST client: configuration, wire payloads, JSON
//! normalization, and the POSIX shell helpers shared by the DeskDuet ChronoVM
//! backend.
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

/// Default ChronoVM sandbox template for a FULL Linux desktop session
/// (Xvnc/labwc + Chromium, pre-warmed DeskDuet-style desktop).
pub const DEFAULT_DESKTOP_TEMPLATE: &str = "desktop-agent";

/// Default ChronoVM sandbox template for a headless coding agent. Fast,
/// universal, cheapest — used for E2E smoke tests and file/exec flows.
pub const DEFAULT_AGENT_TEMPLATE: &str = "coding-agent";

/// Default vCPU count for newly created sandboxes.
pub const DEFAULT_VCPUS: u32 = 2;

/// Default memory (MiB) for newly created sandboxes.
pub const DEFAULT_MEM_MIB: u32 = 2048;

/// Default absolute workspace directory inside the microVM.
pub const DEFAULT_WORKSPACE_DIR: &str = "/workspace";

/// In-VM file-backed clipboard fallback used when the X11 clipboard bridge
/// (`vncd`'s WebSocket hub / xclip) is not running — e.g. inside the headless
/// `coding-agent` template. Clipboard round-trips through this file so both
/// `desktop-agent` AND `coding-agent` sandboxes support `/api/clipboard`
/// semantics.
pub const CLIPBOARD_FILE_PATH: &str = "/workspace/.deskduet-clipboard";

/// Default port `vncd` listens on inside the desktop microVM.
pub const VNCD_PORT: u16 = 80;

/// Adapter exit sentinel emitted by the in-VM wrapper so the inner command's
/// exit code survives ChronoVM's own daemon framing.
pub const EXIT_SENTINEL_PREFIX: &str = "__DESKDUET_CVM_EXIT__:";

/// Marker appended by the ChronoVM guest daemon after the wrapper script
/// completes.
pub const CMD_DONE_PREFIX: &str = "__CMD_DONE__:";

/// Exit code reported when no sentinel is present at all.
pub const UNKNOWN_EXIT_CODE: i32 = 0;

/// Configuration for the DeskDuet ChronoVM backend.
#[derive(Debug, Clone)]
pub struct ChronoVmConfig {
    /// Full base URL of the ChronoVM Edge REST API (default
    /// [`DEFAULT_BASE_URL`]).
    pub base_url: String,
    /// Bearer API key.
    pub api_key: String,
    /// Template id used when provisioning new sandboxes. Defaults to
    /// [`DEFAULT_DESKTOP_TEMPLATE`] (`desktop-agent`).
    pub template: String,
    /// vCPU count for newly created sandboxes.
    pub vcpus: u32,
    /// Memory (MiB) for newly created sandboxes.
    pub mem_mib: u32,
    /// Default workspace directory created inside each microVM.
    pub workspace_dir: String,
}

impl ChronoVmConfig {
    /// Build a config with explicit values, normalizing trailing slashes and
    /// filling defaults for `template` / `vcpus` / `mem_mib` /
    /// `workspace_dir`.
    ///
    /// The default template is [`DEFAULT_DESKTOP_TEMPLATE`] (`desktop-agent`),
    /// the full-desktop ChronoVM template with Xvnc/labwc + Chromium.
    #[must_use]
    pub fn new(base_url: impl Into<String>, api_key: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            api_key: api_key.into(),
            template: DEFAULT_DESKTOP_TEMPLATE.to_string(),
            vcpus: DEFAULT_VCPUS,
            mem_mib: DEFAULT_MEM_MIB,
            workspace_dir: DEFAULT_WORKSPACE_DIR.to_string(),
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
        let template = Self::from_lookup("CHRONOVM_TEMPLATE")
            .unwrap_or_else(|| DEFAULT_DESKTOP_TEMPLATE.to_string());
        let workspace_dir = Self::from_lookup("CHRONOVM_WORKSPACE_DIR")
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

    /// Builder: override the template (e.g. [`DEFAULT_AGENT_TEMPLATE`] for
    /// headless E2E runs).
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

    /// Builder: override the default workspace directory.
    #[must_use]
    pub fn with_workspace_dir(mut self, dir: impl Into<String>) -> Self {
        self.workspace_dir = dir.into();
        self
    }

    /// Render the loopback base URL of the in-VM `vncd` control endpoint.
    #[must_use]
    pub fn vncd_base_url(&self) -> String {
        format!("http://127.0.0.1:{VNCD_PORT}")
    }
}

// ---- Wire payloads (ChronoVM Edge contract) ----

/// Request body for `POST /edge/v1/sandboxes` (create and fork).
///
/// CRITICAL: the fields are `template` / `vcpus` / `mem_mib` — never `vcpu`
/// or `memory_mb`.
#[derive(Debug, Clone, Serialize)]
pub struct CreateSandboxRequest {
    /// Template id (or a checkpoint id when forking).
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

impl CreateSandboxResponse {
    /// Extract the public sandbox id from the response.
    ///
    /// Wire rule: ALWAYS parse top-level `vm_id` -> `sandbox_id` -> `id`
    /// FIRST (NEVER prefer `daemon.vm_id`!). The live Edge puts the public
    /// sandbox id at top-level `vm_id` (e.g. `sbx-...`); `daemon.vm_id` is
    /// internally tenant-prefixed and must NEVER win over the top-level
    /// fields.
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

/// Request body for `POST /edge/v1/sandboxes/{id}/exec`.
///
/// CRITICAL: the field is `command` — never `cmd`.
#[derive(Debug, Clone, Serialize)]
pub struct ExecRequestPayload {
    /// Shell command to run.
    pub command: String,
}

/// Decoded `POST /edge/v1/sandboxes/{id}/exec` response.
///
/// The live Edge nests output inside `daemon`, so both the `daemon.*` and
/// top-level shapes are supported. CRITICAL: ALWAYS parse BOTH `daemon.*`
/// AND top-level fields (`daemon.clean_stdout` / `daemon.stdout` /
/// `daemon.stderr` / `daemon.exit_code`, fallback top-level
/// `stdout` / `stderr` / `exit_code`).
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
    /// Daemon-reported clean stdout (sentinels included).
    #[serde(default)]
    pub clean_stdout: Option<String>,
    /// Daemon-reported raw stdout.
    #[serde(default)]
    pub stdout: Option<String>,
    /// Daemon-reported stderr.
    #[serde(default)]
    pub stderr: Option<String>,
    /// Daemon-reported exit code.
    #[serde(default)]
    pub exit_code: Option<i32>,
}

/// Outcome of a normalized exec call.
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
    /// Check if the execution succeeded.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }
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

    /// Normalize the response into an [`ExecOutcome`].
    ///
    /// Precedence: `__DESKDUET_CVM_EXIT__` (adapter wrapper) > `__CMD_DONE__`
    /// (guest daemon) > `daemon.exit_code` > top-level `exit_code` > `0`.
    #[must_use]
    pub fn into_outcome(self) -> ExecOutcome {
        let stdout_raw = self.raw_stdout();
        let (clean_stdout, sentinel_code) = extract_exit_code(&stdout_raw);
        let exit_code = if stdout_raw.contains(EXIT_SENTINEL_PREFIX)
            || stdout_raw.contains(CMD_DONE_PREFIX)
        {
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

// ---- POSIX shell helpers ----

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

/// Build a POSIX shell command applying the `cd` + `timeout` rules.
///
/// Without a timeout:
///
/// ```text
/// cd <cwd> && <cmd>
/// ```
///
/// With a timeout (any positive `timeout_secs`), the whole `cd && cmd`
/// pipeline is wrapped so POSIX `timeout` NEVER tries to exec the shell
/// builtin `cd` directly:
///
/// ```text
/// timeout <secs> sh -c '<inner>'
/// ```
#[must_use]
pub fn build_command_with_timeout(
    cmd: &str,
    cwd: Option<&str>,
    timeout_secs: Option<u64>,
) -> String {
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

/// Wrap `cmd` with the `__DESKDUET_CVM_EXIT__` exit-code sentinel footer.
///
/// ```text
/// (cmd)
/// __rc=$?; printf '\n__DESKDUET_CVM_EXIT__:%s\n' "$__rc"
/// ```
///
/// CRITICAL: the `printf` format MUST use `%s` with `"$__rc"` passed as a
/// separate argv — never `$__rc` interpolated inside single quotes (which
/// would print the literal text `$__rc`).
#[must_use]
pub fn build_wrapped_command(cmd: &str) -> String {
    format!(
        "({cmd})\n__rc=$?; printf '\\n{EXIT_SENTINEL_PREFIX}%s\\n' \"$__rc\""
    )
}

/// Render a base64 file-write script: create the parent directory, decode the
/// base64 payload, and redirect it to the target path.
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

/// Render a `mkdir -p` script for `path`.
#[must_use]
pub fn build_mkdir_script(path: &str) -> String {
    format!("mkdir -p {}", shell_quote(path))
}

/// Extract the exit code from a raw stdout blob and strip BOTH sentinels.
///
/// `__DESKDUET_CVM_EXIT__:<code>` (adapter wrapper) takes precedence over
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

/// Map an HTTP error status into the [`Error`] taxonomy so callers can branch
/// on [`crate::error::ErrorKind`] without parsing message strings.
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

/// Map a transport-level `reqwest` error, classifying connect failures as
/// [`Error::Unavailable`] and everything else as a generic remote failure.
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

/// Whether an exec exit code means the command hit its wall-clock timeout.
///
/// `timeout(1)` exits `124` on timeout; `137` is `SIGKILL` (the OOM/timeout
/// kill path).
#[must_use]
pub const fn is_timeout_exit(exit_code: i32) -> bool {
    exit_code == 124 || exit_code == 137
}

/// Build a [`reqwest::Client`] with the DeskDuet backend's production
/// settings: `pool_max_idle_per_host(0)` (ChronoVM Edge short-lived
/// connections), a stable user agent, and rustls TLS only.
#[must_use]
pub fn build_http_client(user_agent: &str) -> Option<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(user_agent)
        .pool_max_idle_per_host(0)
        .build()
        .ok()
}
