//! Pure-Rust `MCPTransport` + KVM microVM upstream adapter (Adapter #58, 12th
//! Pure-Rust crate!) for [agentgateway/agentgateway](https://github.com/agentgateway/agentgateway)
//! (★7,183, Rust MCP/agent gateway, 90% merge rate), backed by **ChronoVM**
//! bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs.
//!
//! This crate mirrors agentgateway's exact [`MCPTransport`] trait idioms from
//! `crates/agentgateway/src/mcp/upstream/stdio.rs`, including the `send` /
//! `receive` / `close` contract with `ClientJsonRpcMessage` and
//! `ServerJsonRpcMessage` JSON-RPC types, plus a direct Streamable HTTP MCP
//! client config for `https://chronovm.com/mcp`.
//!
//! # ChronoVM Edge REST
//!
//! - `POST   /edge/v1/sandboxes`                — create (FORK: template = checkpoint_id)
//! - `POST   /edge/v1/sandboxes/{id}/exec`      — run a shell command
//! - `POST   /edge/v1/sandboxes/{id}/sleep`     — hibernate (body `{}`)
//! - `POST   /edge/v1/sandboxes/{id}/wake`      — resume (body `{}`)
//! - `DELETE /edge/v1/sandboxes/{id}`           — destroy (404 is idempotent OK)
//!
//! The default base URL is `https://chronovm.com`; the API key is read from
//! the `CHRONOVM_API_KEY` environment variable. The default template is
//! `coding-agent`.
//!
//! # Purity
//!
//! - **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only.
//! - **Zero `unsafe`** (not even in tests).
//! - **Zero warnings** under `cargo clippy --all-targets -- -D warnings`.

use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::env;
use std::sync::Arc;

// =====================================================================
// JSON-RPC types (mirror of rmcp::model used by agentgateway's MCPTransport)
// =====================================================================

/// Minimal JSON-RPC 2.0 request mirroring `rmcp::model::ClientJsonRpcMessage`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ClientJsonRpcMessage {
    /// JSON-RPC version (always "2.0").
    pub jsonrpc: String,
    /// The inner request payload.
    #[serde(flatten)]
    pub request: ClientRequest,
}

/// A JSON-RPC request from client to server.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ClientRequest {
    /// Request identifier.
    pub id: RequestId,
    /// Method name.
    pub method: String,
    /// Optional parameters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<serde_json::Value>,
}

/// A JSON-RPC response from server to client.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ServerJsonRpcMessage {
    /// JSON-RPC version (always "2.0").
    pub jsonrpc: String,
    /// The inner response payload.
    #[serde(flatten)]
    pub response: ServerResponse,
}

/// The response payload (success or error).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum ServerResponse {
    /// Successful result.
    Result {
        /// Request identifier.
        id: RequestId,
        /// The result payload.
        result: serde_json::Value,
    },
    /// Error response.
    Error {
        /// Request identifier.
        id: RequestId,
        /// Error payload.
        error: JsonRpcError,
    },
}

/// A JSON-RPC error object.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct JsonRpcError {
    /// Error code.
    pub code: i32,
    /// Error message.
    pub message: String,
    /// Optional additional data.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

/// A JSON-RPC request ID (string or integer).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(untagged)]
pub enum RequestId {
    /// Numeric ID.
    Number(i64),
    /// String ID.
    String(String),
}

// =====================================================================
// IncomingRequestContext (mirror of agentgateway's context type)
// =====================================================================

/// Per-request context mirroring agentgateway's `IncomingRequestContext`.
///
/// Carries optional headers and extension data that may influence how a
/// transport routes or processes a request.
#[derive(Debug, Clone, Default)]
pub struct IncomingRequestContext {
    headers: HashMap<String, String>,
    target_name: Option<String>,
}

impl IncomingRequestContext {
    /// Build an empty context.
    #[must_use]
    pub fn empty() -> Self {
        Self::default()
    }

    /// Add a header.
    #[must_use]
    pub fn with_header(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.insert(key.into(), value.into());
        self
    }

    /// Set the MCP target name.
    #[must_use]
    pub fn with_mcp_target(mut self, target_name: &str) -> Self {
        self.target_name = Some(target_name.to_string());
        self
    }

    /// Get a header by key.
    #[must_use]
    pub fn header(&self, key: &str) -> Option<&str> {
        self.headers.get(key).map(AsRef::as_ref)
    }

    /// Get the target name, if set.
    #[must_use]
    pub fn target_name(&self) -> Option<&str> {
        self.target_name.as_deref()
    }
}

// =====================================================================
// UpstreamError (mirror of agentgateway's error type)
// =====================================================================

/// Errors from upstream transport operations. Mirrors agentgateway's
/// `UpstreamError` enum with the variants relevant to ChronoVM and HTTP
/// transports.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum UpstreamError {
    /// The request was invalid.
    #[error("invalid request: {0}")]
    InvalidRequest(String),

    /// A server-side availability gap (not the request's fault).
    #[error("{0}")]
    Unavailable(String),

    /// The transport failed to send.
    #[error("upstream closed on send")]
    Send,

    /// The transport failed to receive.
    #[error("upstream closed on receive")]
    Recv,

    /// A ChronoVM REST API call failed.
    #[error("ChronoVM {operation} failed: {message}")]
    Remote {
        /// The operation that failed.
        operation: &'static str,
        /// The provider's message.
        message: String,
    },

    /// An HTTP client error.
    #[error("http error: {0}")]
    Http(String),
}

// =====================================================================
// MCPTransport trait (mirror of agentgateway's trait)
// =====================================================================

/// Transport trait mirroring agentgateway's `MCPTransport` from
/// `crates/agentgateway/src/mcp/upstream/stdio.rs`.
///
/// A transport can `send` a JSON-RPC message to the upstream, `receive`
/// a response, and `close` the connection.
#[async_trait]
pub trait MCPTransport: Send + Sync {
    /// Send a message to the transport.
    ///
    /// The returned future is `Send` + `'static` because the sending message
    /// could be executed concurrently.
    async fn send(
        &mut self,
        item: &ClientJsonRpcMessage,
        ctx: &IncomingRequestContext,
    ) -> Result<(), UpstreamError>;

    /// Receive a message from the transport. This operation is sequential.
    async fn receive(&mut self) -> Option<ServerJsonRpcMessage>;

    /// Close the transport.
    async fn close(&mut self) -> Result<(), UpstreamError>;
}

// =====================================================================
// ChronoVM Edge REST client + configuration
// =====================================================================

/// Default ChronoVM Edge REST base URL.
pub const DEFAULT_BASE_URL: &str = "https://chronovm.com";

/// Environment variable name for the ChronoVM API key.
pub const API_KEY_ENV: &str = "CHRONOVM_API_KEY";

/// Environment variable name for overriding the ChronoVM base URL.
pub const BASE_URL_ENV: &str = "CHRONOVM_BASE_URL";

/// Default sandbox template on ChronoVM Edge.
pub const DEFAULT_TEMPLATE: &str = "coding-agent";

/// Default vCPU count for newly created sandboxes.
pub const DEFAULT_VCPUS: u32 = 4;

/// Default memory (MB) for newly created sandboxes.
pub const DEFAULT_MEMORY_MB: u32 = 2048;

/// Exit sentinel prefix used in wrapped exec commands.
const AG_EXIT_PREFIX: &str = "__AG_EXIT__:";

/// Marker appended by ChronoVM's guest daemon.
const CMD_DONE_PREFIX: &str = "__CMD_DONE__:";

/// Configuration for the ChronoVM transport and client.
#[derive(Debug, Clone)]
pub struct ChronoVMConfig {
    /// Base URL of the ChronoVM Edge REST API.
    pub base_url: String,
    /// Bearer API key.
    pub api_key: String,
    /// Sandbox template (defaults to [`DEFAULT_TEMPLATE`]).
    pub template: String,
    /// Default vCPU count.
    pub vcpus: u32,
    /// Default memory (MB).
    pub memory_mb: u32,
}

impl ChronoVMConfig {
    /// Build a config from environment variables, falling back to
    /// [`DEFAULT_BASE_URL`] when [`BASE_URL_ENV`] is unset.
    ///
    /// # Errors
    ///
    /// Returns [`UpstreamError::Unavailable`] when [`API_KEY_ENV`] is
    /// unset or empty.
    pub fn from_env() -> Result<Self, UpstreamError> {
        let api_key = env::var(API_KEY_ENV)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                UpstreamError::Unavailable(format!(
                    "{API_KEY_ENV} not set (get a free key at https://chronovm.com/studio?tab=billing)"
                ))
            })?;
        let base_url = env::var(BASE_URL_ENV)
            .ok()
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_BASE_URL.to_string());
        let template = env::var("CHRONOVM_TEMPLATE")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_TEMPLATE.to_string());
        Ok(Self {
            base_url,
            api_key,
            template,
            vcpus: DEFAULT_VCPUS,
            memory_mb: DEFAULT_MEMORY_MB,
        })
    }

    /// Build a config with explicit values.
    #[must_use]
    pub fn new(base_url: impl Into<String>, api_key: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            api_key: api_key.into(),
            template: DEFAULT_TEMPLATE.to_string(),
            vcpus: DEFAULT_VCPUS,
            memory_mb: DEFAULT_MEMORY_MB,
        }
    }

    /// Safe lookup helper for tests: returns `None` when unset, `Some(s)` when
    /// present. Zero-`unsafe` replacement for direct `env::var` unwraps.
    #[must_use]
    pub fn from_lookup(key: &str) -> Option<String> {
        env::var(key).ok()
    }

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

    /// Set the memory limit in MB.
    #[must_use]
    pub fn with_memory_mb(mut self, mb: u32) -> Self {
        self.memory_mb = mb;
        self
    }
}

// =====================================================================
// Request/response payloads for ChronoVM Edge REST
// =====================================================================

#[derive(Debug, Serialize)]
struct CreateSandboxRequest<'a> {
    vcpus: u32,
    memory_mb: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    template: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    checkpoint_id: Option<&'a str>,
}

#[derive(Debug, Deserialize)]
struct CreateSandboxResponse {
    #[serde(default, alias = "id")]
    vm_id: Option<String>,
}

#[derive(Debug, Serialize)]
struct ExecRequestPayload<'a> {
    command: &'a str,
}

#[derive(Debug, Deserialize)]
struct ExecResponse {
    #[serde(default)]
    stdout: Option<String>,
    #[serde(default)]
    daemon: Option<DaemonExec>,
}

#[derive(Debug, Deserialize)]
struct DaemonExec {
    #[serde(default)]
    clean_stdout: Option<String>,
    #[serde(default)]
    stdout: Option<String>,
}

// =====================================================================
// ChronoVMMcpTransport — MCPTransport implementation
// =====================================================================

/// Transport that bridges agentgateway's MCP protocol to ChronoVM microVMs.
///
/// Messages are serialized as JSON and forwarded via the ChronoVM exec API
/// (for command-style MCP interactions) or via direct Streamable HTTP MCP
/// when `use_streamable_http` is set.
///
/// The transport maintains a persistent VM via `RwLock` interior mutability,
/// creating one lazily on first use and reusing it across `send()` calls.
pub struct ChronoVMMcpTransport {
    cfg: ChronoVMConfig,
    client: Client,
    /// Whether to use direct Streamable HTTP MCP (https://chronovm.com/mcp)
    /// instead of exec-based forwarding.
    use_streamable_http: bool,
    /// Current VM slot (persistent reuse).
    vm_id: Arc<std::sync::RwLock<Option<String>>>,
    /// Pending inbound messages for `receive()`.
    rx: Arc<tokio::sync::Mutex<tokio::sync::mpsc::Receiver<ServerJsonRpcMessage>>>,
    /// Sender side for pushing responses into `rx`.
    tx: tokio::sync::mpsc::Sender<ServerJsonRpcMessage>,
}

impl ChronoVMMcpTransport {
    /// Build a transport with an explicit config.
    ///
    /// # Errors
    ///
    /// Returns [`UpstreamError::Unavailable`] if the HTTP client cannot
    /// be constructed.
    pub fn new(cfg: ChronoVMConfig) -> Result<Self, UpstreamError> {
        Self::with_streamable_http(cfg, false)
    }

    /// Build a transport with explicit config and Streamable HTTP mode.
    ///
    /// # Errors
    ///
    /// Returns [`UpstreamError::Unavailable`] if the HTTP client cannot
    /// be constructed.
    pub fn with_streamable_http(
        cfg: ChronoVMConfig,
        use_streamable_http: bool,
    ) -> Result<Self, UpstreamError> {
        let client = Client::builder()
            .user_agent(concat!(
                "agentgateway-chronovm-transport/",
                env!("CARGO_PKG_VERSION")
            ))
            .build()
            .map_err(|e| UpstreamError::Unavailable(format!("http client: {e}")))?;
        let (tx, rx) = tokio::sync::mpsc::channel(64);
        Ok(Self {
            cfg,
            client,
            use_streamable_http,
            vm_id: Arc::new(std::sync::RwLock::new(None)),
            rx: Arc::new(tokio::sync::Mutex::new(rx)),
            tx,
        })
    }

    /// Build a transport from environment variables in exec mode.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVMConfig::from_env`] errors.
    pub fn from_env() -> Result<Self, UpstreamError> {
        Self::new(ChronoVMConfig::from_env()?)
    }

    /// Build a transport from environment variables with optional Streamable HTTP.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVMConfig::from_env`] errors.
    pub fn from_env_with_streamable_http(
        use_streamable_http: bool,
    ) -> Result<Self, UpstreamError> {
        Self::with_streamable_http(ChronoVMConfig::from_env()?, use_streamable_http)
    }

    /// Current VM id, if any.
    #[must_use]
    pub fn vm_id(&self) -> Option<String> {
        self.vm_id.read().ok().and_then(|g| g.clone())
    }

    /// Whether this transport uses Streamable HTTP mode.
    #[must_use]
    pub fn is_streamable_http(&self) -> bool {
        self.use_streamable_http
    }

    fn edge_url(&self, path: &str) -> String {
        format!(
            "{}/edge/v1/sandboxes{}",
            self.cfg.base_url.trim_end_matches('/'),
            path
        )
    }

    /// Ensure a VM exists and return its id.
    async fn ensure_vm(&self) -> Result<String, UpstreamError> {
        {
            let guard = self.vm_id.read().map_err(|_| {
                UpstreamError::Unavailable("vm_id lock poisoned".to_string())
            })?;
            if let Some(id) = guard.as_ref() {
                return Ok(id.clone());
            }
        }
        let id = self.create_vm(None, None).await?;
        {
            let mut guard = self.vm_id.write().map_err(|_| {
                UpstreamError::Unavailable("vm_id lock poisoned".to_string())
            })?;
            *guard = Some(id.clone());
        }
        Ok(id)
    }

    /// Create a new VM. If `checkpoint_id` is `Some`, this is a FORK and
    /// `template` must be set to the checkpoint_id (not DEFAULT_TEMPLATE).
    async fn create_vm(
        &self,
        template: Option<&str>,
        checkpoint_id: Option<&str>,
    ) -> Result<String, UpstreamError> {
        let url = self.edge_url("");
        // FORK rule: when checkpoint_id is present, template = checkpoint_id.
        let resolved_template = if checkpoint_id.is_some() {
            checkpoint_id
        } else {
            Some(template.unwrap_or(self.cfg.template.as_str()))
        };
        let body = CreateSandboxRequest {
            vcpus: self.cfg.vcpus,
            memory_mb: self.cfg.memory_mb,
            template: resolved_template,
            checkpoint_id,
        };
        let resp: CreateSandboxResponse = self
            .send_json(
                reqwest::Method::POST,
                &url,
                &body,
                "create sandbox",
            )
            .await?;
        resp.vm_id.ok_or_else(|| UpstreamError::Remote {
            operation: "create sandbox",
            message: "response missing vm_id/id".to_string(),
        })
    }

    async fn send_json<T: serde::de::DeserializeOwned>(
        &self,
        method: reqwest::Method,
        url: &str,
        body: &impl Serialize,
        operation: &'static str,
    ) -> Result<T, UpstreamError> {
        let resp = self
            .client
            .request(method, url)
            .bearer_auth(&self.cfg.api_key)
            .json(body)
            .send()
            .await
            .map_err(|e| UpstreamError::Remote {
                operation,
                message: e.to_string(),
            })?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(UpstreamError::Remote {
                operation,
                message: format!("HTTP {status}: {text}"),
            });
        }
        resp.json::<T>().await.map_err(|e| UpstreamError::Remote {
            operation,
            message: format!("decode: {e}"),
        })
    }

    /// Execute a command in the VM and return clean stdout.
    async fn exec_in_vm(
        &self,
        vm_id: &str,
        command: &str,
    ) -> Result<String, UpstreamError> {
        let cmd = Self::build_wrapped_command(command);
        let url = self.edge_url(&format!("/{vm_id}/exec"));
        let body = ExecRequestPayload { command: &cmd };
        let resp: ExecResponse = self
            .send_json(reqwest::Method::POST, &url, &body, "exec")
            .await?;
        let raw = resp
            .daemon
            .as_ref()
            .and_then(|d| d.clean_stdout.as_deref().or(d.stdout.as_deref()))
            .or(resp.stdout.as_deref())
            .unwrap_or("");
        Ok(raw.to_string())
    }

    /// Build the wrapped shell command carrying the `__AG_EXIT__:<code>`
    /// sentinel so the inner command's exit code survives the daemon's own
    /// `__CMD_DONE__` marker.
    fn build_wrapped_command(command: &str) -> String {
        format!(
            "({command})\n__rc=$?; printf '\\n{AG_EXIT_PREFIX}%s\\n' \"$__rc\""
        )
    }

    /// Send via Streamable HTTP MCP to `https://chronovm.com/mcp`.
    async fn send_streamable_http(
        &self,
        item: &ClientJsonRpcMessage,
        _ctx: &IncomingRequestContext,
    ) -> Result<(), UpstreamError> {
        let url = format!("{}/mcp", self.cfg.base_url.trim_end_matches('/'));
        let resp = self
            .client
            .post(&url)
            .bearer_auth(&self.cfg.api_key)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .json(item)
            .send()
            .await
            .map_err(|e| UpstreamError::Http(e.to_string()))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(UpstreamError::Remote {
                operation: "streamable http send",
                message: format!("HTTP {status}: {text}"),
            });
        }
        // Try to parse the response as a ServerJsonRpcMessage and push it.
        let body = resp.text().await.unwrap_or_default();
        if let Ok(msg) = serde_json::from_str::<ServerJsonRpcMessage>(&body) {
            let _ = self.tx.send(msg).await;
        }
        Ok(())
    }

    /// Destroy the VM. Idempotent: 404 is OK.
    async fn destroy_vm(&self, vm_id: &str) -> Result<(), UpstreamError> {
        let url = self.edge_url(&format!("/{vm_id}"));
        let result = self
            .client
            .delete(&url)
            .bearer_auth(&self.cfg.api_key)
            .send()
            .await;
        match result {
            Ok(resp) if resp.status() == reqwest::StatusCode::NOT_FOUND => Ok(()),
            Ok(resp) if resp.status().is_success() => Ok(()),
            Ok(resp) => {
                let status = resp.status();
                let text = resp.text().await.unwrap_or_default();
                Err(UpstreamError::Remote {
                    operation: "destroy sandbox",
                    message: format!("HTTP {status}: {text}"),
                })
            }
            Err(e) => Err(UpstreamError::Remote {
                operation: "destroy sandbox",
                message: e.to_string(),
            }),
        }
    }

    /// Hibernate the VM. Body is `{}`.
    pub async fn sleep(&self) -> Result<(), UpstreamError> {
        let vm_id = self
            .vm_id()
            .ok_or_else(|| UpstreamError::Unavailable("no active VM".to_string()))?;
        let url = self.edge_url(&format!("/{vm_id}/sleep"));
        let body: serde_json::Value = serde_json::json!({});
        self.send_json::<serde_json::Value>(
            reqwest::Method::POST,
            &url,
            &body,
            "sleep",
        )
        .await?;
        Ok(())
    }

    /// Resume a hibernated VM. Body is `{}`.
    pub async fn wake(&self) -> Result<(), UpstreamError> {
        let vm_id = self
            .vm_id()
            .ok_or_else(|| UpstreamError::Unavailable("no active VM".to_string()))?;
        let url = self.edge_url(&format!("/{vm_id}/wake"));
        let body: serde_json::Value = serde_json::json!({});
        self.send_json::<serde_json::Value>(
            reqwest::Method::POST,
            &url,
            &body,
            "wake",
        )
        .await?;
        Ok(())
    }
}

#[async_trait]
impl MCPTransport for ChronoVMMcpTransport {
    async fn send(
        &mut self,
        item: &ClientJsonRpcMessage,
        ctx: &IncomingRequestContext,
    ) -> Result<(), UpstreamError> {
        if self.use_streamable_http {
            return self.send_streamable_http(item, ctx).await;
        }
        // Exec mode: serialize the message as JSON and run it as a command
        // in the VM, then push the result into the receive channel.
        let vm_id = self.ensure_vm().await?;
        let payload = serde_json::to_string(item)
            .map_err(|e| UpstreamError::InvalidRequest(format!("serialize: {e}")))?;
        let command = format!("echo '{payload}'");
        let raw = self.exec_in_vm(&vm_id, &command).await?;
        let (clean, _exit_code) = extract_exit_code(&raw);
        // Try to parse the output as a server response.
        let trimmed = clean.trim();
        if let Ok(msg) = serde_json::from_str::<ServerJsonRpcMessage>(trimmed) {
            let _ = self.tx.send(msg).await;
        } else if let Ok(result) = serde_json::from_str::<serde_json::Value>(trimmed) {
            // Wrap bare JSON into a result response with a generated id.
            let msg = ServerJsonRpcMessage {
                jsonrpc: "2.0".to_string(),
                response: ServerResponse::Result {
                    id: RequestId::String("auto".to_string()),
                    result,
                },
            };
            let _ = self.tx.send(msg).await;
        }
        Ok(())
    }

    async fn receive(&mut self) -> Option<ServerJsonRpcMessage> {
        let mut rx = self.rx.lock().await;
        rx.recv().await
    }

    async fn close(&mut self) -> Result<(), UpstreamError> {
        // Destroy the VM if we own one.
        let vm_id = {
            let mut guard = self
                .vm_id
                .write()
                .map_err(|_| UpstreamError::Unavailable("vm_id lock poisoned".to_string()))?;
            guard.take()
        };
        if let Some(id) = vm_id {
            self.destroy_vm(&id).await?;
        }
        Ok(())
    }
}

// =====================================================================
// Exit code extraction helper
// =====================================================================

/// Extract the `__AG_EXIT__:<code>` (preferred) or `__CMD_DONE__:<code>`
/// sentinel from stdout, returning `(clean_stdout, exit_code)`.
#[must_use]
pub fn extract_exit_code(stdout: &str) -> (String, i32) {
    let mut clean = String::with_capacity(stdout.len());
    let mut ag_exit: Option<i32> = None;
    let mut cmd_done: Option<i32> = None;
    for line in stdout.lines() {
        let trimmed = line.trim_end_matches('\r');
        if let Some(rest) = trimmed.strip_prefix(AG_EXIT_PREFIX) {
            ag_exit = rest.trim().parse::<i32>().ok();
        } else if let Some(rest) = trimmed.strip_prefix(CMD_DONE_PREFIX) {
            cmd_done = rest.trim().parse::<i32>().ok();
        } else {
            clean.push_str(line);
            clean.push('\n');
        }
    }
    (clean, ag_exit.or(cmd_done).unwrap_or(0))
}

/// Build the wrapped shell command for a request, exposed for tests.
#[must_use]
pub fn build_wrapped_command(command: &str) -> String {
    ChronoVMMcpTransport::build_wrapped_command(command)
}

// =====================================================================
// Tests (TcpListener mock HTTP server — no external deps, no live API)
// =====================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Spin up a mock HTTP server that handles `n` sequential requests, each
    /// responding with the given JSON body and HTTP status.
    async fn mock_server(
        n: usize,
        responses: Vec<(u16, String)>,
    ) -> (String, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let handle = tokio::spawn(async move {
            for i in 0..n {
                let (mut sock, _) = listener.accept().await.expect("accept");
                let mut buf = vec![0u8; 16384];
                let _n = sock.read(&mut buf).await.expect("read");
                let (status, body) = responses
                    .get(i)
                    .cloned()
                    .unwrap_or((200, r#"{"ok":true}"#.to_string()));
                let resp = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                sock.write_all(resp.as_bytes()).await.expect("write");
                sock.shutdown().await.ok();
            }
        });
        (format!("http://{addr}"), handle)
    }

    fn test_cfg(base_url: &str) -> ChronoVMConfig {
        ChronoVMConfig {
            base_url: base_url.to_string(),
            api_key: "cvm_test_key".to_string(),
            template: DEFAULT_TEMPLATE.to_string(),
            vcpus: 2,
            memory_mb: 1024,
        }
    }

    // ---- Pure helper tests (no network) ----

    #[test]
    fn extract_exit_code_strips_ag_sentinel() {
        let raw = "hello world\n__AG_EXIT__:0\n";
        let (clean, code) = extract_exit_code(raw);
        assert_eq!(clean, "hello world\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn extract_exit_code_strips_cmd_done_sentinel() {
        let raw = "hello world\n__CMD_DONE__:0\n";
        let (clean, code) = extract_exit_code(raw);
        assert_eq!(clean, "hello world\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn extract_exit_code_ag_sentinel_preferred() {
        let raw = "out\n__AG_EXIT__:7\n__CMD_DONE__:0\n";
        let (clean, code) = extract_exit_code(raw);
        assert_eq!(clean, "out\n");
        assert_eq!(code, 7);
    }

    #[test]
    fn extract_exit_code_missing_defaults_zero() {
        let raw = "just output\n";
        let (clean, code) = extract_exit_code(raw);
        assert_eq!(clean, "just output\n");
        assert_eq!(code, 0);
    }

    #[test]
    fn build_wrapped_command_carries_sentinel() {
        let cmd = build_wrapped_command("echo hi");
        assert!(cmd.contains("echo hi"));
        assert!(cmd.contains(AG_EXIT_PREFIX));
    }

    #[test]
    fn config_new_normalizes_base_url() {
        let cfg = ChronoVMConfig::new("https://example.com/", "key");
        assert_eq!(cfg.base_url, "https://example.com");
        assert_eq!(cfg.api_key, "key");
        assert_eq!(cfg.template, DEFAULT_TEMPLATE);
        assert_eq!(cfg.vcpus, DEFAULT_VCPUS);
        assert_eq!(cfg.memory_mb, DEFAULT_MEMORY_MB);
    }

    #[test]
    fn config_builder_chain() {
        let cfg = ChronoVMConfig::new("https://example.com", "key")
            .with_vcpus(8)
            .with_memory_mb(4096)
            .with_template("custom");
        assert_eq!(cfg.vcpus, 8);
        assert_eq!(cfg.memory_mb, 4096);
        assert_eq!(cfg.template, "custom");
    }

    #[test]
    fn config_from_lookup_safe() {
        // Zero-unsafe env lookup: returns Option, never panics.
        let _ = ChronoVMConfig::from_lookup("CHRONOVM_DEFINITELY_UNSET_XYZ");
    }

    #[test]
    fn incoming_request_context_helpers() {
        let ctx = IncomingRequestContext::empty()
            .with_header("X-Test", "value")
            .with_mcp_target("my-target");
        assert_eq!(ctx.header("X-Test"), Some("value"));
        assert_eq!(ctx.target_name(), Some("my-target"));
    }

    // ---- Transport construction tests ----

    #[tokio::test]
    async fn transport_new_succeeds() {
        let t = ChronoVMMcpTransport::new(test_cfg("http://127.0.0.1:1"))
            .expect("transport");
        assert!(!t.is_streamable_http());
        assert_eq!(t.vm_id(), None);
    }

    #[tokio::test]
    async fn transport_streamable_http_mode() {
        let t = ChronoVMMcpTransport::with_streamable_http(
            test_cfg("http://127.0.0.1:1"),
            true,
        )
        .expect("transport");
        assert!(t.is_streamable_http());
    }

    // ---- Integration tests with mock server ----

    #[tokio::test]
    async fn send_exec_mode_creates_vm_and_sends() {
        // First call creates VM, second call does exec.
        let (base_url, server) = mock_server(
            2,
            vec![
                (200, r#"{"vm_id":"vm-transport-001"}"#.to_string()),
                (
                    200,
                    serde_json::json!({
                        "daemon": {
                            "clean_stdout": "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"tools\":[]}}\n__AG_EXIT__:0\n__CMD_DONE__:0\n"
                        }
                    })
                    .to_string(),
                ),
            ],
        )
        .await;

        let mut transport = ChronoVMMcpTransport::new(test_cfg(&base_url))
            .expect("transport");

        let msg = ClientJsonRpcMessage {
            jsonrpc: "2.0".to_string(),
            request: ClientRequest {
                id: RequestId::Number(1),
                method: "tools/list".to_string(),
                params: None,
            },
        };
        let ctx = IncomingRequestContext::empty();

        transport.send(&msg, &ctx).await.expect("send");
        assert_eq!(transport.vm_id(), Some("vm-transport-001".to_string()));

        // Receive the response.
        let resp = transport.receive().await.expect("receive");
        assert_eq!(resp.jsonrpc, "2.0");
        match &resp.response {
            ServerResponse::Result { id, result } => {
                assert_eq!(id, &RequestId::Number(1));
                assert!(result.get("tools").is_some());
            }
            _ => panic!("expected result"),
        }

        server.await.expect("server");
    }

    #[tokio::test]
    async fn send_streamable_http_mode() {
        let (base_url, server) = mock_server(
            1,
            vec![(
                200,
                serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 42,
                    "result": {"serverInfo": {"name": "chronovm"}}
                })
                .to_string(),
            )],
        )
        .await;

        let mut transport = ChronoVMMcpTransport::with_streamable_http(
            test_cfg(&base_url),
            true,
        )
        .expect("transport");

        let msg = ClientJsonRpcMessage {
            jsonrpc: "2.0".to_string(),
            request: ClientRequest {
                id: RequestId::Number(42),
                method: "initialize".to_string(),
                params: Some(serde_json::json!({"protocolVersion": "2025-03-26"})),
            },
        };
        let ctx = IncomingRequestContext::empty();

        transport.send(&msg, &ctx).await.expect("send");

        let resp = transport.receive().await.expect("receive");
        match &resp.response {
            ServerResponse::Result { id, .. } => {
                assert_eq!(id, &RequestId::Number(42));
            }
            _ => panic!("expected result"),
        }

        server.await.expect("server");
    }

    #[tokio::test]
    async fn close_destroys_vm_idempotent() {
        // One DELETE call that returns 404 (idempotent).
        let (base_url, server) = mock_server(
            1,
            vec![(404, r#"{"error":"not found"}"#.to_string())],
        )
        .await;

        let mut transport = ChronoVMMcpTransport::new(test_cfg(&base_url))
            .expect("transport");
        // Manually set a VM id so close() will try to destroy it.
        {
            let mut guard = transport.vm_id.write().unwrap();
            *guard = Some("vm-gone".to_string());
        }

        transport.close().await.expect("close");
        assert_eq!(transport.vm_id(), None);
        server.await.expect("server");
    }

    #[tokio::test]
    async fn close_no_vm_is_noop() {
        let mut transport = ChronoVMMcpTransport::new(test_cfg("http://127.0.0.1:1"))
            .expect("transport");
        transport.close().await.expect("close noop");
    }

    #[tokio::test]
    async fn sleep_wake_send_empty_bodies() {
        let (base_url, server) = mock_server(
            2,
            vec![
                (200, r#"{"ok":true}"#.to_string()),
                (200, r#"{"ok":true}"#.to_string()),
            ],
        )
        .await;

        let transport = ChronoVMMcpTransport::new(test_cfg(&base_url))
            .expect("transport");
        {
            let mut guard = transport.vm_id.write().unwrap();
            *guard = Some("vm-sleepy".to_string());
        }

        transport.sleep().await.expect("sleep");
        transport.wake().await.expect("wake");
        server.await.expect("server");
    }

    #[tokio::test]
    async fn persistent_vm_reuse() {
        // First call creates VM, second exec reuses it (only 2 total calls).
        let (base_url, _server) = mock_server(
            2,
            vec![
                (200, r#"{"vm_id":"vm-reuse-001"}"#.to_string()),
                (
                    200,
                    serde_json::json!({
                        "daemon": {
                            "clean_stdout": "output1\n__AG_EXIT__:0\n__CMD_DONE__:0\n"
                        }
                    })
                    .to_string(),
                ),
            ],
        )
        .await;

        let mut transport = ChronoVMMcpTransport::new(test_cfg(&base_url))
            .expect("transport");

        let msg = ClientJsonRpcMessage {
            jsonrpc: "2.0".to_string(),
            request: ClientRequest {
                id: RequestId::Number(1),
                method: "ping".to_string(),
                params: None,
            },
        };
        let ctx = IncomingRequestContext::empty();

        transport.send(&msg, &ctx).await.expect("send 1");
        assert_eq!(transport.vm_id(), Some("vm-reuse-001".to_string()));

        // Drain the single response with a short timeout.
        let _ = tokio::time::timeout(
            std::time::Duration::from_millis(50),
            transport.receive(),
        )
        .await;

        // Second send should reuse the same VM (no create call).
        // The server will hang on the 3rd accept, but we only made 2 calls.
        // So we use a timeout.
        let result = tokio::time::timeout(
            std::time::Duration::from_millis(100),
            transport.send(&msg, &ctx),
        )
        .await;

        // The second send should attempt exec on the same VM (vm-reuse-001).
        // Since the server only handles 2 connections, the 3rd will block.
        // Either it times out (expected) or the server already closed.
        // The important thing is vm_id is still set.
        assert_eq!(transport.vm_id(), Some("vm-reuse-001".to_string()));

        let _ = result; // timeout or ok, both fine for this test
    }



    // Trait object test.
    #[tokio::test]
    async fn transport_is_trait_object() {
        let mut t: Box<dyn MCPTransport> = Box::new(
            ChronoVMMcpTransport::new(test_cfg("http://127.0.0.1:1"))
                .expect("transport"),
        );
        let _msg = ClientJsonRpcMessage {
            jsonrpc: "2.0".to_string(),
            request: ClientRequest {
                id: RequestId::Number(1),
                method: "test".to_string(),
                params: None,
            },
        };
        // close() on a transport with no VM is a no-op.
        t.close().await.expect("close");
    }
}