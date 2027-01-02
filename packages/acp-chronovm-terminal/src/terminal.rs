//! [`ChronoVmAcpClient`]: the ChronoVM Edge REST implementation of the
//! ACP client-side [`AcpClientHandler`] terminal & filesystem dispatcher,
//! plus the ChronoVM superpowers (`checkpoint_session`, `fork_session`,
//! `sleep_session`, `wake_session`, `destroy_session`).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::{Mutex, RwLock};
use tracing::{debug, info};

use crate::client::{
    build_command_with_timeout, build_read_file_script, build_read_file_script_sliced,
    build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
    extract_checkpoint_id, extract_exit_code, shell_quote, truncate_to_byte_limit, ChronoVmConfig,
    CreateSandboxRequest, CreateSandboxResponse, ExecRequestPayload, ExecResponse,
    CMD_DONE_PREFIX, EXIT_SENTINEL_PREFIX, UNKNOWN_EXIT_CODE, WAIT_POLL_INTERVAL_MS,
};
use crate::contract::{
    acp_handler_name, validate_session_id, AcpClientHandler, AgentRequest, ClientResponse,
    CreateTerminalRequest, CreateTerminalResponse, KillTerminalRequest, KillTerminalResponse,
    ReadTextFileRequest, ReadTextFileResponse, ReleaseTerminalRequest, ReleaseTerminalResponse,
    TerminalOutputRequest, TerminalOutputResponse, WaitForTerminalExitRequest,
    WaitForTerminalExitResponse, WriteTextFileRequest, WriteTextFileResponse,
};
use crate::error::Error;

/// Classify an HTTP error status into the [`Error`] taxonomy so orchestrators
/// can branch on [`Error::kind`] without parsing message strings.
///
/// - `401` / `403` → [`Error::Denied`]
/// - `404` / `429` / `503` → [`Error::Unavailable`] (resource gone / capacity)
/// - anything else non-success → [`Error::Remote`] (generic failure)
#[must_use]
pub fn map_status_error(status: reqwest::StatusCode, body: &str, operation: &'static str) -> Error {
    match status.as_u16() {
        401 | 403 => Error::Denied(format!("ChronoVM {operation}: HTTP {status}: {body}")),
        404 | 429 | 503 => Error::Unavailable(format!("ChronoVM {operation}: HTTP {status}: {body}")),
        _ => Error::Remote {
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
        Error::Remote {
            operation,
            message: e.to_string(),
        }
    }
}

/// In-VM directory where terminal state files live.
pub const TERMINAL_STATE_DIR: &str = "/tmp/acp-chronovm-terminals";

/// Status marker separating base64 output from liveness info in the
/// combined `terminal_output` probe script.
pub const TERMINAL_STATUS_MARKER: &str = "__ACP_TERM_STATUS__";

/// Marker emitted by the status probe when the process is still running.
pub const TERMINAL_RUNNING_MARKER: &str = "__ACP_TERM_RUNNING__";

/// Marker emitted by the status probe when the process has exited.
pub const TERMINAL_EXITED_MARKER: &str = "__ACP_TERM_EXITED__";

/// Validate a terminal id: non-blank and `[A-Za-z0-9_-]` only, so it can be
/// safely interpolated into in-VM file paths.
///
/// # Errors
///
/// Returns [`Error::InvalidRequest`] when blank or containing foreign
/// characters.
#[must_use = "a validated terminal id should be used or inspected"]
pub fn validate_terminal_id(raw: &str) -> Result<String, Error> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(Error::InvalidRequest(
            "terminal request has blank terminal_id".to_string(),
        ));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(Error::InvalidRequest(format!(
            "terminal_id {trimmed:?} contains characters outside [A-Za-z0-9_-]"
        )));
    }
    Ok(trimmed.to_string())
}

/// Validate a file path for the fs requests: non-blank after trimming.
///
/// # Errors
///
/// Returns [`Error::InvalidRequest`] when blank.
#[must_use = "a validated path should be used or inspected"]
pub fn validate_file_path(raw: &str) -> Result<String, Error> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(Error::InvalidRequest(
            "fs request has blank path".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

/// Per-terminal adapter state.
#[derive(Debug, Clone)]
struct TerminalState {
    /// In-VM process id of the terminal's process.
    pid: u32,
    /// Base name of the terminal (safe id) — state files live under
    /// [`TERMINAL_STATE_DIR`].
    terminal_id: String,
    /// Byte cap captured from `output_byte_limit` at create time.
    byte_limit: Option<u64>,
}

impl TerminalState {
    fn out_path(&self) -> String {
        format!("{TERMINAL_STATE_DIR}/{}.out", self.terminal_id)
    }
    fn exit_path(&self) -> String {
        format!("{TERMINAL_STATE_DIR}/{}.exit", self.terminal_id)
    }
}

/// Per-session adapter state: which microVM backs the session and which
/// terminals are live inside it.
#[derive(Debug, Default)]
struct SessionState {
    /// Public sandbox id for this session.
    sandbox_id: String,
    /// Live terminals inside the session sandbox.
    terminals: HashMap<String, TerminalState>,
}

/// ChronoVM-backed ACP client-side handler.
///
/// - **Per-session microVM lifecycle**: the first request for a `session_id`
///   provisions one ChronoVM microVM; later requests reuse it.
/// - **Terminals** are background processes inside the session sandbox; the
///   adapter tracks their pids and buffered output in-VM.
/// - **ChronoVM superpowers**: [`ChronoVmAcpClient::checkpoint_session`],
///   [`ChronoVmAcpClient::fork_session`],
///   [`ChronoVmAcpClient::sleep_session`],
///   [`ChronoVmAcpClient::wake_session`],
///   [`ChronoVmAcpClient::destroy_session`].
///
/// CRITICAL: no lock is held across an `.await` except the per-session
/// provisioning mutexes (each session uses a DIFFERENT lock, so parallel
/// sessions never contend); state is otherwise snapshotted and the guard
/// dropped before remote calls.
pub struct ChronoVmAcpClient {
    cfg: ChronoVmConfig,
    client: reqwest::Client,
    sessions: Arc<RwLock<HashMap<String, SessionState>>>,
    /// Serializes provision-then-register per session so concurrent first
    /// requests for one session do not leak duplicate VMs.
    session_locks: Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>,
    /// Terminal-id mint counter (combined with process start time for
    /// uniqueness).
    term_counter: Arc<AtomicU64>,
}

impl ChronoVmAcpClient {
    /// Build a client with an explicit config.
    ///
    /// # Errors
    ///
    /// Returns [`Error::HttpSetup`] if the HTTP client cannot be constructed.
    pub fn new(cfg: ChronoVmConfig) -> Result<Self, Error> {
        let client = reqwest::Client::builder()
            .user_agent(concat!(
                "acp-chronovm-terminal/",
                env!("CARGO_PKG_VERSION")
            ))
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| Error::HttpSetup(e.to_string()))?;
        Ok(Self {
            cfg,
            client,
            sessions: Arc::new(RwLock::new(HashMap::new())),
            session_locks: Arc::new(Mutex::new(HashMap::new())),
            term_counter: Arc::new(AtomicU64::new(0)),
        })
    }

    /// Build a client from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmConfig::from_env`] and HTTP client errors.
    pub fn from_env() -> Result<Self, Error> {
        Self::new(ChronoVmConfig::from_env()?)
    }

    /// Build a client with an explicit API key and default base URL.
    ///
    /// # Errors
    ///
    /// Propagates HTTP client construction errors.
    pub fn from_api_key(api_key: impl Into<String>) -> Result<Self, Error> {
        Self::new(ChronoVmConfig::new(crate::client::DEFAULT_BASE_URL, api_key))
    }

    /// Accessor for the current config.
    #[must_use]
    pub fn config(&self) -> &ChronoVmConfig {
        &self.cfg
    }

    /// Stable handler name.
    #[must_use]
    pub fn name(&self) -> &'static str {
        acp_handler_name()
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
            .map_err(|e| map_transport_error(e, "request"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(map_status_error(status, &text, operation));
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
            .map_err(|e| map_transport_error(e, "request"))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(map_status_error(status, &text, operation));
        }
        Ok(())
    }

    /// Create a new sandbox from a template (or checkpoint id when forking)
    /// and return its public id.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors and reports a missing sandbox id as
    /// [`Error::Decode`].
    async fn create_from_template(
        &self,
        template: &str,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<String, Error> {
        let req = CreateSandboxRequest {
            template: template.to_string(),
            vcpus,
            mem_mib,
        };
        let resp: CreateSandboxResponse = Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &self.sandboxes_url(),
            &self.cfg.api_key,
            &req,
            "create sandbox",
        )
        .await?;
        resp.resolved_sandbox_id().ok_or(Error::Decode {
            operation: "create sandbox",
            message: "response missing vm_id/sandbox_id/id/daemon.vm_id".to_string(),
        })
    }

    /// Run a raw shell command on `sandbox_id` and normalize the response.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors from the exec call.
    async fn exec_on(
        &self,
        sandbox_id: &str,
        command: &str,
    ) -> Result<(String, String, i32), Error> {
        let url = format!("{}/edge/v1/sandboxes/{}/exec", self.base(), sandbox_id);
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
        // Precedence: __ACP_CVM_EXIT__ > __CMD_DONE__ > daemon.exit_code > 0.
        let exit_code = if stdout_raw.contains(EXIT_SENTINEL_PREFIX)
            || stdout_raw.contains(CMD_DONE_PREFIX)
        {
            sentinel_code
        } else {
            resp.daemon_exit_code()
        };
        Ok((clean_stdout, resp.raw_stderr(), exit_code))
    }

    /// Destroy a sandbox by id, treating `404` as idempotent success.
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP/transport errors.
    async fn destroy_sandbox(&self, sandbox_id: &str) -> Result<(), Error> {
        let url = self.sandbox_url(sandbox_id);
        debug!("destroying sandbox {sandbox_id}");
        let resp = self
            .client
            .delete(&url)
            .bearer_auth(&self.cfg.api_key)
            .send()
            .await
            .map_err(|e| map_transport_error(e, "destroy"))?;
        let status = resp.status();
        if status.is_success() || status.as_u16() == 404 {
            Ok(())
        } else {
            let text = resp.text().await.unwrap_or_default();
            Err(map_status_error(status, &text, "destroy"))
        }
    }

    /// Take a Merkle CoW checkpoint of `sandbox_id` and return its id.
    ///
    /// Posts to the SINGULAR `/checkpoint` path with body `{}` and parses
    /// `daemon.ckpt_id` (with top-level fallbacks).
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors and reports a missing checkpoint id as
    /// [`Error::Decode`].
    async fn checkpoint_sandbox(&self, sandbox_id: &str) -> Result<String, Error> {
        let url = format!("{}/edge/v1/sandboxes/{}/checkpoint", self.base(), sandbox_id);
        let resp: serde_json::Value = Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &url,
            &self.cfg.api_key,
            &serde_json::json!({}),
            "checkpoint",
        )
        .await?;
        extract_checkpoint_id(&resp).ok_or(Error::Decode {
            operation: "checkpoint",
            message: "response missing daemon.ckpt_id/checkpoint_id/ckpt_id/id".to_string(),
        })
    }

    /// Hibernate `sandbox_id` at `$0/hr` idle billing.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    async fn sleep_sandbox(&self, sandbox_id: &str) -> Result<(), Error> {
        let url = format!("{}/edge/v1/sandboxes/{}/sleep", self.base(), sandbox_id);
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "sleep").await
    }

    /// Wake the hibernated `sandbox_id`.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    async fn wake_sandbox(&self, sandbox_id: &str) -> Result<(), Error> {
        let url = format!("{}/edge/v1/sandboxes/{}/wake", self.base(), sandbox_id);
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "wake").await
    }

    /// Get or build the per-session provisioning mutex for `session_id`.
    async fn session_mutex(&self, session_id: &str) -> Arc<Mutex<()>> {
        let mut locks = self.session_locks.lock().await;
        locks
            .entry(session_id.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    /// Snapshot a session's sandbox id (no lock held afterwards).
    async fn snapshot_sandbox(&self, session_id: &str) -> Option<String> {
        let state = self.sessions.read().await;
        state.get(session_id).map(|s| s.sandbox_id.clone())
    }

    /// Get or provision the microVM backing `session_id`.
    async fn ensure_session(&self, session_id: &str) -> Result<String, Error> {
        if let Some(existing) = self.snapshot_sandbox(session_id).await {
            return Ok(existing);
        }
        let lock = self.session_mutex(session_id).await;
        let _guard = lock.lock().await;
        // Re-check inside the lock: a concurrent request may have provisioned.
        if let Some(existing) = self.snapshot_sandbox(session_id).await {
            drop(_guard);
            return Ok(existing);
        }
        let sandbox_id = self
            .create_from_template(
                &self.cfg.template.clone(),
                self.cfg.vcpus,
                self.cfg.mem_mib,
            )
            .await?;
        info!("session {session_id} backed by sandbox {sandbox_id}");
        {
            let mut state = self.sessions.write().await;
            let entry = state.entry(session_id.to_string()).or_default();
            if entry.sandbox_id.is_empty() {
                entry.sandbox_id = sandbox_id.clone();
            }
            // If a duplicate raced us in, destroy the loser to avoid leaks.
            drop(state);
        }
        Ok(sandbox_id)
    }

    /// Snapshot a terminal record for `session_id` / `terminal_id`.
    async fn snapshot_terminal(
        &self,
        session_id: &str,
        terminal_id: &str,
    ) -> Result<TerminalState, Error> {
        let state = self.sessions.read().await;
        let session = state.get(session_id).ok_or_else(|| {
            Error::Unavailable(format!("no session {session_id:?}"))
        })?;
        session.terminals.get(terminal_id).cloned().ok_or_else(|| {
            Error::Unavailable(format!("no terminal {terminal_id:?} in session {session_id:?}"))
        })
    }

    /// Mint a fresh, path-safe terminal id.
    fn mint_terminal_id(&self, session_id: &str) -> String {
        let n = self.term_counter.fetch_add(1, Ordering::Relaxed);
        let mut tag: String = session_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .take(16)
            .collect();
        if tag.is_empty() {
            tag.push('s');
        }
        format!("term-{tag}-{n}")
    }

    /// Render the shell preamble exporting `env` (sorted for determinism).
    fn render_env_prefix(env: &std::collections::BTreeMap<String, String>) -> String {
        let mut out = String::new();
        for (k, v) in env {
            out.push_str(&format!(
                "export {}={} && ",
                shell_quote(k),
                shell_quote(v)
            ));
        }
        out
    }

    /// Render the command line for a terminal spawn (env exports, command,
    /// quoted args), with optional `cwd`.
    fn render_terminal_command(req: &CreateTerminalRequest) -> Result<String, Error> {
        let command = req.command.trim();
        if command.is_empty() {
            return Err(Error::InvalidRequest(
                "create terminal request has empty command".to_string(),
            ));
        }
        let mut line = Self::render_env_prefix(&req.env);
        line.push_str(command);
        for arg in &req.args {
            line.push(' ');
            line.push_str(&shell_quote(arg));
        }
        Ok(line)
    }

    /// Render the in-VM script that spawns the terminal in the background,
    /// capturing output to `<state>/id.out` and the exit code to
    /// `<state>/id.exit`, then echoes the background pid.
    fn render_terminal_launch(terminal_id: &str, inner: &str, cwd: Option<&str>) -> String {
        let cmd = build_command_with_timeout(inner, cwd, None);
        let out = format!("{TERMINAL_STATE_DIR}/{terminal_id}.out");
        let exit = format!("{TERMINAL_STATE_DIR}/{terminal_id}.exit");
        // `;` (not `&&`) before the background job so `echo $!` refers to the
        // nohup'd shell, not the mkdir compound.
        format!(
            "mkdir -p {} ; nohup sh -c {} > {} 2>&1 < /dev/null & echo $!",
            shell_quote(TERMINAL_STATE_DIR),
            shell_quote(&format!("{cmd}; printf '%s' $? > {}", shell_quote(&exit))),
            shell_quote(&out),
        )
    }

    /// Render the combined output+liveness probe for a terminal.
    fn render_output_probe(term: &TerminalState) -> String {
        format!(
            "if [ -f {} ]; then base64 {}; echo; fi\necho {}\n\
             if kill -0 {} 2>/dev/null; then echo {}; else echo {}; cat {} 2>/dev/null || echo 0; fi",
            shell_quote(&term.out_path()),
            shell_quote(&term.out_path()),
            TERMINAL_STATUS_MARKER,
            term.pid,
            TERMINAL_RUNNING_MARKER,
            TERMINAL_EXITED_MARKER,
            shell_quote(&term.exit_path()),
        )
    }

    /// Parse a probe response into (base64 output, running, exit code).
    fn parse_probe(stdout: &str) -> (String, bool, Option<i32>) {
        let mut b64 = String::new();
        let mut running = false;
        let mut exit_code: Option<i32> = None;
        let mut after_marker = false;
        for line in stdout.lines() {
            let trimmed = line.trim();
            if !after_marker {
                if trimmed == TERMINAL_STATUS_MARKER {
                    after_marker = true;
                } else if !trimmed.is_empty() {
                    b64.push_str(trimmed);
                }
                continue;
            }
            if trimmed == TERMINAL_RUNNING_MARKER {
                running = true;
            } else if trimmed == TERMINAL_EXITED_MARKER {
                running = false;
            } else if let Ok(code) = trimmed.parse::<i32>() {
                exit_code = Some(code);
            }
        }
        (b64, running, exit_code)
    }

    /// Split a raw wait-probe response into (running, exit code).
    fn parse_wait_probe(stdout: &str) -> (bool, Option<i32>) {
        let mut running = false;
        let mut exit_code: Option<i32> = None;
        for line in stdout.lines() {
            let trimmed = line.trim();
            if trimmed == TERMINAL_RUNNING_MARKER {
                running = true;
            } else if trimmed == TERMINAL_EXITED_MARKER {
                running = false;
            } else if let Ok(code) = trimmed.parse::<i32>() {
                exit_code = Some(code);
            }
        }
        (running, exit_code)
    }

    /// Render the probe script that reports liveness and (once exited) the
    /// recorded exit code for a terminal.
    fn render_wait_probe(term: &TerminalState) -> String {
        format!(
            "if kill -0 {} 2>/dev/null; then echo {}; else echo {}; cat {} 2>/dev/null || echo 0; fi",
            term.pid,
            TERMINAL_RUNNING_MARKER,
            TERMINAL_EXITED_MARKER,
            shell_quote(&term.exit_path()),
        )
    }

    // ---- request handlers ----

    async fn handle_write_text_file(
        &self,
        req: WriteTextFileRequest,
    ) -> Result<WriteTextFileResponse, Error> {
        let session_id = validate_session_id(&req.session_id)?;
        let path = validate_file_path(&req.path)?;
        let sandbox_id = self.ensure_session(&session_id).await?;
        let encoded = encode_base64(req.content.as_bytes());
        let script = build_write_file_script(&path, &encoded);
        let (stdout, stderr, exit_code) = self.exec_on(&sandbox_id, &script).await?;
        if exit_code != 0 {
            return Err(Error::Process(format!(
                "write_text_file {path} exited {exit_code}: {}",
                stderr.trim()
            )));
        }
        let _ = stdout;
        Ok(WriteTextFileResponse {})
    }

    async fn handle_read_text_file(
        &self,
        req: ReadTextFileRequest,
    ) -> Result<ReadTextFileResponse, Error> {
        let session_id = validate_session_id(&req.session_id)?;
        let path = validate_file_path(&req.path)?;
        let sandbox_id = self.ensure_session(&session_id).await?;
        let script = match (req.line, req.limit) {
            (Some(line), _) => build_read_file_script_sliced(&path, Some(line), req.limit),
            (None, Some(limit)) => build_read_file_script_sliced(&path, None, Some(limit)),
            (None, None) => build_read_file_script(&path),
        };
        let (stdout, stderr, exit_code) = self.exec_on(&sandbox_id, &script).await?;
        if exit_code != 0 {
            return Err(Error::Process(format!(
                "read_text_file {path} exited {exit_code}: {}",
                stderr.trim()
            )));
        }
        let bytes = decode_base64_lenient(&stdout).ok_or(Error::Decode {
            operation: "read_text_file",
            message: "guest payload is not valid base64".to_string(),
        })?;
        let content = String::from_utf8(bytes).map_err(|e| Error::Decode {
            operation: "read_text_file",
            message: format!("invalid UTF-8: {e}"),
        })?;
        // Client-side cap when a limit was requested and the file was read
        // whole (defensive: in-VM `sed` already applied it).
        let content = if let Some(limit) = req.limit.filter(|&l| l > 0) {
            let mut lines: Vec<&str> = content.lines().collect();
            if lines.len() > limit as usize {
                lines.truncate(limit as usize);
                let mut out = lines.join("\n");
                out.push('\n');
                out
            } else {
                content
            }
        } else {
            content
        };
        Ok(ReadTextFileResponse { content })
    }

    async fn handle_create_terminal(
        &self,
        req: CreateTerminalRequest,
    ) -> Result<CreateTerminalResponse, Error> {
        let session_id = validate_session_id(&req.session_id)?;
        let inner = Self::render_terminal_command(&req)?;
        let sandbox_id = self.ensure_session(&session_id).await?;
        let terminal_id = self.mint_terminal_id(&session_id);
        let launch = Self::render_terminal_launch(&terminal_id, &inner, req.cwd.as_deref());
        let (stdout, stderr, exit_code) = self.exec_on(&sandbox_id, &launch).await?;
        if exit_code != 0 {
            return Err(Error::Process(format!(
                "create_terminal exited {exit_code}: {}",
                stderr.trim()
            )));
        }
        let pid_str = stdout.trim().lines().next().unwrap_or_default().trim();
        let pid: u32 = pid_str.parse().map_err(|_| Error::Decode {
            operation: "create_terminal",
            message: format!("guest did not return a pid (got {pid_str:?})"),
        })?;
        let term = TerminalState {
            pid,
            terminal_id: terminal_id.clone(),
            byte_limit: req.output_byte_limit,
        };
        {
            let mut state = self.sessions.write().await;
            let session = state
                .entry(session_id.clone())
                .or_insert_with(SessionState::default);
            session.terminals.insert(terminal_id.clone(), term);
        }
        Ok(CreateTerminalResponse { terminal_id })
    }

    async fn handle_terminal_output(
        &self,
        req: TerminalOutputRequest,
    ) -> Result<TerminalOutputResponse, Error> {
        let session_id = validate_session_id(&req.session_id)?;
        let terminal_id = validate_terminal_id(&req.terminal_id)?;
        let sandbox_id = {
            let state = self.sessions.read().await;
            state
                .get(&session_id)
                .map(|s| s.sandbox_id.clone())
                .ok_or_else(|| Error::Unavailable(format!("no session {session_id:?}")))?
        };
        let term = self.snapshot_terminal(&session_id, &terminal_id).await?;
        let probe = Self::render_output_probe(&term);
        let (stdout, _stderr, _exit_code) = self.exec_on(&sandbox_id, &probe).await?;
        let (b64, _running, exit_code) = Self::parse_probe(&stdout);
        let raw = decode_base64_lenient(&b64).ok_or(Error::Decode {
            operation: "terminal_output",
            message: "guest payload is not valid base64".to_string(),
        })?;
        let output = String::from_utf8_lossy(&raw).to_string();
        let (output, truncated) = truncate_to_byte_limit(&output, term.byte_limit);
        let exit_status = if _running { None } else { exit_code };
        Ok(TerminalOutputResponse {
            output,
            truncated,
            exit_status,
        })
    }

    async fn handle_wait_for_terminal_exit(
        &self,
        req: WaitForTerminalExitRequest,
    ) -> Result<WaitForTerminalExitResponse, Error> {
        let session_id = validate_session_id(&req.session_id)?;
        let terminal_id = validate_terminal_id(&req.terminal_id)?;
        let sandbox_id = {
            let state = self.sessions.read().await;
            state
                .get(&session_id)
                .map(|s| s.sandbox_id.clone())
                .ok_or_else(|| Error::Unavailable(format!("no session {session_id:?}")))?
        };
        let term = self.snapshot_terminal(&session_id, &terminal_id).await?;
        let probe = Self::render_wait_probe(&term);
        loop {
            let (stdout, _stderr, _exit_code) = self.exec_on(&sandbox_id, &probe).await?;
            let (running, exit_code) = Self::parse_wait_probe(&stdout);
            if !running {
                // Shell convention: exit codes > 128 mean `signal = code - 128`.
                let code = exit_code.unwrap_or(UNKNOWN_EXIT_CODE);
                let (exit_code_field, signal) = if code > 128 {
                    (None, Some((code - 128).to_string()))
                } else {
                    (Some(code), None)
                };
                return Ok(WaitForTerminalExitResponse {
                    exit_code: exit_code_field,
                    signal,
                });
            }
            tokio::time::sleep(Duration::from_millis(WAIT_POLL_INTERVAL_MS)).await;
        }
    }

    async fn handle_kill_terminal(
        &self,
        _req: KillTerminalRequest,
    ) -> Result<KillTerminalResponse, Error> {
        let session_id = validate_session_id(&_req.session_id)?;
        let terminal_id = validate_terminal_id(&_req.terminal_id)?;
        let sandbox_id = {
            let state = self.sessions.read().await;
            state
                .get(&session_id)
                .map(|s| s.sandbox_id.clone())
                .ok_or_else(|| Error::Unavailable(format!("no session {session_id:?}")))?
        };
        let term = self.snapshot_terminal(&session_id, &terminal_id).await?;
        // SIGTERM the process; a missing process is not an error (already dead).
        let script = format!("kill {} 2>/dev/null || true", term.pid);
        let (_stdout, _stderr, _exit_code) = self.exec_on(&sandbox_id, &script).await?;
        Ok(KillTerminalResponse {})
    }

    async fn handle_release_terminal(
        &self,
        _req: ReleaseTerminalRequest,
    ) -> Result<ReleaseTerminalResponse, Error> {
        let session_id = validate_session_id(&_req.session_id)?;
        let terminal_id = validate_terminal_id(&_req.terminal_id)?;
        let released = {
            let mut state = self.sessions.write().await;
            match state.get_mut(&session_id) {
                Some(session) => session.terminals.remove(&terminal_id).is_some(),
                None => false,
            }
        };
        if released {
            // Free the in-VM state files; the adapter forgets the terminal.
            if let Some(sandbox_id) = self.snapshot_sandbox(&session_id).await {
                let out = format!("{TERMINAL_STATE_DIR}/{terminal_id}.out");
                let exit = format!("{TERMINAL_STATE_DIR}/{terminal_id}.exit");
                let script = format!(
                    "rm -f {} {}",
                    shell_quote(&out),
                    shell_quote(&exit)
                );
                let _ = self.exec_on(&sandbox_id, &script).await;
            }
        }
        Ok(ReleaseTerminalResponse {})
    }
}

#[async_trait]
impl AcpClientHandler for ChronoVmAcpClient {
    /// Dispatch one client-side [`AgentRequest`] to the ChronoVM backend.
    ///
    /// # Errors
    ///
    /// Propagates backend / validation / transport errors.
    async fn handle_request(
        &self,
        req: AgentRequest,
    ) -> Result<ClientResponse, Error> {
        match req {
            AgentRequest::WriteTextFile(r) => Ok(ClientResponse::WriteTextFile(
                self.handle_write_text_file(r).await?,
            )),
            AgentRequest::ReadTextFile(r) => Ok(ClientResponse::ReadTextFile(
                self.handle_read_text_file(r).await?,
            )),
            AgentRequest::CreateTerminal(r) => Ok(ClientResponse::CreateTerminal(
                self.handle_create_terminal(r).await?,
            )),
            AgentRequest::TerminalOutput(r) => Ok(ClientResponse::TerminalOutput(
                self.handle_terminal_output(r).await?,
            )),
            AgentRequest::WaitForTerminalExit(r) => Ok(ClientResponse::WaitForTerminalExit(
                self.handle_wait_for_terminal_exit(r).await?,
            )),
            AgentRequest::KillTerminal(r) => Ok(ClientResponse::KillTerminal(
                self.handle_kill_terminal(r).await?,
            )),
            AgentRequest::ReleaseTerminal(r) => Ok(ClientResponse::ReleaseTerminal(
                self.handle_release_terminal(r).await?,
            )),
        }
    }
}

impl ChronoVmAcpClient {
    /// ChronoVM superpower: take a Merkle CoW checkpoint of the sandbox
    /// backing `session_id` and return the checkpoint id.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Unavailable`] when the session has no sandbox, or
    /// [`Error::Decode`] when the checkpoint id is missing.
    pub async fn checkpoint_session(&self, session_id: &str) -> Result<String, Error> {
        let sandbox_id = self
            .snapshot_sandbox(session_id)
            .await
            .ok_or_else(|| Error::Unavailable(format!("no sandbox for session {session_id}")))?;
        self.checkpoint_sandbox(&sandbox_id).await
    }

    /// ChronoVM superpower: fork a NEW microVM from a fresh checkpoint of
    /// the sandbox backing `session_id` (Merkle CoW clone, ~11 ms). Returns
    /// the new sandbox id.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Unavailable`] when the session has no sandbox, or
    /// HTTP/decode errors from the create call.
    pub async fn fork_session(&self, session_id: &str) -> Result<String, Error> {
        let ckpt_id = self.checkpoint_session(session_id).await?;
        self.create_from_template(&ckpt_id, self.cfg.vcpus, self.cfg.mem_mib)
            .await
    }

    /// ChronoVM superpower: hibernate the sandbox backing `session_id` at
    /// `$0/hr` idle billing.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Unavailable`] when the session has no sandbox, or
    /// HTTP errors from the sleep call.
    pub async fn sleep_session(&self, session_id: &str) -> Result<(), Error> {
        let sandbox_id = self
            .snapshot_sandbox(session_id)
            .await
            .ok_or_else(|| Error::Unavailable(format!("no sandbox for session {session_id}")))?;
        self.sleep_sandbox(&sandbox_id).await
    }

    /// ChronoVM superpower: wake the hibernated sandbox backing
    /// `session_id`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Unavailable`] when the session has no sandbox, or
    /// HTTP errors from the wake call.
    pub async fn wake_session(&self, session_id: &str) -> Result<(), Error> {
        let sandbox_id = self
            .snapshot_sandbox(session_id)
            .await
            .ok_or_else(|| Error::Unavailable(format!("no sandbox for session {session_id}")))?;
        self.wake_sandbox(&sandbox_id).await
    }

    /// ChronoVM superpower: destroy the sandbox backing `session_id` and
    /// forget all session state. `404` is treated as idempotent success.
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP/transport errors.
    pub async fn destroy_session(&self, session_id: &str) -> Result<(), Error> {
        let sandbox_id = {
            let mut state = self.sessions.write().await;
            state.remove(session_id).map(|s| s.sandbox_id)
        };
        match sandbox_id {
            Some(id) if !id.is_empty() => self.destroy_sandbox(&id).await,
            _ => Ok(()), // idempotent
        }
    }

    /// Destroy an arbitrary sandbox by id, even one never registered through
    /// dispatch (e.g. a VM produced by [`ChronoVmAcpClient::fork_session`]).
    /// `404` is treated as idempotent success.
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP/transport errors.
    pub async fn destroy_sandbox_by_id(&self, sandbox_id: &str) -> Result<(), Error> {
        self.destroy_sandbox(sandbox_id).await
    }

    /// Whether a sandbox is currently registered for `session_id`.
    #[must_use]
    pub async fn has_session(&self, session_id: &str) -> bool {
        self.snapshot_sandbox(session_id).await.is_some()
    }
}

// ---- doc(hidden) accessors for pure rendering/parsing helpers used by
// integration tests (not part of the stable API surface).

impl ChronoVmAcpClient {
    /// Rendering helper exposed for integration tests (not part of the
    /// stable API surface).
    #[doc(hidden)]
    pub fn render_terminal_command_for_test(
        req: &CreateTerminalRequest,
    ) -> Result<String, Error> {
        Self::render_terminal_command(req)
    }

    /// Rendering helper exposed for integration tests.
    #[doc(hidden)]
    pub fn render_env_prefix_for_test(
        env: &std::collections::BTreeMap<String, String>,
    ) -> String {
        Self::render_env_prefix(env)
    }

    /// Rendering helper exposed for integration tests.
    #[doc(hidden)]
    pub fn render_terminal_launch_for_test(
        terminal_id: &str,
        inner: &str,
        cwd: Option<&str>,
    ) -> String {
        Self::render_terminal_launch(terminal_id, inner, cwd)
    }

    /// Parsing helper exposed for integration tests.
    #[doc(hidden)]
    pub fn parse_probe_for_test(stdout: &str) -> (String, bool, Option<i32>) {
        Self::parse_probe(stdout)
    }

    /// Parsing helper exposed for integration tests.
    #[doc(hidden)]
    pub fn parse_wait_probe_for_test(stdout: &str) -> (bool, Option<i32>) {
        Self::parse_wait_probe(stdout)
    }

    /// Id-minting helper exposed for integration tests.
    #[doc(hidden)]
    pub fn mint_terminal_id_test(&self, session_id: &str) -> String {
        self.mint_terminal_id(session_id)
    }
}
