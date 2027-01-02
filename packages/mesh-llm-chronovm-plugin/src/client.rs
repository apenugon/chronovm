//! ChronoVM Edge REST client.
//!
//! Every sandbox lifecycle call goes through the ChronoVM Edge REST API
//! (default base URL `https://chronovm.com/edge/v1`, overridable via
//! [`ChronoVmClientConfig::base_url`] or [`BASE_URL_ENV`]):
//!
//! - `POST   /sandboxes`                — create (`{"template","vcpus","mem_mib"}`;
//!   forking passes the checkpoint id as `template`)
//! - `POST   /sandboxes/{id}/exec`      — run a shell command (field `command`,
//!   NOT `cmd`), wrapped with the `__MESH_CVM_EXIT__:$__rc` sentinel
//! - `POST   /sandboxes/{id}/checkpoint`— Merkle CoW checkpoint (SINGULAR path, body `{}`)
//! - `POST   /sandboxes/{id}/sleep`     — hibernate, `$0/hr` (body `{}`)
//! - `POST   /sandboxes/{id}/wake`      — resume (body `{}`)
//! - `DELETE /sandboxes/{id}`           — destroy
//! - `GET    /health`                   — health probe
//!
//! File I/O always round-trips **base64** on the wire (guest stdout strips raw
//! `\t` and non-ASCII UTF-8), while the user-facing plugin operations keep
//! plain UTF-8.

use std::env;

use reqwest::Client;
use serde::Serialize;
use serde_json::{json, Value};

use crate::error::{ChronoVmError, Result};
use crate::types::{b64_to_utf8, utf8_to_b64, EdgeResponse};

/// Environment variable overriding the Edge base URL.
pub const BASE_URL_ENV: &str = "CHRONOVM_BASE_URL";
/// Environment variable holding the ChronoVM API key.
pub const API_KEY_ENV: &str = "CHRONOVM_API_KEY";
/// Default Edge base URL.
pub const DEFAULT_BASE_URL: &str = "https://chronovm.com/edge/v1";
/// Default sandbox template.
pub const DEFAULT_TEMPLATE: &str = "coding-agent";
/// Default vCPU count.
pub const DEFAULT_VCPUS: u32 = 4;
/// Default memory (MiB).
pub const DEFAULT_MEM_MIB: u32 = 4096;

/// Exit sentinel injected around user commands.
pub(crate) const EXIT_SENTINEL: &str = "__MESH_CVM_EXIT__";
/// ChronoVM guest daemon completion marker (stripped secondarily).
pub(crate) const CMD_DONE: &str = "__CMD_DONE__";

/// Configuration for the ChronoVM Edge client.
#[derive(Debug, Clone)]
pub struct ChronoVmClientConfig {
    /// Edge base URL, e.g. `https://chronovm.com/edge/v1`.
    pub base_url: String,
    /// Bearer token.
    pub api_key: Option<String>,
}

impl ChronoVmClientConfig {
    /// Build a config from environment variables
    /// ([`BASE_URL_ENV`] / [`API_KEY_ENV`]), falling back to
    /// [`DEFAULT_BASE_URL`].
    #[must_use]
    pub fn from_env() -> Self {
        let base_url =
            env::var(BASE_URL_ENV).unwrap_or_else(|_| DEFAULT_BASE_URL.to_string());
        let api_key = env::var(API_KEY_ENV).ok().filter(|s| !s.is_empty());
        Self { base_url, api_key }
    }

    /// Build a config for a specific base URL (used by tests to point at a
    /// local mock server).
    #[must_use]
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            api_key: None,
        }
    }
}

/// Body of `POST /sandboxes` (create or fork). Field names are `vcpus` and
/// `mem_mib` — NOT `vcpu`/`memory_mb`.
#[derive(Debug, Serialize)]
struct CreateSandboxBody<'a> {
    template: &'a str,
    vcpus: u32,
    mem_mib: u32,
}

/// A thin, pure-Rust ChronoVM Edge REST client.
#[derive(Debug, Clone)]
pub struct ChronoVmClient {
    http: Client,
    cfg: ChronoVmClientConfig,
}

impl ChronoVmClient {
    /// Build a client.
    ///
    /// # Errors
    ///
    /// Returns [`ChronoVmError::ClientSetup`] if the HTTP client cannot be
    /// constructed.
    pub fn new(cfg: ChronoVmClientConfig) -> Result<Self> {
        let http = Client::builder()
            .build()
            .map_err(|e| ChronoVmError::ClientSetup(e.to_string()))?;
        Ok(Self { http, cfg })
    }

    /// Build a client from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmClient::new`].
    pub fn from_env() -> Result<Self> {
        Self::new(ChronoVmClientConfig::from_env())
    }

    /// The base URL this client targets.
    #[must_use]
    pub fn base_url(&self) -> &str {
        &self.cfg.base_url
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.cfg.base_url.trim_end_matches('/'), path)
    }

    fn apply_auth(&self, builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.cfg.api_key {
            Some(key) => builder.bearer_auth(key),
            None => builder,
        }
    }

    /// Send an already-built request and parse a JSON success body. A `404`
    /// on destroy is treated as idempotent success by the caller.
    async fn send_json(builder: reqwest::RequestBuilder) -> Result<EdgeResponse> {
        let resp = builder
            .send()
            .await
            .map_err(ChronoVmError::transport)?;
        let status = resp.status().as_u16();
        let text = resp.text().await.map_err(ChronoVmError::transport)?;
        if !(200..300).contains(&status) {
            return Err(ChronoVmError::api(status, text));
        }
        let value: Value = if text.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str(&text)?
        };
        Ok(EdgeResponse::from_json(value))
    }

    /// `GET /edge/health` (or `{base_url}/health` when pointed at a non-`/v1`
    /// local mock base URL).
    ///
    /// # Errors
    ///
    /// Propagates transport / HTTP status / JSON errors.
    pub async fn health(&self) -> Result<Value> {
        let base = self.cfg.base_url.trim_end_matches('/');
        let health_url = if let Some(prefix) = base.strip_suffix("/v1") {
            format!("{prefix}/health")
        } else {
            format!("{base}/health")
        };
        let builder = self.apply_auth(self.http.get(health_url));
        Ok(Self::send_json(builder).await?.raw)
    }

    /// `POST /edge/v1/sandboxes` — create a microVM.
    ///
    /// # Errors
    ///
    /// Propagates transport / HTTP / JSON errors.
    pub async fn create_sandbox(
        &self,
        template: &str,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<EdgeResponse> {
        let body = CreateSandboxBody {
            template,
            vcpus,
            mem_mib,
        };
        let builder = self
            .apply_auth(self.http.post(self.url("/sandboxes")))
            .json(&body);
        Self::send_json(builder).await
    }

    /// `POST /edge/v1/sandboxes/{id}/exec` — run a shell command with the
    /// exit sentinel wrapper. Returns `(clean_stdout, stderr, exit_code)`.
    ///
    /// Both `__MESH_CVM_EXIT__:<rc>` (which takes precedence) and
    /// ChronoVM's `__CMD_DONE__:<rc>` markers are stripped from the clean
    /// stdout.
    ///
    /// # Errors
    ///
    /// Propagates transport / HTTP / JSON errors.
    pub async fn exec(
        &self,
        sandbox_id: &str,
        command: &str,
        cwd: Option<&str>,
        env: Option<&serde_json::Map<String, Value>>,
    ) -> Result<ExecOutput> {
        let wrapped = build_wrapped_command(command, cwd, env);
        let body = json!({ "command": wrapped });
        let path = format!("/sandboxes/{sandbox_id}/exec");
        let builder = self
            .apply_auth(self.http.post(self.url(&path)))
            .json(&body);
        let resp = Self::send_json(builder).await?;

        // Prefer clean_stdout, then stdout, then top-level stdout.
        let stdout = resp
            .field("clean_stdout", Some("stdout"))
            .unwrap_or_default();
        let stderr = resp.field("stderr", None).unwrap_or_default();
        let daemon_exit = resp.exit_code();
        let exit_code = extract_sentinel_code(&stdout)
            .or(daemon_exit)
            .unwrap_or(0);
        let clean_stdout = strip_sentinels(&stdout);
        Ok(ExecOutput {
            stdout: clean_stdout,
            stderr,
            exit_code,
        })
    }

    /// `POST /edge/v1/sandboxes/{id}/checkpoint` (SINGULAR) with body `{}`.
    /// Returns the checkpoint id (`daemon.ckpt_id`).
    ///
    /// # Errors
    ///
    /// Propagates transport / HTTP / JSON errors, or
    /// [`ChronoVmError::MalformedResponse`] when `ckpt_id` is absent.
    pub async fn checkpoint(&self, sandbox_id: &str) -> Result<String> {
        let path = format!("/sandboxes/{sandbox_id}/checkpoint");
        let builder = self
            .apply_auth(self.http.post(self.url(&path)))
            .json(&json!({}));
        let resp = Self::send_json(builder).await?;
        resp.ckpt_id()
    }

    /// Fork a checkpoint into a fresh microVM by passing the checkpoint id
    /// as the `template`.
    ///
    /// # Errors
    ///
    /// Propagates transport / HTTP / JSON errors.
    pub async fn fork(
        &self,
        checkpoint_id: &str,
        vcpus: Option<u32>,
        mem_mib: Option<u32>,
    ) -> Result<EdgeResponse> {
        self.create_sandbox(
            checkpoint_id,
            vcpus.unwrap_or(DEFAULT_VCPUS),
            mem_mib.unwrap_or(DEFAULT_MEM_MIB),
        )
        .await
    }

    /// `POST /edge/v1/sandboxes/{id}/sleep` (body `{}`).
    ///
    /// # Errors
    ///
    /// Propagates transport / HTTP / JSON errors.
    pub async fn sleep(&self, sandbox_id: &str) -> Result<Value> {
        self.post_empty(sandbox_id, "sleep").await
    }

    /// `POST /edge/v1/sandboxes/{id}/wake` (body `{}`).
    ///
    /// # Errors
    ///
    /// Propagates transport / HTTP / JSON errors.
    pub async fn wake(&self, sandbox_id: &str) -> Result<Value> {
        self.post_empty(sandbox_id, "wake").await
    }

    async fn post_empty(&self, sandbox_id: &str, action: &str) -> Result<Value> {
        let path = format!("/sandboxes/{sandbox_id}/{action}");
        let builder = self
            .apply_auth(self.http.post(self.url(&path)))
            .json(&json!({}));
        Ok(Self::send_json(builder).await?.raw)
    }

    /// `DELETE /edge/v1/sandboxes/{id}` — destroy. `404` is idempotent OK.
    ///
    /// # Errors
    ///
    /// Propagates transport / HTTP status errors (except `404`).
    pub async fn destroy(&self, sandbox_id: &str) -> Result<bool> {
        let path = format!("/sandboxes/{sandbox_id}");
        let resp = self
            .apply_auth(self.http.delete(self.url(&path)))
            .send()
            .await
            .map_err(ChronoVmError::transport)?;
        let status = resp.status().as_u16();
        if status == 404 {
            return Ok(false);
        }
        if !(200..300).contains(&status) {
            let text = resp.text().await.unwrap_or_default();
            return Err(ChronoVmError::api(status, text));
        }
        Ok(true)
    }

    /// Write plain UTF-8 `content` to `path` inside `sandbox_id`, base64
    /// round-tripping on the wire for lossless transfer of tabs / emoji.
    ///
    /// # Errors
    ///
    /// Propagates transport / HTTP / JSON / non-zero exit errors.
    pub async fn write_file(
        &self,
        sandbox_id: &str,
        path: &str,
        content: &str,
    ) -> Result<EdgeResponse> {
        let b64 = utf8_to_b64(content);
        let quoted_path = shell_quote(path);
        let cmd = format!("printf '%s' '{b64}' | base64 -d > {quoted_path}");
        let out = self.exec(sandbox_id, &cmd, None, None).await?;
        if out.exit_code != 0 {
            return Err(ChronoVmError::api(
                500,
                format!("write_file failed (exit {}): {}", out.exit_code, out.stderr),
            ));
        }
        Ok(EdgeResponse::from_json(json!({})))
    }

    /// Read a file from `sandbox_id` as plain UTF-8 (base64-decoded from the
    /// wire).
    ///
    /// # Errors
    ///
    /// Propagates transport / HTTP / JSON / non-zero exit / base64 errors.
    pub async fn read_file(&self, sandbox_id: &str, path: &str) -> Result<String> {
        let quoted_path = shell_quote(path);
        let cmd = format!("base64 {quoted_path}");
        let out = self.exec(sandbox_id, &cmd, None, None).await?;
        if out.exit_code != 0 {
            return Err(ChronoVmError::api(
                500,
                format!("read_file failed (exit {}): {}", out.exit_code, out.stderr),
            ));
        }
        b64_to_utf8(&out.stdout)
    }
}

/// Result of an `exec` call after sentinel stripping.
#[derive(Debug, Clone)]
pub struct ExecOutput {
    /// Clean stdout (sentinels removed).
    pub stdout: String,
    /// Stderr.
    pub stderr: String,
    /// Resolved exit code (sentinel > daemon.exit_code > 0).
    pub exit_code: i64,
}

/// Render the env prefix + command wrapper. Mirrors the sibling ChronoVM Rust
/// crates: a deterministic, injection-safe `export` prefix followed by the
/// wrapped command and the exit sentinel.
#[must_use]
pub fn build_wrapped_command(
    command: &str,
    cwd: Option<&str>,
    env: Option<&serde_json::Map<String, Value>>,
) -> String {
    let mut prefix = String::new();
    if let Some(c) = cwd {
        prefix.push_str("cd ");
        prefix.push_str(&shell_quote(c));
        prefix.push_str(" && ");
    }
    if let Some(map) = env {
        let mut keys: Vec<&String> = map.keys().collect();
        keys.sort();
        for k in keys {
            let val = map.get(k).and_then(Value::as_str).unwrap_or_default();
            prefix.push_str("export ");
            prefix.push_str(k);
            prefix.push('=');
            prefix.push_str(&shell_quote(val));
            prefix.push_str("; ");
        }
    }
    let wrapped = if prefix.is_empty() {
        format!("({command})")
    } else {
        format!("({prefix}{command})")
    };
    format!(
        "{wrapped}\n__rc=$?; printf '\\n{EXIT_SENTINEL}:%s\\n' \"$__rc\""
    )
}

/// Single-quote a value for POSIX shell, escaping embedded single quotes.
#[must_use]
pub fn shell_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for ch in s.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

/// Pull the exit code out of the last `__MESH_CVM_EXIT__:<rc>` marker, which
/// may appear on its own line or trailing inline on a content line.
#[must_use]
pub fn extract_sentinel_code(stdout: &str) -> Option<i64> {
    let marker = format!("{EXIT_SENTINEL}:");
    stdout.lines().rev().find_map(|line| {
        let idx = line.rfind(&marker)?;
        line[idx + marker.len()..]
            .trim()
            .parse::<i64>()
            .ok()
    })
}

/// Strip both `__MESH_CVM_EXIT__:<rc>` and ChronoVM's `__CMD_DONE__:<rc>`
/// markers from stdout. Handles both whole-line markers and markers trailing
/// inline on a content line, while preserving genuine blank lines in output.
#[must_use]
pub fn strip_sentinels(stdout: &str) -> String {
    let mesh = format!("{EXIT_SENTINEL}:");
    let done = format!("{CMD_DONE}:");
    let mut kept: Vec<&str> = Vec::new();
    for line in stdout.lines() {
        let cut = [line.find(&mesh), line.find(&done)]
            .into_iter()
            .flatten()
            .min();
        match cut {
            Some(idx) => {
                let prefix = line[..idx].trim_end();
                if !prefix.is_empty() {
                    kept.push(prefix);
                }
            }
            None => kept.push(line),
        }
    }
    while kept.last().is_some_and(|l| l.is_empty()) {
        kept.pop();
    }
    kept.join("\n")
}

#[cfg(test)]
mod client_tests {
    use super::*;

    #[test]
    fn shell_quote_escapes_single_quotes() {
        assert_eq!(shell_quote("abc"), "'abc'");
        assert_eq!(shell_quote("it's"), r#"'it'\''s'"#);
    }

    #[test]
    fn sentinel_extract_and_strip() {
        let raw = "hello\nworld\n__MESH_CVM_EXIT__:0\n";
        assert_eq!(extract_sentinel_code(raw), Some(0));
        assert_eq!(strip_sentinels(raw), "hello\nworld");
    }

    #[test]
    fn cmd_done_is_stripped_too() {
        let raw = "out line\n__CMD_DONE__:3\n";
        assert_eq!(strip_sentinels(raw), "out line");
    }

    #[test]
    fn mesh_sentinel_takes_precedence_over_cmd_done() {
        let raw = "line\n__CMD_DONE__:1\n__MESH_CVM_EXIT__:7\n";
        assert_eq!(extract_sentinel_code(raw), Some(7));
    }

    #[test]
    fn wrapped_command_contains_sentinel_and_command() {
        let w = build_wrapped_command("echo hi", None, None);
        assert!(w.contains("echo hi"));
        assert!(w.contains(EXIT_SENTINEL));
    }
}