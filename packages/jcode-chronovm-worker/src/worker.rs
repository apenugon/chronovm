//! The jcode NDJSON worker: a stateful [`ChronoVmJcodeWorker`] that owns at
//! most one ChronoVM microVM and multiplexes NDJSON protocol requests
//! (`ProbeEnv`, `RunHook`, `CallTool`, `Checkpoint`, `Fork`, `Sleep`, `Wake`,
//! `Shutdown`) against the ChronoVM Edge REST API.
//!
//! The worker lazily boots its microVM on the first request that needs one
//! (`RunHook`, `CallTool`, `Checkpoint`, `Fork`, `Sleep`, `Wake`), and
//! [`ChronoVmJcodeWorker::handle_ndjson_line`] is the pure entry point used by
//! both the library API and the `chronovm-jcode-worker` binary.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio::sync::RwLock;

use crate::client::{
    build_command_with_timeout, build_read_file_script, build_wrapped_command,
    build_write_file_script, decode_base64_lenient, encode_base64, extract_exit_code,
    ChronoVmConfig, CreateSandboxRequest, ExecRequestPayload, ExecResponse,
    CMD_DONE_PREFIX, EXIT_SENTINEL_PREFIX,
};
use crate::error::Error;
use crate::protocol::{
    is_routed_tool, RemoteHookOutcome, WorkerAction, WorkerEnvInfo, WorkerRequest,
    WorkerResponse,
};
use crate::client::DEFAULT_WORKDIR;

/// Default per-command timeout (seconds) applied when a request does not
/// specify one. `0` means no timeout.
pub const DEFAULT_TIMEOUT_SECS: u64 = 120;

/// State shared by every in-flight request of one worker.
#[derive(Debug, Default)]
struct WorkerState {
    /// The live ChronoVM sandbox id, set once the microVM is booted.
    sandbox_id: Option<String>,
    /// The working directory in use inside the sandbox.
    working_dir: Option<String>,
}

/// ChronoVM-backed jcode worker.
///
/// Owns one lazily-booted ChronoVM microVM and implements jcode's
/// `JCODE_EXEC_WORKER` NDJSON protocol against it. Cheap to clone (an
/// `Arc` over the shared state), so it can be shared across tasks.
///
/// CRITICAL: no lock is held across an `.await` (satisfying
/// `clippy::await_holding_lock`); each method snapshots the state it needs,
/// drops the guard, then performs the remote call.
#[derive(Clone)]
pub struct ChronoVmJcodeWorker {
    cfg: ChronoVmConfig,
    client: reqwest::Client,
    state: Arc<RwLock<WorkerState>>,
}

impl std::fmt::Debug for ChronoVmJcodeWorker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChronoVmJcodeWorker")
            .field("base_url", &self.cfg.base_url)
            .field("template", &self.cfg.template)
            .finish_non_exhaustive()
    }
}

impl ChronoVmJcodeWorker {
    /// Build a worker with an explicit config.
    ///
    /// # Errors
    ///
    /// Returns [`Error::HttpSetup`] if the HTTP client cannot be constructed.
    pub fn new(cfg: ChronoVmConfig) -> Result<Self, Error> {
        let client = reqwest::Client::builder()
            .user_agent(concat!(
                "jcode-chronovm-worker/",
                env!("CARGO_PKG_VERSION")
            ))
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| Error::HttpSetup(e.to_string()))?;
        Ok(Self {
            cfg,
            client,
            state: Arc::new(RwLock::new(WorkerState::default())),
        })
    }

    /// Build a worker from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmConfig::from_env`] and HTTP client errors.
    pub fn from_env() -> Result<Self, Error> {
        Self::new(ChronoVmConfig::from_env()?)
    }

    /// Accessor for the current config.
    #[must_use]
    pub fn config(&self) -> &ChronoVmConfig {
        &self.cfg
    }

    fn base(&self) -> String {
        self.cfg.base_url.trim_end_matches('/').to_string()
    }

    fn sandboxes_url(&self) -> String {
        format!("{}/edge/v1/sandboxes", self.base())
    }

    fn sandbox_url(&self, sandbox_id: &str) -> String {
        format!("{}/edge/v1/sandboxes/{sandbox_id}", self.base())
    }

    async fn send_json<T: serde::de::DeserializeOwned>(
        client: &reqwest::Client,
        method: reqwest::Method,
        url: &str,
        api_key: &str,
        body: &impl serde::Serialize,
        operation: &'static str,
    ) -> Result<T, Error> {
        let resp = client
            .request(method, url)
            .bearer_auth(api_key)
            .json(body)
            .send()
            .await
            .map_err(|e| Error::Remote {
                operation,
                message: e.to_string(),
            })?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(Error::Remote {
                operation,
                message: format!("HTTP {status}: {text}"),
            });
        }
        resp.json::<T>()
            .await
            .map_err(|e| Error::Decode {
                operation,
                message: e.to_string(),
            })
    }

    async fn send_empty_body(
        client: &reqwest::Client,
        url: &str,
        api_key: &str,
        operation: &'static str,
    ) -> Result<(), Error> {
        let resp = client
            .post(url)
            .bearer_auth(api_key)
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|e| Error::Remote {
                operation,
                message: e.to_string(),
            })?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(Error::Remote {
                operation,
                message: format!("HTTP {status}: {text}"),
            });
        }
        Ok(())
    }

    /// Snapshot the current sandbox id + working directory, cloning them out
    /// so no lock is held across the following `.await`s.
    async fn snapshot(&self) -> WorkerState {
        let state = self.state.read().await;
        WorkerState {
            sandbox_id: state.sandbox_id.clone(),
            working_dir: state.working_dir.clone(),
        }
    }

    /// Ensure a microVM is booted, lazily creating one on first use, and
    /// return its id plus the working directory to use.
    async fn ensure_sandbox(&self) -> Result<(String, Option<String>), Error> {
        {
            let state = self.state.read().await;
            if let Some(id) = state.sandbox_id.clone() {
                return Ok((id, state.working_dir.clone()));
            }
        }
        // Boot a fresh microVM from the configured template.
        let req = CreateSandboxRequest {
            template: self.cfg.template.clone(),
            vcpus: self.cfg.vcpus,
            mem_mib: self.cfg.mem_mib,
        };
        let resp: crate::client::CreateSandboxResponse = Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &self.sandboxes_url(),
            &self.cfg.api_key,
            &req,
            "create sandbox",
        )
        .await?;
        let sandbox_id = resp.resolved_sandbox_id().ok_or(Error::Decode {
            operation: "create sandbox",
            message: "response missing vm_id/sandbox_id/id/daemon.vm_id".to_string(),
        })?;
        let working_dir = Some(DEFAULT_WORKDIR.to_string());
        {
            let mut state = self.state.write().await;
            state.sandbox_id = Some(sandbox_id.clone());
            state.working_dir = working_dir.clone();
        }
        Ok((sandbox_id, working_dir))
    }

    /// Destroy the currently-tracked sandbox (if any). `404` is treated as
    /// idempotent success.
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP/transport errors.
    pub async fn destroy(&self) -> Result<(), Error> {
        let state = self.snapshot().await;
        let Some(id) = state.sandbox_id else {
            return Ok(());
        };
        self.destroy_sandbox_by_id(&id).await
    }

    /// Destroy a specific sandbox by id. `404` is treated as idempotent
    /// success.
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP/transport errors.
    pub async fn destroy_sandbox_by_id(&self, sandbox_id: &str) -> Result<(), Error> {
        let url = self.sandbox_url(sandbox_id);
        let resp = self
            .client
            .delete(&url)
            .bearer_auth(&self.cfg.api_key)
            .send()
            .await
            .map_err(|e| Error::Remote {
                operation: "destroy",
                message: e.to_string(),
            })?;
        let status = resp.status();
        if status.is_success() || status.as_u16() == 404 {
            Ok(())
        } else {
            let text = resp.text().await.unwrap_or_default();
            Err(Error::Remote {
                operation: "destroy",
                message: format!("HTTP {status}: {text}"),
            })
        }
    }

    async fn exec_on(
        &self,
        sandbox_id: &str,
        command: &str,
    ) -> Result<RemoteHookOutcome, Error> {
        let url = format!(
            "{}/edge/v1/sandboxes/{}/exec",
            self.cfg.base_url.trim_end_matches('/'),
            sandbox_id
        );
        let wrapped = build_wrapped_command(command);
        let body = ExecRequestPayload { command: &wrapped };
        let resp: ExecResponse = Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &url,
            &self.cfg.api_key,
            &body,
            "exec",
        )
        .await?;
        let stdout_raw = resp.raw_stdout();
        let (clean_stdout, sentinel_code) = extract_exit_code(&stdout_raw);
        let timed_out = clean_stdout.contains("timed out") || stdout_raw.contains("timed out");
        let exit_code = if stdout_raw.contains(EXIT_SENTINEL_PREFIX)
            || stdout_raw.contains(CMD_DONE_PREFIX)
        {
            sentinel_code
        } else {
            resp.daemon_exit_code()
        };
        Ok(RemoteHookOutcome {
            exit_code,
            stdout: clean_stdout,
            stderr: resp.raw_stderr(),
            timed_out,
        })
    }

    /// Execute a shell command inside the sandbox, wrapping it with the
    /// `timeout` prefix and `cd` into `working_dir` when provided.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors from the exec call.
    pub async fn exec(
        &self,
        cmd: &str,
        working_dir: Option<&str>,
        timeout_secs: Option<u64>,
    ) -> Result<RemoteHookOutcome, Error> {
        let (sandbox_id, default_wd) = self.ensure_sandbox().await?;
        let wd = working_dir.or(default_wd.as_deref());
        let effective_timeout = timeout_secs.or(Some(DEFAULT_TIMEOUT_SECS));
        let command = build_command_with_timeout(cmd, wd, effective_timeout);
        self.exec_on(&sandbox_id, &command).await
    }

    /// Write a UTF-8 string to a file inside the sandbox, creating the parent
    /// directory tree if needed. The payload is base64-encoded on the wire.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors and reports non-zero exit codes as
    /// [`Error::FileIo`].
    pub async fn write_file(&self, path: &str, content: &str) -> Result<(), Error> {
        let (sandbox_id, _) = self.ensure_sandbox().await?;
        let encoded = encode_base64(content.as_bytes());
        let script = build_write_file_script(path, &encoded);
        let out = self.exec_on(&sandbox_id, &script).await?;
        if out.exit_code != 0 {
            return Err(Error::FileIo {
                operation: "write",
                sandbox_id,
                message: format!("exit {}: {}", out.exit_code, out.stderr.trim()),
            });
        }
        Ok(())
    }

    /// Read a file from the sandbox as a UTF-8 string. The guest emits
    /// base64 (lossless for tabs, NULs and non-ASCII) which is decoded here.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors and reports non-zero exit codes or an
    /// invalid base64 payload.
    pub async fn read_file(&self, path: &str) -> Result<String, Error> {
        let (sandbox_id, _) = self.ensure_sandbox().await?;
        let script = build_read_file_script(path);
        let out = self.exec_on(&sandbox_id, &script).await?;
        if out.exit_code != 0 {
            return Err(Error::FileIo {
                operation: "read",
                sandbox_id,
                message: format!("exit {}: {}", out.exit_code, out.stderr.trim()),
            });
        }
        let bytes = decode_base64_lenient(&out.stdout).ok_or(Error::Decode {
            operation: "read_file",
            message: "guest payload is not valid base64".to_string(),
        })?;
        String::from_utf8(bytes).map_err(|e| Error::Decode {
            operation: "read_file",
            message: format!("invalid UTF-8: {e}"),
        })
    }

    /// Apply an `edit` operation: replace `old_text` with `new_text` inside
    /// the file at `path`. Uses a base64 round-trip for the scratch content.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors and reports non-zero exit codes or a
    /// missing `old_text` as [`Error::Tool`].
    pub async fn edit_file(
        &self,
        path: &str,
        old_text: &str,
        new_text: &str,
    ) -> Result<(), Error> {
        let (sandbox_id, _) = self.ensure_sandbox().await?;
        // 1. Read the current file content (base64 round-trip).
        let script = build_read_file_script(path);
        let out = self.exec_on(&sandbox_id, &script).await?;
        if out.exit_code != 0 {
            return Err(Error::Tool {
                tool: "edit",
                message: format!("failed to read {}: {}", path, out.stderr.trim()),
            });
        }
        let bytes = decode_base64_lenient(&out.stdout).ok_or(Error::Tool {
            tool: "edit",
            message: "guest payload is not valid base64".to_string(),
        })?;
        let content = String::from_utf8(bytes).map_err(|e| Error::Tool {
            tool: "edit",
            message: format!("invalid UTF-8: {e}"),
        })?;
        // 2. Replace old_text with new_text (first occurrence).
        if !content.contains(old_text) {
            return Err(Error::Tool {
                tool: "edit",
                message: format!("old_text not found in {path}"),
            });
        }
        let updated = content.replacen(old_text, new_text, 1);
        // 3. Write the updated content back (base64 round-trip).
        let encoded = encode_base64(updated.as_bytes());
        let write_script = build_write_file_script(path, &encoded);
        let out = self.exec_on(&sandbox_id, &write_script).await?;
        if out.exit_code != 0 {
            return Err(Error::Tool {
                tool: "edit",
                message: format!("exit {}: {}", out.exit_code, out.stderr.trim()),
            });
        }
        Ok(())
    }

    /// Take a Merkle CoW checkpoint of the current sandbox and return its id.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors and reports a missing checkpoint id as
    /// [`Error::Decode`].
    pub async fn checkpoint(&self) -> Result<String, Error> {
        let (sandbox_id, _) = self.ensure_sandbox().await?;
        let url = format!(
            "{}/edge/v1/sandboxes/{}/checkpoint",
            self.cfg.base_url.trim_end_matches('/'),
            sandbox_id
        );
        let resp: serde_json::Value = Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &url,
            &self.cfg.api_key,
            &serde_json::json!({}),
            "checkpoint",
        )
        .await?;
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
            .or_else(|| first_id(&resp))
            .ok_or_else(|| Error::Decode {
                operation: "checkpoint",
                message: "response missing daemon.ckpt_id/checkpoint_id/ckpt_id/id".to_string(),
            })
    }

    /// Fork a new microVM from the current sandbox's checkpoint (Merkle CoW
    /// clone). The checkpoint id is passed directly as the `template` field
    /// of `POST /edge/v1/sandboxes`. Returns the new sandbox's id.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors.
    pub async fn fork(&self) -> Result<String, Error> {
        let ckpt_id = self.checkpoint().await?;
        let req = CreateSandboxRequest {
            template: ckpt_id,
            vcpus: self.cfg.vcpus,
            mem_mib: self.cfg.mem_mib,
        };
        let resp: crate::client::CreateSandboxResponse = Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &self.sandboxes_url(),
            &self.cfg.api_key,
            &req,
            "fork",
        )
        .await?;
        resp.resolved_sandbox_id().ok_or(Error::Decode {
            operation: "fork",
            message: "response missing vm_id/sandbox_id/id/daemon.vm_id".to_string(),
        })
    }

    /// Hibernate the current sandbox at `$0/hr` idle billing.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    pub async fn sleep(&self) -> Result<(), Error> {
        let (sandbox_id, _) = self.ensure_sandbox().await?;
        let url = format!(
            "{}/edge/v1/sandboxes/{}/sleep",
            self.cfg.base_url.trim_end_matches('/'),
            sandbox_id
        );
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "sleep").await
    }

    /// Wake the current hibernated sandbox.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    pub async fn wake(&self) -> Result<(), Error> {
        let (sandbox_id, _) = self.ensure_sandbox().await?;
        let url = format!(
            "{}/edge/v1/sandboxes/{}/wake",
            self.cfg.base_url.trim_end_matches('/'),
            sandbox_id
        );
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "wake").await
    }

    /// Gather environment information for a [`WorkerAction::ProbeEnv`]
    /// request, running a single `uname`/`hostname`/`git` probe inside the
    /// sandbox.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors.
    pub async fn probe_env(&self) -> Result<WorkerEnvInfo, Error> {
        let (sandbox_id, working_dir) = self.ensure_sandbox().await?;
        // Single exec that gathers os/arch/hostname/workdir/git branch.
        let script = concat!(
            "echo \"OS=$(uname -s)\"; ",
            "echo \"ARCH=$(uname -m)\"; ",
            "echo \"HOSTNAME=$(hostname 2>/dev/null || echo unknown)\"; ",
            "echo \"WORKDIR=$(pwd)\"; ",
            "echo \"GIT_BRANCH=$(git rev-parse --abbrev-ref HEAD 2>/dev/null || echo '')\""
        );
        let out = self.exec_on(&sandbox_id, script).await?;
        let mut os = "unknown".to_string();
        let mut arch = "unknown".to_string();
        let mut hostname = None;
        let mut wd = working_dir;
        let mut git_branch = None;
        for line in out.stdout.lines() {
            if let Some(rest) = line.strip_prefix("OS=") {
                os = rest.trim().to_string();
            } else if let Some(rest) = line.strip_prefix("ARCH=") {
                arch = rest.trim().to_string();
            } else if let Some(rest) = line.strip_prefix("HOSTNAME=") {
                let h = rest.trim().to_string();
                if !h.is_empty() && h != "unknown" {
                    hostname = Some(h);
                }
            } else if let Some(rest) = line.strip_prefix("WORKDIR=") {
                let w = rest.trim().to_string();
                if !w.is_empty() {
                    wd = Some(w);
                }
            } else if let Some(rest) = line.strip_prefix("GIT_BRANCH=") {
                let b = rest.trim().to_string();
                if !b.is_empty() {
                    git_branch = Some(b);
                }
            }
        }
        Ok(WorkerEnvInfo {
            os,
            arch,
            hostname,
            working_dir: wd.map(PathBuf::from),
            git_branch,
        })
    }

    /// Route a [`WorkerAction::CallTool`] request to the right implementation
    /// for each of jcode's routed tools.
    ///
    /// # Errors
    ///
    /// Propagates tool-specific errors and reports unknown tools as
    /// [`Error::Tool`].
    pub async fn call_tool(
        &self,
        tool: &str,
        input: &std::collections::BTreeMap<String, serde_json::Value>,
    ) -> Result<serde_json::Value, Error> {
        if !is_routed_tool(tool) {
            return Err(Error::Tool {
                tool: "unknown",
                message: format!("tool {tool} is not one of the routed tools"),
            });
        }
        fn get_str<'a>(
            input: &'a std::collections::BTreeMap<String, serde_json::Value>,
            key: &str,
        ) -> Result<&'a str, Error> {
            input
                .get(key)
                .and_then(|v| v.as_str())
                .ok_or_else(|| Error::Tool {
                    tool: "unknown",
                    message: format!("missing string field {key:?} in tool input"),
                })
        }
        match tool {
            "bash" => {
                let command = get_str(input, "command")?.to_string();
                let timeout = input
                    .get("timeout_secs")
                    .and_then(|v| v.as_u64())
                    .or(Some(DEFAULT_TIMEOUT_SECS));
                let out = self.exec(&command, None, timeout).await?;
                Ok(serde_json::json!({
                    "exit_code": out.exit_code,
                    "stdout": out.stdout,
                    "stderr": out.stderr,
                    "timed_out": out.timed_out,
                }))
            }
            "read" => {
                let path = get_str(input, "path")?;
                let content = self.read_file(path).await?;
                Ok(serde_json::json!({ "content": content }))
            }
            "write" => {
                let path = get_str(input, "path")?;
                let content = get_str(input, "content")?;
                self.write_file(path, content).await?;
                Ok(serde_json::json!({ "ok": true }))
            }
            "edit" => {
                let path = get_str(input, "path")?;
                let old_text = get_str(input, "old_text")?;
                let new_text = get_str(input, "new_text")?;
                self.edit_file(path, old_text, new_text).await?;
                Ok(serde_json::json!({ "ok": true }))
            }
            "apply_patch" => {
                let patch = get_str(input, "patch")?;
                // apply_patch is routed through `bash` as a heredoc piped to
                // the `patch` utility.
                let script = format!(r#"printf '%s' {} | patch -p1"#, crate::client::shell_quote(patch));
                let out = self.exec(&script, None, Some(DEFAULT_TIMEOUT_SECS)).await?;
                if out.exit_code != 0 {
                    return Err(Error::Tool {
                        tool: "apply_patch",
                        message: format!("exit {}: {}", out.exit_code, out.stderr.trim()),
                    });
                }
                Ok(serde_json::json!({ "ok": true }))
            }
            "agentgrep" => {
                let pattern = get_str(input, "pattern")?;
                let path = input.get("path").and_then(|v| v.as_str()).unwrap_or(".");
                let script = format!(
                    "grep -rn {} {}",
                    crate::client::shell_quote(pattern),
                    crate::client::shell_quote(path)
                );
                let out = self.exec(&script, None, Some(DEFAULT_TIMEOUT_SECS)).await?;
                Ok(serde_json::json!({
                    "exit_code": out.exit_code,
                    "output": out.stdout,
                }))
            }
            _ => unreachable!("guarded by is_routed_tool above"),
        }
    }

    /// Handle one NDJSON request line and produce the response line to write
    /// back.
    ///
    /// This is the pure dispatch entry point used by both the library API and
    /// the `chronovm-jcode-worker` binary. It never panics: protocol-level
    /// problems (bad JSON, unknown action) become `ok: false` responses.
    ///
    /// # Errors
    ///
    /// Never returns `Err` at the protocol level; all errors are encoded into
    /// the returned [`WorkerResponse`]. (The `Result` is reserved for future
    /// fallible serialization of the response line itself.)
    pub async fn handle_ndjson_line(&self, line: &str) -> WorkerResponse {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return WorkerResponse::failure(None, "empty request line");
        }
        let request: WorkerRequest = match serde_json::from_str(trimmed) {
            Ok(r) => r,
            Err(e) => return WorkerResponse::failure(None, format!("invalid NDJSON: {e}")),
        };
        let id = request.id.clone();
        let result = self.dispatch(&request.action).await;
        match result {
            Ok(value) => WorkerResponse::success(id, value),
            Err(e) => WorkerResponse::failure(id, e.to_string()),
        }
    }

    async fn dispatch(&self, action: &WorkerAction) -> Result<serde_json::Value, Error> {
        match action {
            WorkerAction::ProbeEnv => {
                let info = self.probe_env().await?;
                serde_json::to_value(&info).map_err(|e| Error::Decode {
                    operation: "probe_env",
                    message: e.to_string(),
                })
            }
            WorkerAction::RunHook {
                command,
                working_dir,
                timeout_secs,
            } => {
                let wd = working_dir.as_deref().map(|p| p.to_string_lossy().to_string());
                let out = self.exec(command, wd.as_deref(), *timeout_secs).await?;
                serde_json::to_value(&out).map_err(|e| Error::Decode {
                    operation: "run_hook",
                    message: e.to_string(),
                })
            }
            WorkerAction::CallTool { tool, input } => self.call_tool(tool, input).await,
            WorkerAction::Checkpoint => {
                let ckpt = self.checkpoint().await?;
                Ok(serde_json::json!({ "ckpt_id": ckpt }))
            }
            WorkerAction::Fork => {
                let forked = self.fork().await?;
                Ok(serde_json::json!({ "sandbox_id": forked }))
            }
            WorkerAction::Sleep => {
                self.sleep().await?;
                Ok(serde_json::json!({ "ok": true }))
            }
            WorkerAction::Wake => {
                self.wake().await?;
                Ok(serde_json::json!({ "ok": true }))
            }
            WorkerAction::Shutdown => {
                self.destroy().await?;
                Ok(serde_json::json!({ "ok": true }))
            }
        }
    }
}

/// Helper: normalize a [`Path`] to an owned [`PathBuf`] (re-exported for the
/// binary's convenience).
#[must_use]
pub fn normalize_path(p: &Path) -> PathBuf {
    p.to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_debug_does_not_panic() {
        let cfg = ChronoVmConfig::new("https://chronovm.com", "key");
        let worker = ChronoVmJcodeWorker::new(cfg).expect("worker");
        let debug = format!("{worker:?}");
        assert!(debug.contains("ChronoVmJcodeWorker"));
    }

    #[test]
    fn normalize_path_returns_input() {
        let p = Path::new("/work/foo");
        assert_eq!(normalize_path(p), PathBuf::from("/work/foo"));
    }

    #[test]
    fn default_timeout_secs_is_sane() {
        const { assert!(DEFAULT_TIMEOUT_SECS > 0) };
    }
}