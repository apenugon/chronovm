//! ChronoVM Edge REST client helpers for Typst compiler environments.

use std::env;

use serde::{Deserialize, Serialize};

use crate::error::Error;

/// Default ChronoVM Edge REST base URL.
pub const DEFAULT_BASE_URL: &str = "https://chronovm.com";
/// Environment variable name for the ChronoVM API key.
pub const API_KEY_ENV: &str = "CHRONOVM_API_KEY";
/// Environment variable name for overriding the base URL.
pub const BASE_URL_ENV: &str = "CHRONOVM_BASE_URL";
/// Environment variable name for overriding the default workdir.
pub const WORKDIR_ENV: &str = "CHRONOVM_WORKDIR";
/// Default sandbox template (a real ChronoVM template).
pub const DEFAULT_TEMPLATE: &str = "coding-agent";
/// Default vCPU count.
pub const DEFAULT_VCPUS: u32 = 2;
/// Default memory (MiB).
pub const DEFAULT_MEM_MIB: u32 = 2048;
/// Default absolute workdir inside the microVM.
pub const DEFAULT_WORKDIR: &str = "/workspace";
/// `typst compile` exit sentinel.
pub const EXIT_SENTINEL_PREFIX: &str = "__TYPST_CVM_EXIT__:";
/// Guest daemon marker.
pub const CMD_DONE_PREFIX: &str = "__CMD_DONE__:";
/// Exit code when no sentinel is present.
pub const UNKNOWN_EXIT_CODE: i32 = 0;
/// Maximum fanout width for parallel CoW engine clones (32 vCPU Pro burst).
pub const MAX_FANOUT_WIDTH: usize = 32;

/// Configuration for ChronoVM-backed Typst compiler workspaces.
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
    /// Default workdir.
    pub workdir: String,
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
            workdir: DEFAULT_WORKDIR.to_string(),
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

    /// Build config from env vars.
    ///
    /// # Errors
    /// Returns [`Error::MissingApiKey`] when unset.
    pub fn from_env() -> Result<Self, Error> {
        let api_key = Self::from_lookup(API_KEY_ENV).ok_or(Error::MissingApiKey)?;
        let base_url =
            Self::from_lookup(BASE_URL_ENV).unwrap_or_else(|| DEFAULT_BASE_URL.to_string());
        let workdir = Self::from_lookup(WORKDIR_ENV).unwrap_or_else(|| DEFAULT_WORKDIR.to_string());
        Ok(Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key,
            template: DEFAULT_TEMPLATE.to_string(),
            vcpus: DEFAULT_VCPUS,
            mem_mib: DEFAULT_MEM_MIB,
            workdir,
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

    /// Override memory.
    #[must_use]
    pub fn with_mem_mib(mut self, mib: u32) -> Self {
        self.mem_mib = mib;
        self
    }

    /// Override workdir.
    #[must_use]
    pub fn with_workdir(mut self, dir: impl Into<String>) -> Self {
        self.workdir = dir.into();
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
    /// Extract sandbox id with top-level priority.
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
    #[serde(default)]
    pub clean_stdout: Option<String>,
    #[serde(default)]
    pub stdout: Option<String>,
    #[serde(default)]
    pub stderr: Option<String>,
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
    /// True when successful.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

impl ExecResponse {
    /// Resolve raw stdout.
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

    /// Resolve daemon exit code fallback.
    #[must_use]
    pub fn daemon_exit_code(&self) -> i32 {
        self.daemon
            .as_ref()
            .and_then(|d| d.exit_code)
            .or(self.exit_code)
            .unwrap_or(UNKNOWN_EXIT_CODE)
    }

    /// Normalize into [`ExecOutcome`].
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

/// Quote for POSIX sh.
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

/// Build `export KEY=...` POSIX env wrapping for a key/value pair.
///
/// Values are single-quoted so that spaces, quotes, and `$` are passed through
/// literally to the wrapped command.
#[must_use]
pub fn build_env_export(key: &str, value: &str) -> String {
    format!("export {}={}", shell_quote(key), shell_quote(value))
}

/// Build a POSIX `cd [dir] && env...` command wrapper.
///
/// When `cwd` is non-empty, prepends `cd '<dir>' && `. When `env_vars` is
/// non-empty, prepends `export` statements joined by ` && ` so the environment
/// applies to the command itself.
#[must_use]
pub fn build_env_and_cwd_command(
    cmd: &str,
    cwd: Option<&str>,
    env_vars: &[(&str, &str)],
) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(dir) = cwd.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(format!("cd {}", shell_quote(dir)));
    }
    for (k, v) in env_vars {
        parts.push(build_env_export(k, v));
    }
    parts.push(cmd.to_string());
    parts.join(" && ")
}

/// Build `cd` + timeout shell command.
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

/// Wrap with typst compile exit sentinel.
#[must_use]
pub fn build_wrapped_command(cmd: &str) -> String {
    format!("({cmd})\n__rc=$?; printf '\\n{EXIT_SENTINEL_PREFIX}%s\\n' \"$__rc\"")
}

/// Build the `typst compile` CLI invocation with safe POSIX quoting.
///
/// `format` selects the output format (`--format`); `input_path` is the input
/// document; `output_path` is the target PDF/SVG/PNG/HTML file. Optional
/// `--root` and `--font-path` are honored; `--input key=value` pairs are
/// appended for each entry in `inputs`.
///
/// # Errors
/// Returns [`Error::Invalid`] when the format is unknown or input/output paths
/// are empty.
pub fn build_typst_command(
    format: &str,
    input_path: &str,
    output_path: &str,
    root_dir: Option<&str>,
    font_paths: &[String],
    inputs: &[(String, String)],
) -> Result<String, Error> {
    let fmt = match format.trim() {
        "pdf" => "pdf",
        "svg" => "svg",
        "png" => "png",
        "html" => "html",
        other => {
            return Err(Error::Invalid(format!(
                "unknown typst format: {other} (expected pdf|svg|png|html)"
            )))
        }
    };
    let input = input_path.trim();
    let output = output_path.trim();
    if input.is_empty() {
        return Err(Error::Invalid(
            "typst compile requires a non-empty input path".to_string(),
        ));
    }
    if output.is_empty() {
        return Err(Error::Invalid(
            "typst compile requires a non-empty output path".to_string(),
        ));
    }
    let mut parts: Vec<String> = vec![
        "typst".to_string(),
        "compile".to_string(),
        "--format".to_string(),
        fmt.to_string(),
    ];
    if let Some(root) = root_dir.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push("--root".to_string());
        parts.push(shell_quote(root));
    }
    for font_path in font_paths {
        let fp = font_path.trim();
        if !fp.is_empty() {
            parts.push("--font-path".to_string());
            parts.push(shell_quote(fp));
        }
    }
    for (key, value) in inputs {
        let k = key.trim();
        if !k.is_empty() {
            let kv = format!("{k}={value}");
            parts.push("--input".to_string());
            parts.push(shell_quote(&kv));
        }
    }
    parts.push(shell_quote(input));
    parts.push(shell_quote(output));
    Ok(parts.join(" "))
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

/// mkdir script.
#[must_use]
pub fn build_mkdir_script(path: &str) -> String {
    format!("mkdir -p {}", shell_quote(path))
}

/// Extract and strip sentinel exit code.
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

/// Decode base64 with whitespace stripping.
#[must_use]
pub fn decode_base64_lenient(payload: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    let cleaned: String = payload.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if cleaned.is_empty() {
        return Some(Vec::new());
    }
    base64::engine::general_purpose::STANDARD.decode(cleaned).ok()
}

/// Encode base64 single line.
#[must_use]
pub fn encode_base64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Extract checkpoint id.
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

/// Map HTTP status error.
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

/// Map transport error.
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

/// True for timeout-like exits.
#[must_use]
pub const fn is_timeout_exit(exit_code: i32) -> bool {
    exit_code == 124 || exit_code == 137
}

/// Thin Bearer-auth transport wrapper around the ChronoVM Edge REST API.
///
/// This is the low-level HTTP surface shared by [`crate::engine::ChronoVmEngine`]
/// and any custom engine built on the same config. It owns only the config and
/// the `reqwest` client (zero OpenSSL via `rustls-tls`); sandbox bookkeeping
/// lives in the engine.
#[derive(Debug, Clone)]
pub struct ChronoVmClient {
    cfg: ChronoVmConfig,
    http: reqwest::Client,
}

impl ChronoVmClient {
    /// Build a client for the given config.
    ///
    /// # Errors
    /// Returns [`Error::HttpSetup`] on client build failure.
    pub fn new(cfg: ChronoVmConfig) -> Result<Self, Error> {
        let http = reqwest::Client::builder()
            .user_agent(concat!(
                "typst-chronovm-compiler/",
                env!("CARGO_PKG_VERSION")
            ))
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| Error::HttpSetup(e.to_string()))?;
        Ok(Self { cfg, http })
    }

    /// Build a client from env vars.
    ///
    /// # Errors
    /// Propagates config/env/client errors.
    pub fn from_env() -> Result<Self, Error> {
        Self::new(ChronoVmConfig::from_env()?)
    }

    /// Build a client with API key and default URL.
    ///
    /// # Errors
    /// Propagates client build errors.
    pub fn from_api_key(api_key: impl Into<String>) -> Result<Self, Error> {
        Self::new(ChronoVmConfig::new(DEFAULT_BASE_URL, api_key))
    }

    /// Accessor for config.
    #[must_use]
    pub fn config(&self) -> &ChronoVmConfig {
        &self.cfg
    }

    /// Base URL without trailing slash.
    #[must_use]
    pub fn base_url(&self) -> String {
        self.cfg.base_url.trim_end_matches('/').to_string()
    }

    /// POST collection URL endpoint.
    #[must_use]
    pub fn collection_url(&self, path: &str) -> String {
        format!("{}/{}", self.base_url(), path.trim_start_matches('/'))
    }

    /// Sandbox sub-resource URL endpoint (suffix keeps its leading `/`).
    #[must_use]
    pub fn sandbox_subpath(&self, sandbox_id: &str, suffix: &str) -> String {
        let sep = if suffix.starts_with('/') { "" } else { "/" };
        format!(
            "{}/edge/v1/sandboxes/{sandbox_id}{sep}{suffix}",
            self.base_url()
        )
    }

    /// Send a JSON-body POST and decode the JSON response.
    ///
    /// # Errors
    /// Propagates transport, status, and decode errors.
    pub async fn post_json<B: serde::Serialize, T: serde::de::DeserializeOwned>(
        &self,
        url: &str,
        body: &B,
        operation: &'static str,
    ) -> Result<T, Error> {
        let resp = self
            .http
            .request(reqwest::Method::POST, url)
            .bearer_auth(&self.cfg.api_key)
            .json(body)
            .send()
            .await
            .map_err(|e| map_transport_error(e, "request"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(map_status_error(status, &text, operation));
        }
        resp.json::<T>().await.map_err(|e| Error::Decode {
            operation,
            message: e.to_string(),
        })
    }

    /// Send an empty-body POST (for `/sleep`, `/wake`, etc.).
    ///
    /// # Errors
    /// Propagates transport and status errors.
    pub async fn post_empty(
        &self,
        url: &str,
        operation: &'static str,
    ) -> Result<(), Error> {
        let resp = self
            .http
            .post(url)
            .bearer_auth(&self.cfg.api_key)
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|e| map_transport_error(e, "request"))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(map_status_error(status, &text, operation));
        }
        Ok(())
    }

    /// Send a DELETE, treating 404 as success (idempotent destroy).
    ///
    /// # Errors
    /// Propagates non-404 errors.
    pub async fn delete_idempotent(
        &self,
        url: &str,
        operation: &'static str,
    ) -> Result<(), Error> {
        let resp = self
            .http
            .delete(url)
            .bearer_auth(&self.cfg.api_key)
            .send()
            .await
            .map_err(|e| map_transport_error(e, "destroy"))?;
        let status = resp.status();
        if status.is_success() || status.as_u16() == 404 {
            Ok(())
        } else {
            let text = resp.text().await.unwrap_or_default();
            Err(map_status_error(status, &text, operation))
        }
    }
}