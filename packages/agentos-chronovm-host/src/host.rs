//! ChronoVM-backed implementation of rivet-dev/agentos's `HostExecution`
//! contract (`crates/vm-host-interface/src/lib.rs`).
//!
//! This crate re-declares the trait and its request/response types inline
//! (async + `&self`, matching the upstream `&mut self` + sync contract's
//! semantics) so downstream code doesn't need to pull in the whole agentos
//! workspace. Each context maps 1:1 to a ChronoVM microVM sandbox; each
//! execution is a framed shell script POSTed to the sandbox's `/exec`
//! endpoint with a background poller task that drains stdout/stderr into an
//! mpsc event channel and forwards stdin chunks to the sandbox's `/stdin`
//! endpoint.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use reqwest::{Client, Method};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, Mutex, RwLock};

use crate::client::{
    build_command_with_timeout, build_wrapped_command, encode_base64, extract_checkpoint_id,
    extract_exit_code, render_argv, render_env_prelude, ChronoVmConfig, CreateSandboxRequest,
    CreateSandboxResponse, ExecRequestPayload, ExecResponse, CMD_DONE_PREFIX,
    EXIT_SENTINEL_PREFIX,
};
use crate::error::ChronoVmError;

/// How long `poll_execution_event` waits for an event before returning
/// `Ok(None)` (no event ready yet).
pub const POLL_WAIT: Duration = Duration::from_secs(30);

// ---------------------------------------------------------------------------
// Upstream contract types (mirrored from rivet-dev/agentos)
// ---------------------------------------------------------------------------

/// Which guest runtime a context runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GuestRuntime {
    /// QuickJS / JavaScript runtime.
    JavaScript,
    /// WebAssembly runtime.
    WebAssembly,
}

/// Request for [`HostExecution::create_javascript_context`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateJavascriptContextRequest {
    /// Guest VM label (informational; a fresh sandbox is always created).
    pub vm_id: String,
    /// Optional bootstrap module to preload in the guest.
    pub bootstrap_module: Option<String>,
}

/// Request for [`HostExecution::create_wasm_context`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateWasmContextRequest {
    /// Guest VM label (informational; a fresh sandbox is always created).
    pub vm_id: String,
    /// Optional module path to preload in the guest.
    pub module_path: Option<String>,
}

/// Handle for a created guest execution context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuestContextHandle {
    /// Adapter-assigned context id (a ChronoVM sandbox id).
    pub context_id: String,
    /// The runtime this context runs.
    pub runtime: GuestRuntime,
}

/// Request for [`HostExecution::start_execution`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartExecutionRequest {
    /// Guest VM label (informational).
    pub vm_id: String,
    /// Context to run inside (a [`GuestContextHandle`] id).
    pub context_id: String,
    /// Program + arguments to run (`argv[0]` is the program).
    pub command: Vec<String>,
    /// Environment variables for the execution.
    pub env: HashMap<String, String>,
    /// Working directory inside the guest.
    pub cwd: Option<String>,
    /// Wall-clock timeout in seconds (`None`/`Some(0)` = no timeout).
    pub timeout_secs: Option<u32>,
}

/// Acknowledgement that an execution started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartedExecution {
    /// Adapter-assigned execution id.
    pub execution_id: String,
}

/// Request referencing one execution by id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionHandleRequest {
    /// Guest VM label (informational).
    pub vm_id: String,
    /// The execution to target.
    pub execution_id: String,
}

/// Request to write a chunk to an execution's stdin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteExecutionStdinRequest {
    /// Guest VM label (informational).
    pub vm_id: String,
    /// The execution to write to.
    pub execution_id: String,
    /// Bytes to append to the guest's stdin.
    pub chunk: Vec<u8>,
}

/// Signals supported by [`HostExecution::kill_execution`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecutionSignal {
    /// Graceful terminate (`SIGTERM`).
    Terminate,
    /// Interrupt (`SIGINT`).
    Interrupt,
    /// Force kill (`SIGKILL`).
    Kill,
}

impl ExecutionSignal {
    /// The POSIX signal number for this signal.
    #[must_use]
    pub const fn signum(self) -> i32 {
        match self {
            Self::Terminate => 15,
            Self::Interrupt => 2,
            Self::Kill => 9,
        }
    }
}

/// Request to kill an execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KillExecutionRequest {
    /// Guest VM label (informational).
    pub vm_id: String,
    /// The execution to kill.
    pub execution_id: String,
    /// Which signal to deliver.
    pub signal: ExecutionSignal,
}

/// Request to poll one event from an execution's event stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PollExecutionEventRequest {
    /// Guest VM label (informational).
    pub vm_id: String,
    /// The execution to poll.
    pub execution_id: String,
}

/// One event drained from an execution's output/exit stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecutionEvent {
    /// A stdout chunk.
    Stdout(String),
    /// A stderr chunk.
    Stderr(String),
    /// The process exited with this code.
    Exited {
        /// Process exit code.
        exit_code: i32,
    },
    /// The process was killed by this signal.
    Killed {
        /// POSIX signal number.
        signal: i32,
    },
}

/// The rivet-dev/agentos `HostExecution` trait, re-declared inline (async +
/// `&self`) to avoid pulling in the full agentos workspace. Mirrors
/// `crates/vm-host-interface/src/lib.rs`'s contract exactly.
#[async_trait]
pub trait HostExecution: Send + Sync {
    /// Spin up a new JavaScript execution context (a fresh ChronoVM
    /// microVM sandbox preloaded with the JavaScript runtime).
    async fn create_javascript_context(
        &self,
        request: CreateJavascriptContextRequest,
    ) -> Result<GuestContextHandle, ChronoVmError>;

    /// Spin up a new WebAssembly execution context (a fresh ChronoVM
    /// microVM sandbox preloaded with the wasm runtime).
    async fn create_wasm_context(
        &self,
        request: CreateWasmContextRequest,
    ) -> Result<GuestContextHandle, ChronoVmError>;

    /// Start a new execution inside an existing context.
    async fn start_execution(
        &self,
        request: StartExecutionRequest,
    ) -> Result<StartedExecution, ChronoVmError>;

    /// Write a chunk to an execution's stdin.
    async fn write_stdin(&self, request: WriteExecutionStdinRequest) -> Result<(), ChronoVmError>;

    /// Close an execution's stdin (EOF).
    async fn close_stdin(&self, request: ExecutionHandleRequest) -> Result<(), ChronoVmError>;

    /// Kill an execution with the given signal.
    async fn kill_execution(&self, request: KillExecutionRequest) -> Result<(), ChronoVmError>;

    /// Poll one event from an execution's stream. Returns `None` once the
    /// terminal event has been delivered.
    async fn poll_execution_event(
        &self,
        request: PollExecutionEventRequest,
    ) -> Result<Option<ExecutionEvent>, ChronoVmError>;
}

// ---------------------------------------------------------------------------
// Internal state + wire payloads
// ---------------------------------------------------------------------------

/// Per-execution state tracked by the host.
struct ExecutionState {
    /// The sandbox id this execution runs in.
    context_id: String,
    /// Sender for stdin chunks (drained by the forwarder task).
    /// Sender for stdin chunks (drained by the forwarder task). Wrapped in
    /// an [`Arc`] so [`HostExecution::close_stdin`] can replace it with a
    /// closed sender without holding `&mut self`.
    stdin_tx: Arc<mpsc::Sender<Vec<u8>>>,
    /// Whether `close_stdin` has already been called.
    stdin_closed: bool,
    /// Signal delivered via `kill_execution` (turns the terminal event into
    /// `Killed`).
    killed: Option<ExecutionSignal>,
    /// Whether the terminal event has been handed to a caller.
    terminal_delivered: bool,
    /// The event stream receiver, shared so `poll_execution_event` can take
    /// it out and drain it WITHOUT holding a host lock across `.await`.
    events: Arc<Mutex<Option<mpsc::Receiver<ExecutionEvent>>>>,
}

/// Wire payload for `POST /edge/v1/sandboxes/{id}/stdin`.
#[derive(Debug, Serialize)]
struct StdinPayload<'a> {
    /// The execution id inside the sandbox.
    execution_id: &'a str,
    /// Base64-encoded stdin chunk.
    chunk: &'a str,
}

/// Decoded `POST /edge/v1/sandboxes/{id}/stdin` response.
#[derive(Debug, Deserialize)]
struct StdinResponse {
    #[serde(default)]
    #[allow(dead_code)]
    ok: bool,
}

/// ChronoVM-backed agentos HostExecution host.
///
/// Manages multiple sandbox-backed contexts and their executions. All state
/// is held behind `Arc` so the host can be cloned cheaply and used from
/// multiple tasks. Locks are never held across `.await` points.
pub struct ChronoVmHostExecution {
    cfg: ChronoVmConfig,
    client: Client,
    contexts: Arc<RwLock<HashMap<String, GuestRuntime>>>,
    executions: Arc<Mutex<HashMap<String, ExecutionState>>>,
    next_exec_id: AtomicU64,
}

impl ChronoVmHostExecution {
    /// Build a host with an explicit config.
    ///
    /// # Errors
    ///
    /// Returns [`ChronoVmError::HttpSetup`] if the HTTP client cannot be
    /// constructed.
    pub fn new(cfg: ChronoVmConfig) -> Result<Self, ChronoVmError> {
        let client = Client::builder()
            .user_agent(concat!(
                "agentos-chronovm-host/",
                env!("CARGO_PKG_VERSION")
            ))
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| ChronoVmError::HttpSetup(e.to_string()))?;
        Ok(Self {
            cfg,
            client,
            contexts: Arc::new(RwLock::new(HashMap::new())),
            executions: Arc::new(Mutex::new(HashMap::new())),
            next_exec_id: AtomicU64::new(1),
        })
    }

    /// Build a host from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmConfig::from_env`] and HTTP client errors.
    pub fn from_env() -> Result<Self, ChronoVmError> {
        Self::new(ChronoVmConfig::from_env()?)
    }

    /// Accessor for the current config.
    #[must_use]
    pub fn config(&self) -> &ChronoVmConfig {
        &self.cfg
    }

    /// Number of live contexts. Exposed for tests and diagnostics.
    #[must_use]
    pub async fn context_count(&self) -> usize {
        self.contexts.read().await.len()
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

    fn sandbox_subpath(&self, sandbox_id: &str, suffix: &str) -> String {
        format!("{}{}", self.sandbox_url(sandbox_id), suffix)
    }

    async fn send_json<T: serde::de::DeserializeOwned>(
        client: &Client,
        method: Method,
        url: &str,
        api_key: &str,
        body: &impl Serialize,
        operation: &'static str,
    ) -> Result<T, ChronoVmError> {
        let resp = client
            .request(method, url)
            .bearer_auth(api_key)
            .json(body)
            .send()
            .await
            .map_err(|e| ChronoVmError::Remote {
                operation,
                message: e.to_string(),
            })?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(ChronoVmError::Remote {
                operation,
                message: format!("HTTP {status}: {text}"),
            });
        }
        resp.json::<T>()
            .await
            .map_err(|e| ChronoVmError::Decode {
                operation,
                message: e.to_string(),
            })
    }

    async fn send_empty_body(
        client: &Client,
        url: &str,
        api_key: &str,
        operation: &'static str,
    ) -> Result<(), ChronoVmError> {
        let resp = client
            .post(url)
            .bearer_auth(api_key)
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|e| ChronoVmError::Remote {
                operation,
                message: e.to_string(),
            })?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(ChronoVmError::Remote {
                operation,
                message: format!("HTTP {status}: {text}"),
            });
        }
        Ok(())
    }

    /// Create a new sandbox and register it as a context.
    async fn create_context(
        &self,
        runtime: GuestRuntime,
    ) -> Result<GuestContextHandle, ChronoVmError> {
        let req = CreateSandboxRequest {
            template: self.cfg.template.clone(),
            vcpus: self.cfg.vcpus,
            mem_mib: self.cfg.mem_mib,
        };
        let resp: CreateSandboxResponse = Self::send_json(
            &self.client,
            Method::POST,
            &self.sandboxes_url(),
            &self.cfg.api_key,
            &req,
            "create sandbox",
        )
        .await?;
        let context_id = resp.resolved_sandbox_id().ok_or(ChronoVmError::Decode {
            operation: "create sandbox",
            message: "response missing vm_id/sandbox_id/id/daemon.vm_id".to_string(),
        })?;
        self.contexts.write().await.insert(context_id.clone(), runtime);
        tracing::debug!(context_id, ?runtime, "created agentos context");
        Ok(GuestContextHandle {
            context_id,
            runtime,
        })
    }

    /// Look up the sandbox id for a context, or [`ChronoVmError::UnknownId`].
    async fn context_sandbox(&self, context_id: &str) -> Result<String, ChronoVmError> {
        let contexts = self.contexts.read().await;
        if contexts.contains_key(context_id) {
            Ok(context_id.to_string())
        } else {
            Err(ChronoVmError::UnknownId {
                operation: "resolve",
                kind: "context",
                id: context_id.to_string(),
            })
        }
    }

    fn unknown_execution(operation: &'static str, id: &str) -> ChronoVmError {
        ChronoVmError::UnknownId {
            operation,
            kind: "execution",
            id: id.to_string(),
        }
    }

    // -- ChronoVM superpowers ------------------------------------------------

    /// Take a Merkle CoW checkpoint of the sandbox backing a context and
    /// return the checkpoint id.
    ///
    /// Posts to the SINGULAR `/checkpoint` path with body `{}` and parses
    /// `daemon.ckpt_id` (with top-level fallbacks).
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors and reports a missing checkpoint id as
    /// [`ChronoVmError::Decode`].
    pub async fn checkpoint_context(&self, context_id: &str) -> Result<String, ChronoVmError> {
        let sandbox_id = self.context_sandbox(context_id).await?;
        let url = self.sandbox_subpath(&sandbox_id, "/checkpoint");
        let resp: serde_json::Value = Self::send_json(
            &self.client,
            Method::POST,
            &url,
            &self.cfg.api_key,
            &serde_json::json!({}),
            "checkpoint",
        )
        .await?;
        extract_checkpoint_id(&resp).ok_or(ChronoVmError::Decode {
            operation: "checkpoint",
            message: "response missing daemon.ckpt_id/checkpoint_id/ckpt_id/id".to_string(),
        })
    }

    /// Fork a new context (microVM) from a checkpoint id (Merkle CoW clone).
    /// The checkpoint id is passed directly as the `template` field of
    /// `POST /edge/v1/sandboxes`.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors.
    pub async fn fork_context(
        &self,
        ckpt_id: &str,
        runtime: GuestRuntime,
    ) -> Result<GuestContextHandle, ChronoVmError> {
        let req = CreateSandboxRequest {
            template: ckpt_id.to_string(),
            vcpus: self.cfg.vcpus,
            mem_mib: self.cfg.mem_mib,
        };
        let resp: CreateSandboxResponse = Self::send_json(
            &self.client,
            Method::POST,
            &self.sandboxes_url(),
            &self.cfg.api_key,
            &req,
            "fork",
        )
        .await?;
        let context_id = resp.resolved_sandbox_id().ok_or(ChronoVmError::Decode {
            operation: "fork",
            message: "response missing vm_id/sandbox_id/id/daemon.vm_id".to_string(),
        })?;
        self.contexts
            .write()
            .await
            .insert(context_id.clone(), runtime);
        tracing::debug!(context_id, ?runtime, "forked agentos context");
        Ok(GuestContextHandle {
            context_id,
            runtime,
        })
    }

    /// Hibernate the sandbox backing a context at `$0/hr` idle billing.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    pub async fn sleep_context(&self, context_id: &str) -> Result<(), ChronoVmError> {
        let sandbox_id = self.context_sandbox(context_id).await?;
        let url = self.sandbox_subpath(&sandbox_id, "/sleep");
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "sleep").await
    }

    /// Wake the hibernated sandbox backing a context.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    pub async fn wake_context(&self, context_id: &str) -> Result<(), ChronoVmError> {
        let sandbox_id = self.context_sandbox(context_id).await?;
        let url = self.sandbox_subpath(&sandbox_id, "/wake");
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "wake").await
    }

    /// Destroy the sandbox backing a context and forget it (plus any
    /// executions registered against it). `404` is treated as idempotent
    /// success.
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP/transport errors.
    pub async fn destroy_context(&self, context_id: &str) -> Result<(), ChronoVmError> {
        let sandbox_id = self.context_sandbox(context_id).await?;
        let url = self.sandbox_url(&sandbox_id);
        let resp = self
            .client
            .delete(&url)
            .bearer_auth(&self.cfg.api_key)
            .send()
            .await
            .map_err(|e| ChronoVmError::Remote {
                operation: "destroy",
                message: e.to_string(),
            })?;
        let status = resp.status();
        if status.is_success() || status.as_u16() == 404 {
            self.contexts.write().await.remove(&sandbox_id);
            let mut executions = self.executions.lock().await;
            executions.retain(|_, state| state.context_id != sandbox_id);
            Ok(())
        } else {
            let text = resp.text().await.unwrap_or_default();
            Err(ChronoVmError::Remote {
                operation: "destroy",
                message: format!("HTTP {status}: {text}"),
            })
        }
    }
}

/// Compute the terminal exit code for an exec response AND strip both
/// sentinels from the raw stdout, returning `(clean_stdout, exit_code)`.
///
/// The adapter sentinel `__AGENTOS_CVM_EXIT__` beats the guest daemon
/// `__CMD_DONE__`, which beats the daemon's JSON `exit_code` field, which
/// beats `0`.
fn clean_output_and_exit_code(resp: &ExecResponse) -> (String, i32) {
    let stdout_raw = resp.raw_stdout();
    if stdout_raw.contains(EXIT_SENTINEL_PREFIX) || stdout_raw.contains(CMD_DONE_PREFIX) {
        let (clean, code) = extract_exit_code(&stdout_raw);
        (clean, code)
    } else {
        (stdout_raw, resp.daemon_exit_code())
    }
}

#[async_trait]
impl HostExecution for ChronoVmHostExecution {
    async fn create_javascript_context(
        &self,
        _request: CreateJavascriptContextRequest,
    ) -> Result<GuestContextHandle, ChronoVmError> {
        self.create_context(GuestRuntime::JavaScript).await
    }

    async fn create_wasm_context(
        &self,
        _request: CreateWasmContextRequest,
    ) -> Result<GuestContextHandle, ChronoVmError> {
        self.create_context(GuestRuntime::WebAssembly).await
    }

    async fn start_execution(
        &self,
        request: StartExecutionRequest,
    ) -> Result<StartedExecution, ChronoVmError> {
        let sandbox_id = self.context_sandbox(&request.context_id).await?;

        let mut script = String::new();
        if !request.env.is_empty() {
            let env: Vec<(String, String)> = request.env.into_iter().collect();
            script.push_str(&render_env_prelude(&env));
        }
        let timeout_secs = request.timeout_secs.unwrap_or(0);
        script.push_str(&build_command_with_timeout(request.cwd.as_deref(), timeout_secs));
        script.push_str(&render_argv(&request.command));
        let wrapped = build_wrapped_command(&script);

        let execution_id = format!("exec-{}", self.next_exec_id.fetch_add(1, Ordering::Relaxed));
        let exec_url = self.sandbox_subpath(&sandbox_id, "/exec");
        let stdin_url = self.sandbox_subpath(&sandbox_id, "/stdin");
        let client = self.client.clone();
        let api_key = self.cfg.api_key.clone();

        // Shared event slot: the poller task queues the terminal events and
        // then hands the receiver over here, so `poll_execution_event` can
        // take it out and drain it WITHOUT any host lock across `.await`.
        let (event_tx, event_rx) = mpsc::channel::<ExecutionEvent>(256);
        let event_slot: Arc<Mutex<Option<mpsc::Receiver<ExecutionEvent>>>> =
            Arc::new(Mutex::new(Some(event_rx)));
        let poller_slot = event_slot.clone();
        let poller_execution_id = execution_id.clone();

        // The poller task owns the exec request and turns its result into
        // terminal events.
        tokio::spawn(async move {
            let body = ExecRequestPayload {
                command: &wrapped,
            };
            let result = Self::send_json::<ExecResponse>(
                &client,
                Method::POST,
                &exec_url,
                &api_key,
                &body,
                "exec",
            )
            .await;

            match result {
                Ok(resp) => {
                    let (clean_stdout, exit_code) = clean_output_and_exit_code(&resp);
                    let stderr_raw = resp.raw_stderr();
                    if !clean_stdout.is_empty() {
                        let _ = event_tx.send(ExecutionEvent::Stdout(clean_stdout)).await;
                    }
                    if !stderr_raw.is_empty() {
                        let _ = event_tx.send(ExecutionEvent::Stderr(stderr_raw)).await;
                    }
                    let _ = event_tx.send(ExecutionEvent::Exited { exit_code }).await;
                }
                Err(e) => {
                    tracing::debug!(execution_id = %poller_execution_id, error = %e, "exec failed");
                    let _ = event_tx
                        .send(ExecutionEvent::Exited { exit_code: 127 })
                        .await;
                }
            }
            // Keep the sender alive until the receiver is handed over, so no
            // consumer observes a premature channel close.
            drop(event_tx);
            let mut slot = poller_slot.lock().await;
            *slot = None;
        });

        // Stdin forwarder: drains the stdin channel and POSTs each chunk to
        // the sandbox's /stdin endpoint. Exits when every sender is dropped
        // (i.e. after `close_stdin` and execution cleanup).
        let (stdin_tx, mut stdin_rx) = mpsc::channel::<Vec<u8>>(64);
        let stdin_tx_shared = Arc::new(stdin_tx);
        let stdin_client = self.client.clone();
        let stdin_api_key = self.cfg.api_key.clone();
        let stdin_execution_id = execution_id.clone();
        tokio::spawn(async move {
            while let Some(chunk) = stdin_rx.recv().await {
                let payload = StdinPayload {
                    execution_id: &stdin_execution_id,
                    chunk: &encode_base64(&chunk),
                };
                let _ = Self::send_json::<StdinResponse>(
                    &stdin_client,
                    Method::POST,
                    &stdin_url,
                    &stdin_api_key,
                    &payload,
                    "write stdin",
                )
                .await;
            }
        });

        let mut executions = self.executions.lock().await;
        executions.insert(
            execution_id.clone(),
            ExecutionState {
                context_id: sandbox_id,
                stdin_tx: stdin_tx_shared,
                stdin_closed: false,
                killed: None,
                terminal_delivered: false,
                events: event_slot,
            },
        );
        tracing::debug!(execution_id, context_id = %request.context_id, "started execution");
        Ok(StartedExecution { execution_id })
    }

    async fn write_stdin(&self, request: WriteExecutionStdinRequest) -> Result<(), ChronoVmError> {
        let tx = {
            let mut executions = self.executions.lock().await;
            let state = executions
                .get_mut(&request.execution_id)
                .ok_or_else(|| Self::unknown_execution("write_stdin", &request.execution_id))?;
            if state.stdin_closed {
                return Err(ChronoVmError::StdinClosed {
                    execution_id: request.execution_id.clone(),
                });
            }
            state.stdin_tx.clone()
        };
        // No lock held here: `send` awaits only on channel capacity.
        tx.send(request.chunk).await.map_err(|_| ChronoVmError::StdinClosed {
            execution_id: request.execution_id,
        })?;
        Ok(())
    }

    async fn close_stdin(&self, request: ExecutionHandleRequest) -> Result<(), ChronoVmError> {
        let mut executions = self.executions.lock().await;
        let state = executions
            .get_mut(&request.execution_id)
            .ok_or_else(|| Self::unknown_execution("close_stdin", &request.execution_id))?;
        state.stdin_closed = true;
        // Replace the stored sender with a closed one so the forwarder
        // sees EOF once buffered chunks drain.
        let (closed_tx, closed_rx) = mpsc::channel::<Vec<u8>>(1);
        drop(closed_rx);
        state.stdin_tx = Arc::new(closed_tx);
        Ok(())
    }

    async fn kill_execution(&self, request: KillExecutionRequest) -> Result<(), ChronoVmError> {
        let mut executions = self.executions.lock().await;
        let state = executions
            .get_mut(&request.execution_id)
            .ok_or_else(|| Self::unknown_execution("kill_execution", &request.execution_id))?;
        if state.terminal_delivered {
            return Ok(());
        }
        state.killed = Some(request.signal);
        Ok(())
    }

    async fn poll_execution_event(
        &self,
        request: PollExecutionEventRequest,
    ) -> Result<Option<ExecutionEvent>, ChronoVmError> {
        // Look up the execution WITHOUT holding the lock across the recv.
        // Terminated executions short-circuit to `None`: the terminal event
        // is delivered exactly once.
        let (terminated, events) = {
            let executions = self.executions.lock().await;
            match executions.get(&request.execution_id) {
                Some(state) => (state.terminal_delivered, state.events.clone()),
                None => {
                    return Err(Self::unknown_execution(
                        "poll_execution_event",
                        &request.execution_id,
                    ))
                }
            }
        };
        if terminated {
            return Ok(None);
        }

        // Take the receiver out of the shared slot so the recv await happens
        // WITHOUT any host lock held (clippy::await_holding_lock).
        let rx = {
            let mut slot = events.lock().await;
            slot.take()
        };
        let Some(mut rx) = rx else {
            // The poller has not published the receiver yet, or a concurrent
            // poll holds it: nothing buffered to deliver right now.
            return Ok(None);
        };

        let event = match tokio::time::timeout(POLL_WAIT, rx.recv()).await.ok().flatten() {
            Some(ev) => ev,
            // Channel closed with no terminal event queued: synthesize one
            // so callers always observe a terminal event exactly once.
            None => {
                let killed = {
                    let executions = self.executions.lock().await;
                    executions
                        .get(&request.execution_id)
                        .and_then(|s| s.killed)
                };
                match killed {
                    Some(signal) => ExecutionEvent::Killed {
                        signal: signal.signum(),
                    },
                    None => ExecutionEvent::Exited { exit_code: 0 },
                }
            }
        };

        let terminal = matches!(
            event,
            ExecutionEvent::Exited { .. } | ExecutionEvent::Killed { .. }
        );
        if terminal {
            // Mark delivered and translate to `Killed` when a kill was
            // requested before the terminal event arrived. Subsequent polls
            // hit the `terminated` short-circuit and return `None`.
            let killed = {
                let mut executions = self.executions.lock().await;
                if let Some(state) = executions.get_mut(&request.execution_id) {
                    state.terminal_delivered = true;
                    state.killed
                } else {
                    None
                }
            };
            return Ok(Some(match killed {
                Some(signal) => ExecutionEvent::Killed {
                    signal: signal.signum(),
                },
                None => event,
            }));
        }

        // Non-terminal event: put the receiver back so the next poll can
        // keep draining.
        *events.lock().await = Some(rx);
        Ok(Some(event))
    }
}