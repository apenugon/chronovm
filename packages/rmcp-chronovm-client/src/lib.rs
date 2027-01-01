#![forbid(unsafe_code)]
//! Pure-Rust Streamable HTTP MCP client & zero-auth trial sandbox toolkit
//! (Adapter #65, 16th pure-Rust crate!) for
//! [modelcontextprotocol/rust-sdk](https://github.com/modelcontextprotocol/rust-sdk)
//! (`rmcp`) developers who want to connect Rust agents to **ChronoVM**'s live
//! Streamable HTTP MCP server at `https://chronovm.com/mcp`
//! (`16` tools / `7` prompts / `39` resources), backed by bare-metal
//! AMD Zen 5 / Linux 6.12 KVM microVMs.
//!
//! This crate speaks the MCP Streamable HTTP wire contract directly over
//! `reqwest` + `rustls` — no `rmcp` dependency required for basic use — and
//! also emits a ready-to-paste `rmcp::transport::StreamableHttpClientTransportConfig`
//! snippet for projects that DO depend on `rmcp` (see
//! [`rmcp_transport_snippet`]).
//!
//! # Wire contract (verified live against `https://chronovm.com/mcp`)
//!
//! 1. Headers: `Content-Type: application/json`,
//!    `Accept: application/json, text/event-stream`, optional
//!    `Authorization: Bearer <CHRONOVM_API_KEY>`, and `MCP-Session-Id: <sid>`
//!    once returned by `initialize` (captured case-insensitively).
//! 2. `initialize` — JSON-RPC `POST /mcp`; the response may arrive as
//!    `application/json` **or** as `text/event-stream` (`data: {...}\n\n`
//!    frames); both are parsed cleanly.
//! 3. `notifications/initialized` — notification `POST /mcp` (`200`/`202`/
//!    `204` all accepted).
//! 4. `tools/list` → typed [`McpToolInfo`] entries.
//! 5. `tools/call` → [`McpToolResult`] with `Vec<McpContent>` + `isError`.
//! 6. `resources/list` / `prompts/list` — same JSON-RPC 2.0 pattern.
//! 7. Session teardown — `DELETE /mcp` with `MCP-Session-Id`
//!    (`200`/`204`/`404` all treated as a clean close).
//!
//! # Zero-auth trial sandbox
//!
//! [`RmcpChronoVMClient::mint_agent_trial_key`] calls the zero-auth MCP tool
//! `mint_agent_trial_key` (NO API key required!) and parses the returned
//! `cvm_trk_*` trial key; [`RmcpChronoVMClient::playground_swarm_merge`] is a
//! second zero-auth proof (instant live microVM swarm merge). Sandbox
//! lifecycle helpers ([`RmcpChronoVMClient::create_sandbox`],
//! [`RmcpChronoVMClient::exec_in_sandbox`], …) are typed `tools/call`
//! wrappers that require a session (`connect()` first).
//!
//! # Purity
//!
//! - **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only.
//! - **Zero `unsafe`** (not even in tests).
//! - **Zero warnings** under `cargo clippy --all-targets -- -D warnings`.

use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

// =====================================================================
// Constants
// =====================================================================

/// Default ChronoVM Streamable HTTP MCP endpoint.
pub const DEFAULT_MCP_URL: &str = "https://chronovm.com/mcp";

/// Environment variable name for the ChronoVM API key (optional — zero-auth
/// trial mode works without it).
pub const API_KEY_ENV: &str = "CHRONOVM_API_KEY";

/// Environment variable name for overriding the MCP endpoint URL.
pub const MCP_URL_ENV: &str = "CHRONOVM_MCP_URL";

/// MCP protocol version negotiated by `initialize`.
pub const PROTOCOL_VERSION: &str = "2025-06-18";

/// `clientInfo.name` advertised in `initialize`.
pub const CLIENT_INFO_NAME: &str = "rmcp-chronovm-client";

/// `clientInfo.version` advertised in `initialize`.
pub const CLIENT_INFO_VERSION: &str = "0.1.0";

/// Name of the zero-auth trial-key minting MCP tool.
pub const TOOL_MINT_TRIAL_KEY: &str = "mint_agent_trial_key";

/// Name of the zero-auth playground swarm-merge MCP tool.
pub const TOOL_PLAYGROUND_SWARM_MERGE: &str = "playground_swarm_merge";

/// Name of the sandbox creation MCP tool.
pub const TOOL_CREATE_SANDBOX: &str = "create_sandbox";

/// Name of the sandbox exec MCP tool.
pub const TOOL_EXEC_IN_SANDBOX: &str = "exec_in_sandbox";

/// Name of the sandbox checkpoint MCP tool.
pub const TOOL_CHECKPOINT_SANDBOX: &str = "checkpoint_sandbox";

/// Name of the sandbox fork MCP tool.
pub const TOOL_FORK_SANDBOX: &str = "fork_sandbox";

/// Name of the sandbox sleep MCP tool.
pub const TOOL_SLEEP_SANDBOX: &str = "sleep_sandbox";

/// Name of the sandbox wake MCP tool.
pub const TOOL_WAKE_SANDBOX: &str = "wake_sandbox";

/// Name of the sandbox delete MCP tool.
pub const TOOL_DELETE_SANDBOX: &str = "delete_sandbox";

/// Name of the tools listing MCP method.
const METHOD_TOOLS_LIST: &str = "tools/list";

/// Name of the tools call MCP method.
const METHOD_TOOLS_CALL: &str = "tools/call";

/// Name of the resources listing MCP method.
const METHOD_RESOURCES_LIST: &str = "resources/list";

/// Name of the prompts listing MCP method.
const METHOD_PROMPTS_LIST: &str = "prompts/list";

/// Name of the initialize MCP method.
const METHOD_INITIALIZE: &str = "initialize";

/// Name of the initialized notification.
const METHOD_INITIALIZED_NOTIFICATION: &str = "notifications/initialized";

// =====================================================================
// Errors
// =====================================================================

/// Errors raised by the ChronoVM Streamable HTTP MCP client.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RmcpClientError {
    /// The HTTP client or request could not be built.
    #[error("http setup: {0}")]
    HttpSetup(String),

    /// A transport-level error while talking to the MCP server.
    #[error("{operation}: {message}")]
    Transport {
        /// The logical operation that failed, e.g. `initialize`.
        operation: &'static str,
        /// Transport-level message.
        message: String,
    },

    /// The server answered with a non-success HTTP status.
    #[error("{operation}: HTTP {status}: {body}")]
    HttpStatus {
        /// The logical operation that failed.
        operation: &'static str,
        /// The HTTP status code.
        status: u16,
        /// (Truncated) response body.
        body: String,
    },

    /// The JSON-RPC envelope could not be decoded (neither JSON nor SSE).
    #[error("{operation}: undecodable response body: {body}")]
    BadResponse {
        /// The logical operation that failed.
        operation: &'static str,
        /// (Truncated) raw body.
        body: String,
    },

    /// The server returned a JSON-RPC `error` object.
    #[error("json-rpc error {code}: {message}")]
    JsonRpc {
        /// JSON-RPC error code.
        code: i32,
        /// JSON-RPC error message.
        message: String,
    },

    /// A tool result carried `isError: true`.
    #[error("tool `{tool}` failed: {detail}")]
    ToolError {
        /// The tool that reported failure.
        tool: String,
        /// Flattened text detail from the result content blocks.
        detail: String,
    },

    /// A typed helper could not parse the expected field from the result.
    #[error("{operation}: {field} missing from tool result: {body}")]
    Parse {
        /// The logical operation that failed.
        operation: &'static str,
        /// The missing field name.
        field: &'static str,
        /// (Truncated) raw result JSON.
        body: String,
    },

    /// The session was required (e.g. sandbox lifecycle) but `connect()` has
    /// not been called yet.
    #[error("not connected: call connect().await first (or use the zero-auth helpers)")]
    NotConnected,
}

// =====================================================================
// MCP protocol types
// =====================================================================

/// One MCP content block returned inside a `tools/call` result.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct McpContent {
    /// Block type, e.g. `text`, `image`, `resource`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Inline text payload (present for `type: "text"`).
    #[serde(default)]
    pub text: Option<String>,
    /// Full original block, for `image`/`resource`/unknown types.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// Typed result of a `tools/call` invocation.
#[derive(Debug, Clone, Deserialize)]
pub struct McpToolResult {
    /// Content blocks returned by the tool.
    #[serde(default)]
    pub content: Vec<McpContent>,
    /// Whether the tool itself flagged failure (distinct from JSON-RPC error).
    #[serde(rename = "isError", alias = "is_error", default)]
    pub is_error: bool,
}

impl McpToolResult {
    /// All `text` payload blocks joined with newlines.
    #[must_use]
    pub fn joined_text(&self) -> String {
        self.content
            .iter()
            .filter(|c| c.kind == "text")
            .filter_map(|c| c.text.as_deref())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Typed description of an MCP tool from `tools/list`.
#[derive(Debug, Clone, Deserialize)]
pub struct McpToolInfo {
    /// Tool name.
    pub name: String,
    /// Human-readable description (empty when absent).
    #[serde(default)]
    pub description: String,
    /// JSON Schema for the tool's `inputSchema` (kept raw).
    #[serde(default, rename = "inputSchema")]
    pub input_schema: Value,
}

/// Typed description of an MCP resource from `resources/list`.
#[derive(Debug, Clone, Deserialize)]
pub struct McpResourceInfo {
    /// Resource URI.
    pub uri: String,
    /// Resource name (empty when absent).
    #[serde(default)]
    pub name: String,
    /// Raw resource metadata (description, mime type, ...).
    #[serde(default, flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// Typed description of an MCP prompt from `prompts/list`.
#[derive(Debug, Clone, Deserialize)]
pub struct McpPromptInfo {
    /// Prompt name.
    pub name: String,
    /// Human-readable description (empty when absent).
    #[serde(default)]
    pub description: String,
    /// Raw prompt argument declarations.
    #[serde(default)]
    pub arguments: Vec<Value>,
}

/// The `initialize` result payload (fields we surface).
#[derive(Debug, Clone, Deserialize)]
pub struct ServerInfo {
    /// Server-reported name.
    #[serde(default)]
    pub name: String,
    /// Server-reported version.
    #[serde(default)]
    pub version: String,
    /// Protocol version negotiated by the server.
    #[serde(default, rename = "protocolVersion")]
    pub protocol_version: String,
}

/// JSON-RPC 2.0 error object.
#[derive(Debug, Clone, Deserialize)]
pub struct JsonRpcError {
    /// Error code.
    pub code: i32,
    /// Error message.
    pub message: String,
    /// Optional structured details.
    #[serde(default)]
    pub data: Option<Value>,
}

/// A decoded JSON-RPC 2.0 response envelope.
#[derive(Debug, Clone, Deserialize)]
pub struct JsonRpcResponse {
    /// JSON-RPC version (always `"2.0"`).
    #[serde(default)]
    pub jsonrpc: String,
    /// The correlated request id.
    #[serde(default)]
    pub id: Option<Value>,
    /// The success payload (mutually exclusive with `error`).
    #[serde(default)]
    pub result: Option<Value>,
    /// The error payload (mutually exclusive with `result`).
    #[serde(default)]
    pub error: Option<JsonRpcError>,
}

// =====================================================================
// Body decoding: application/json AND text/event-stream
// =====================================================================

/// Decode a response body that may be either `application/json` or
/// `text/event-stream` (`data: {...}` frames separated by blank lines).
///
/// For SSE, the FIRST frame that parses as a JSON object carrying either
/// `result` or `error` wins (later frames — e.g. `ping` notifications or a
/// second copy of the response — are ignored). A plain JSON body is also
/// accepted regardless of the declared content type.
///
/// # Errors
///
/// Returns [`RmcpClientError::BadResponse`] when neither form parses.
fn decode_json_rpc_body(
    content_type: Option<&str>,
    body: &str,
    operation: &'static str,
) -> Result<JsonRpcResponse, RmcpClientError> {
    let truncated = |s: &str| s.chars().take(500).collect::<String>();

    // Fast path: an SSE body never starts with '{', a JSON body always does
    // (after optional whitespace), so branch on the declared content type.
    if content_type
        .map(|ct| ct.to_ascii_lowercase().contains("text/event-stream"))
        .unwrap_or(false)
    {
        if let Some(resp) = first_sse_json_response(body) {
            return Ok(resp);
        }
    }

    // Plain JSON path (also the final fallback for mislabeled SSE bodies).
    let trimmed = body.trim();
    if let Ok(resp) = serde_json::from_str::<JsonRpcResponse>(trimmed) {
        return Ok(resp);
    }
    if let Some(resp) = first_sse_json_response(body) {
        return Ok(resp);
    }
    Err(RmcpClientError::BadResponse {
        operation,
        body: truncated(body),
    })
}

/// Scan SSE frames (`data: <json>` lines) for the first JSON object that
/// looks like a JSON-RPC response (has `result` or `error`).
fn first_sse_json_response(body: &str) -> Option<JsonRpcResponse> {
    for line in body.lines() {
        let Some(payload) = line.strip_prefix("data:").map(str::trim) else {
            continue;
        };
        if payload.is_empty() {
            continue;
        }
        if let Ok(value) = serde_json::from_str::<Value>(payload) {
            if value.get("result").is_some() || value.get("error").is_some() {
                if let Ok(resp) = serde_json::from_value::<JsonRpcResponse>(value) {
                    return Some(resp);
                }
            }
        }
    }
    None
}

// =====================================================================
// Configuration
// =====================================================================

/// Configuration for [`RmcpChronoVMClient`].
#[derive(Debug, Clone)]
pub struct RmcpClientConfig {
    /// Streamable HTTP MCP endpoint (default [`DEFAULT_MCP_URL`]).
    pub mcp_url: String,
    /// Bearer API key; when `None` the client runs in zero-auth trial mode
    /// and omits the `Authorization` header entirely.
    pub api_key: Option<String>,
    /// Per-request timeout.
    pub timeout: Duration,
}

impl RmcpClientConfig {
    /// Build a zero-auth config for the live ChronoVM endpoint.
    #[must_use]
    pub fn zero_auth() -> Self {
        Self {
            mcp_url: DEFAULT_MCP_URL.to_string(),
            api_key: None,
            timeout: Duration::from_secs(30),
        }
    }

    /// Build a config with an explicit URL (zero-auth when `api_key` is
    /// `None`), normalizing trailing slashes.
    #[must_use]
    pub fn new(mcp_url: impl Into<String>, api_key: Option<String>) -> Self {
        Self {
            mcp_url: mcp_url.into().trim_end_matches('/').to_string(),
            api_key: api_key.filter(|k| !k.trim().is_empty()),
            timeout: Duration::from_secs(30),
        }
    }

    /// Safe environment lookup helper: `None` when unset/empty. Zero-`unsafe`
    /// replacement for `env::var` unwraps in tests.
    #[must_use]
    pub fn from_lookup(key: &str) -> Option<String> {
        std::env::var(key)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    /// Build a config from environment variables: zero-auth trial mode when
    /// [`API_KEY_ENV`] is unset, Bearer mode otherwise.
    #[must_use]
    pub fn from_env() -> Self {
        Self {
            mcp_url: Self::from_lookup(MCP_URL_ENV).unwrap_or_else(|| DEFAULT_MCP_URL.to_string()),
            api_key: Self::from_lookup(API_KEY_ENV),
            timeout: Duration::from_secs(30),
        }
    }

    /// Set the per-request timeout.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Set the Bearer API key.
    #[must_use]
    pub fn with_api_key(mut self, api_key: impl Into<String>) -> Self {
        self.api_key = Some(api_key.into());
        self
    }

    /// Whether this config runs in zero-auth trial mode.
    #[must_use]
    pub fn is_zero_auth(&self) -> bool {
        self.api_key.is_none()
    }
}

// =====================================================================
// The client
// =====================================================================

/// Streamable HTTP MCP client for ChronoVM's live MCP server, plus a
/// zero-auth trial sandbox toolkit.
///
/// Lifecycle: build with [`RmcpChronoVMClient::new`] (or `from_env`), then
/// [`connect`](Self::connect) performs `initialize` + captures the
/// `MCP-Session-Id` + sends `notifications/initialized`. Zero-auth helpers
/// ([`mint_agent_trial_key`](Self::mint_agent_trial_key),
/// [`playground_swarm_merge`](Self::playground_swarm_merge)) work WITHOUT
/// connecting. [`close`](Self::close) tears the session down with
/// `DELETE /mcp` (200/204/404 all treated as a clean close).
pub struct RmcpChronoVMClient {
    cfg: RmcpClientConfig,
    client: Client,
    /// JSON-RPC request id counter (starts at 1; `initialize` uses id 1).
    next_id: Arc<AtomicU64>,
    /// Session id captured (case-insensitively) from `initialize`.
    session: Arc<tokio::sync::RwLock<Option<String>>>,
}

impl RmcpChronoVMClient {
    /// Build a client from an explicit config.
    ///
    /// # Errors
    ///
    /// Returns [`RmcpClientError::HttpSetup`] if the HTTP client cannot be
    /// constructed.
    pub fn new(cfg: RmcpClientConfig) -> Result<Self, RmcpClientError> {
        let client = Client::builder()
            .user_agent(concat!(
                "rmcp-chronovm-client/",
                env!("CARGO_PKG_VERSION")
            ))
            .timeout(cfg.timeout)
            // The mock test harness answers one request per connection
            // (`Connection: close`); MCP calls are short request/response
            // pairs, so disable pooling for deterministic behavior.
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| RmcpClientError::HttpSetup(e.to_string()))?;
        Ok(Self {
            cfg,
            client,
            next_id: Arc::new(AtomicU64::new(1)),
            session: Arc::new(tokio::sync::RwLock::new(None)),
        })
    }

    /// Build a zero-auth client for the live ChronoVM MCP endpoint.
    ///
    /// # Errors
    ///
    /// Propagates [`RmcpChronoVMClient::new`] errors.
    pub fn zero_auth() -> Result<Self, RmcpClientError> {
        Self::new(RmcpClientConfig::zero_auth())
    }

    /// Build a client from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates [`RmcpChronoVMClient::new`] errors.
    pub fn from_env() -> Result<Self, RmcpClientError> {
        Self::new(RmcpClientConfig::from_env())
    }

    /// The configured MCP endpoint URL.
    #[must_use]
    pub fn mcp_url(&self) -> &str {
        &self.cfg.mcp_url
    }

    /// Whether this client runs in zero-auth trial mode.
    #[must_use]
    pub fn is_zero_auth(&self) -> bool {
        self.cfg.is_zero_auth()
    }

    /// The current MCP session id, if `initialize` succeeded.
    #[must_use]
    pub async fn session_id(&self) -> Option<String> {
        self.session.read().await.clone()
    }

    fn next_request_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::SeqCst)
    }

    fn request_body(&self, id: Option<u64>, method: &str, params: Value) -> Value {
        let mut body = serde_json::Map::new();
        body.insert("jsonrpc".to_string(), Value::from("2.0"));
        if let Some(id) = id {
            body.insert("id".to_string(), Value::from(id));
        }
        body.insert("method".to_string(), Value::from(method));
        body.insert("params".to_string(), params);
        Value::Object(body)
    }

    /// Build the request builder with the shared headers (auth is omitted
    /// entirely in zero-auth mode).
    fn post_request(&self, body: &Value) -> reqwest::RequestBuilder {
        let mut req = self
            .client
            .post(&self.cfg.mcp_url)
            .header("Accept", "application/json, text/event-stream")
            .json(body);
        if let Some(key) = self.cfg.api_key.as_deref() {
            req = req.bearer_auth(key);
        }
        req
    }

    /// Send a JSON-RPC request and decode the response envelope. All
    /// post-handshake requests carry the captured `MCP-Session-Id` header
    /// (when present).
    async fn rpc_request(
        &self,
        id: u64,
        method: &'static str,
        params: Value,
    ) -> Result<Value, RmcpClientError> {
        let body = self.request_body(Some(id), method, params);
        let req = self.post_request(&body);
        let resp = self
            .with_session_header(req)
            .await
            .send()
            .await
            .map_err(|e| RmcpClientError::Transport {
                operation: method,
                message: e.to_string(),
            })?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(RmcpClientError::HttpStatus {
                operation: method,
                status: status.as_u16(),
                body: text.chars().take(500).collect(),
            });
        }
        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let text = resp.text().await.map_err(|e| {
            RmcpClientError::Transport {
                operation: method,
                message: e.to_string(),
            }
        })?;
        let envelope = decode_json_rpc_body(content_type.as_deref(), &text, method)?;
        if let Some(err) = envelope.error {
            return Err(RmcpClientError::JsonRpc {
                code: err.code,
                message: err.message,
            });
        }
        envelope.result.ok_or_else(|| RmcpClientError::BadResponse {
            operation: method,
            body: text.chars().take(500).collect(),
        })
    }

    /// Send a JSON-RPC notification (no `id`, no response parsing).
    /// `200` / `202` / `204` are all accepted.
    async fn rpc_notify(
        &self,
        method: &'static str,
        params: Value,
    ) -> Result<(), RmcpClientError> {
        let body = self.request_body(None, method, params);
        let req = self.post_request(&body);
        let resp = self
            .with_session_header(req)
            .await
            .send()
            .await
            .map_err(|e| RmcpClientError::Transport {
                operation: method,
                message: e.to_string(),
            })?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(RmcpClientError::HttpStatus {
                operation: method,
                status: status.as_u16(),
                body: text.chars().take(500).collect(),
            });
        }
        Ok(())
    }

    // -----------------------------------------------------------------
    // Typed sandbox lifecycle helpers (require a connected session)
    // -----------------------------------------------------------------

    /// Attach the `MCP-Session-Id` header when a session exists.
    async fn with_session_header(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match self.session.read().await.as_deref() {
            Some(sid) => req.header("MCP-Session-Id", sid),
            None => req,
        }
    }

    /// Perform the full MCP handshake: `initialize` (capturing the
    /// `mcp-session-id` response header case-insensitively and tolerating
    /// both JSON and SSE bodies) followed by `notifications/initialized`.
    ///
    /// Calling this a second time replaces the previous session.
    ///
    /// # Errors
    ///
    /// Propagates transport/decode errors from either leg.
    pub async fn connect(&self) -> Result<ServerInfo, RmcpClientError> {
        let params = serde_json::json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": {
                "name": CLIENT_INFO_NAME,
                "version": CLIENT_INFO_VERSION,
            }
        });
        let body = self.request_body(Some(self.next_request_id()), METHOD_INITIALIZE, params);
        let resp = self
            .post_request(&body)
            .send()
            .await
            .map_err(|e| RmcpClientError::Transport {
                operation: METHOD_INITIALIZE,
                message: e.to_string(),
            })?;

        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(RmcpClientError::HttpStatus {
                operation: METHOD_INITIALIZE,
                status: status.as_u16(),
                body: text.chars().take(500).collect(),
            });
        }

        // Capture MCP-Session-Id case-insensitively (reqwest header lookup is
        // already case-insensitive; we normalize for our own store).
        let sid = resp
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
            .filter(|s| !s.is_empty());
        if let Some(sid) = sid {
            *self.session.write().await = Some(sid);
        }

        let content_type = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let text = resp.text().await.map_err(|e| {
            RmcpClientError::Transport {
                operation: METHOD_INITIALIZE,
                message: e.to_string(),
            }
        })?;
        let envelope = decode_json_rpc_body(content_type.as_deref(), &text, METHOD_INITIALIZE)?;
        if let Some(err) = envelope.error {
            return Err(RmcpClientError::JsonRpc {
                code: err.code,
                message: err.message,
            });
        }
        let result = envelope.result.ok_or_else(|| RmcpClientError::BadResponse {
            operation: METHOD_INITIALIZE,
            body: text.chars().take(500).collect(),
        })?;
        // protocolVersion lives at result["protocolVersion"]; server fields
        // live under result["serverInfo"]. Merge them for ServerInfo.
        let mut merged = result.clone();
        let si_entries: Vec<(String, Value)> = merged
            .get("serverInfo")
            .and_then(Value::as_object)
            .map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default();
        if let Some(obj) = merged.as_object_mut() {
            for (k, v) in si_entries {
                obj.insert(k, v);
            }
        }
        let info: ServerInfo = serde_json::from_value(merged).map_err(|e| {
            RmcpClientError::Transport {
                operation: METHOD_INITIALIZE,
                message: format!("decode serverInfo: {e}"),
            }
        })?;

        // Second leg of the handshake: the notification carries the session
        // header once captured.
        self.rpc_notify(METHOD_INITIALIZED_NOTIFICATION, serde_json::json!({}))
            .await?;
        Ok(info)
    }

    /// Tear down the MCP session with `DELETE /mcp` (carrying
    /// `MCP-Session-Id`). `200` / `204` / `404` are all treated as a clean
    /// close; a no-op when no session is active.
    ///
    /// # Errors
    ///
    /// Propagates transport errors and non-{200,204,404} statuses.
    pub async fn close(&self) -> Result<(), RmcpClientError> {
        let sid = self.session.read().await.clone();
        let Some(sid) = sid else {
            return Ok(());
        };
        let mut req = self.client.delete(&self.cfg.mcp_url);
        if let Some(key) = self.cfg.api_key.as_deref() {
            req = req.bearer_auth(key);
        }
        let resp = req
            .header("MCP-Session-Id", sid)
            .send()
            .await
            .map_err(|e| RmcpClientError::Transport {
                operation: "close",
                message: e.to_string(),
            })?;
        let status = resp.status();
        if status.is_success() || status.as_u16() == 404 {
            *self.session.write().await = None;
            Ok(())
        } else {
            let text = resp.text().await.unwrap_or_default();
            Err(RmcpClientError::HttpStatus {
                operation: "close",
                status: status.as_u16(),
                body: text.chars().take(500).collect(),
            })
        }
    }

    /// List the server's tools as typed [`McpToolInfo`] entries.
    ///
    /// # Errors
    ///
    /// Propagates transport/decode/JSON-RPC errors.
    pub async fn list_tools(&self) -> Result<Vec<McpToolInfo>, RmcpClientError> {
        let result = self
            .rpc_request(
                self.next_request_id(),
                METHOD_TOOLS_LIST,
                serde_json::json!({}),
            )
            .await?;
        let tools = result.get("tools").cloned().unwrap_or(Value::Array(vec![]));
        serde_json::from_value(tools).map_err(|e| RmcpClientError::Parse {
            operation: METHOD_TOOLS_LIST,
            field: "tools",
            body: e.to_string(),
        })
    }

    /// List the server's resources as typed [`McpResourceInfo`] entries.
    ///
    /// # Errors
    ///
    /// Propagates transport/decode/JSON-RPC errors.
    pub async fn list_resources(&self) -> Result<Vec<McpResourceInfo>, RmcpClientError> {
        let result = self
            .rpc_request(
                self.next_request_id(),
                METHOD_RESOURCES_LIST,
                serde_json::json!({}),
            )
            .await?;
        let resources = result.get("resources").cloned().unwrap_or(Value::Array(vec![]));
        serde_json::from_value(resources).map_err(|e| RmcpClientError::Parse {
            operation: METHOD_RESOURCES_LIST,
            field: "resources",
            body: e.to_string(),
        })
    }

    /// List the server's prompts as typed [`McpPromptInfo`] entries.
    ///
    /// # Errors
    ///
    /// Propagates transport/decode/JSON-RPC errors.
    pub async fn list_prompts(&self) -> Result<Vec<McpPromptInfo>, RmcpClientError> {
        let result = self
            .rpc_request(
                self.next_request_id(),
                METHOD_PROMPTS_LIST,
                serde_json::json!({}),
            )
            .await?;
        let prompts = result.get("prompts").cloned().unwrap_or(Value::Array(vec![]));
        serde_json::from_value(prompts).map_err(|e| RmcpClientError::Parse {
            operation: METHOD_PROMPTS_LIST,
            field: "prompts",
            body: e.to_string(),
        })
    }

    /// Call a tool and return its typed [`McpToolResult`] WITHOUT raising on
    /// `isError: true` (inspect [`McpToolResult::is_error`] yourself).
    ///
    /// # Errors
    ///
    /// Propagates transport/decode/JSON-RPC errors (but not tool-level
    /// `isError`, which is returned for inspection).
    pub async fn call_tool_raw(
        &self,
        name: &str,
        arguments: Value,
    ) -> Result<McpToolResult, RmcpClientError> {
        let params = serde_json::json!({ "name": name, "arguments": arguments });
        let result = self
            .rpc_request(self.next_request_id(), METHOD_TOOLS_CALL, params)
            .await?;
        serde_json::from_value(result).map_err(|e| RmcpClientError::Parse {
            operation: METHOD_TOOLS_CALL,
            field: "content",
            body: e.to_string(),
        })
    }

    /// Call a tool and raise [`RmcpClientError::ToolError`] when the result
    /// carries `isError: true`.
    ///
    /// # Errors
    ///
    /// Propagates transport/decode/JSON-RPC errors plus tool-level
    /// `isError`.
    pub async fn call_tool(
        &self,
        name: &str,
        arguments: Value,
    ) -> Result<McpToolResult, RmcpClientError> {
        let result = self.call_tool_raw(name, arguments).await?;
        if result.is_error {
            let detail = {
                let joined = result.joined_text();
                if joined.trim().is_empty() {
                    "tool reported isError with no text detail".to_string()
                } else {
                    joined
                }
            };
            return Err(RmcpClientError::ToolError {
                tool: name.to_string(),
                detail,
            });
        }
        Ok(result)
    }

    // -----------------------------------------------------------------
    // Zero-auth trial helpers (NO connect(), NO API key required)
    // -----------------------------------------------------------------

    /// Mint a free zero-auth trial key by calling the `mint_agent_trial_key`
    /// MCP tool, returning the `cvm_trk_*` key parsed from the tool result.
    ///
    /// The key may be delivered as plain text or embedded in JSON under
    /// `api_key` / `key` / `trial_key`; all forms are accepted.
    ///
    /// # Errors
    ///
    /// Propagates transport/decode/JSON-RPC/tool errors, or
    /// [`RmcpClientError::Parse`] when no `cvm_trk_*` string is present.
    pub async fn mint_agent_trial_key(
        &self,
        agent_name: &str,
    ) -> Result<String, RmcpClientError> {
        let args = serde_json::json!({ "agent_name": agent_name });
        let result = self.call_tool(TOOL_MINT_TRIAL_KEY, args).await?;
        Self::extract_trial_key(TOOL_MINT_TRIAL_KEY, &result)
    }

    /// Run the zero-auth `playground_swarm_merge` proof (instant live
    /// microVM swarm merge) and return the raw result JSON.
    ///
    /// # Errors
    ///
    /// Propagates transport/decode/JSON-RPC/tool errors.
    pub async fn playground_swarm_merge(&self) -> Result<Value, RmcpClientError> {
        let result = self.call_tool(TOOL_PLAYGROUND_SWARM_MERGE, serde_json::json!({})).await?;
        let text = result.joined_text();
        if let Ok(value) = serde_json::from_str::<Value>(text.trim()) {
            return Ok(value);
        }
        // Not JSON — hand back the text as a JSON string value.
        Ok(Value::String(text))
    }

    /// Find the first `cvm_trk_*` token in a tool result (plain text or a
    /// JSON field).
    fn extract_trial_key(
        operation: &'static str,
        result: &McpToolResult,
    ) -> Result<String, RmcpClientError> {
        let truncated = |v: &Value| {
            serde_json::to_string(v)
                .map(|s| s.chars().take(500).collect())
                .unwrap_or_else(|_| "<unserializable>".to_string())
        };
        // 1. Scan every text block for a cvm_trk_* token.
        for block in &result.content {
            if let Some(text) = block.text.as_deref() {
                if let Some(found) = find_trial_key_token(text) {
                    return Ok(found);
                }
            }
        }
        // 2. Scan JSON-ish text payloads under known keys.
        for block in &result.content {
            let Some(text) = block.text.as_deref() else {
                continue;
            };
            if let Ok(value) = serde_json::from_str::<Value>(text.trim()) {
                for field in ["api_key", "key", "trial_key", "apiKey"] {
                    if let Some(found) = value
                        .get(field)
                        .and_then(Value::as_str)
                        .and_then(find_trial_key_token)
                    {
                        return Ok(found);
                    }
                }
            }
        }
        Err(RmcpClientError::Parse {
            operation,
            field: "cvm_trk_*",
            body: truncated(&Value::Array(
                result
                    .content
                    .iter()
                    .map(|b| b.text.clone().map(Value::String).unwrap_or(Value::Null))
                    .collect(),
            )),
        })
    }

    // -----------------------------------------------------------------
    // Typed sandbox lifecycle helpers (require a connected session)
    // -----------------------------------------------------------------

    /// Create a sandbox via the `create_sandbox` MCP tool and return its id.
    ///
    /// # Errors
    ///
    /// Propagates errors, or [`RmcpClientError::Parse`] when the result
    /// carries no `vm_id` / `sandbox_id` / `id`.
    pub async fn create_sandbox(
        &self,
        template: &str,
        vcpus: u32,
        memory_mb: u32,
    ) -> Result<String, RmcpClientError> {
        self.ensure_session().await?;
        let args = serde_json::json!({
            "template": template,
            "vcpus": vcpus,
            "memory_mb": memory_mb,
        });
        let result = self.call_tool(TOOL_CREATE_SANDBOX, args).await?;
        Self::extract_id(TOOL_CREATE_SANDBOX, "vm_id", &result)
    }

    /// Run `command` in `sandbox_id` via the `exec_in_sandbox` MCP tool and
    /// return the joined text output.
    ///
    /// # Errors
    ///
    /// Propagates errors (including `isError`).
    pub async fn exec_in_sandbox(
        &self,
        sandbox_id: &str,
        command: &str,
    ) -> Result<String, RmcpClientError> {
        self.ensure_session().await?;
        let args = serde_json::json!({
            "sandbox_id": sandbox_id,
            "command": command,
        });
        let result = self.call_tool(TOOL_EXEC_IN_SANDBOX, args).await?;
        Ok(result.joined_text())
    }

    /// Checkpoint `sandbox_id` via `checkpoint_sandbox` and return the
    /// checkpoint id.
    ///
    /// # Errors
    ///
    /// Propagates errors, or [`RmcpClientError::Parse`] when no
    /// `checkpoint_id` / `ckpt_id` is present.
    pub async fn checkpoint_sandbox(&self, sandbox_id: &str) -> Result<String, RmcpClientError> {
        self.ensure_session().await?;
        let args = serde_json::json!({ "sandbox_id": sandbox_id });
        let result = self.call_tool(TOOL_CHECKPOINT_SANDBOX, args).await?;
        Self::extract_id(TOOL_CHECKPOINT_SANDBOX, "checkpoint_id", &result)
    }

    /// Fork a new sandbox from `checkpoint_id` via `fork_sandbox` and return
    /// the new sandbox id.
    ///
    /// # Errors
    ///
    /// Propagates errors, or [`RmcpClientError::Parse`] when no new
    /// `sandbox_id` / `vm_id` is present.
    pub async fn fork_sandbox(&self, checkpoint_id: &str) -> Result<String, RmcpClientError> {
        self.ensure_session().await?;
        let args = serde_json::json!({ "checkpoint_id": checkpoint_id });
        let result = self.call_tool(TOOL_FORK_SANDBOX, args).await?;
        Self::extract_id(TOOL_FORK_SANDBOX, "sandbox_id", &result)
    }

    /// Hibernate `sandbox_id` via `sleep_sandbox` (`$0/hr` idle billing).
    ///
    /// # Errors
    ///
    /// Propagates transport/decode/JSON-RPC/tool errors.
    pub async fn sleep_sandbox(&self, sandbox_id: &str) -> Result<(), RmcpClientError> {
        self.ensure_session().await?;
        let args = serde_json::json!({ "sandbox_id": sandbox_id });
        self.call_tool(TOOL_SLEEP_SANDBOX, args).await?;
        Ok(())
    }

    /// Wake hibernated `sandbox_id` via `wake_sandbox`.
    ///
    /// # Errors
    ///
    /// Propagates transport/decode/JSON-RPC/tool errors.
    pub async fn wake_sandbox(&self, sandbox_id: &str) -> Result<(), RmcpClientError> {
        self.ensure_session().await?;
        let args = serde_json::json!({ "sandbox_id": sandbox_id });
        self.call_tool(TOOL_WAKE_SANDBOX, args).await?;
        Ok(())
    }

    /// Destroy `sandbox_id` via `delete_sandbox`. `404`-style "already gone"
    /// outcomes are surfaced by the tool as `isError`; the caller can match
    /// on [`RmcpClientError::ToolError`] if it wants idempotent semantics.
    ///
    /// # Errors
    ///
    /// Propagates transport/decode/JSON-RPC/tool errors.
    pub async fn delete_sandbox(&self, sandbox_id: &str) -> Result<(), RmcpClientError> {
        self.ensure_session().await?;
        let args = serde_json::json!({ "sandbox_id": sandbox_id });
        self.call_tool(TOOL_DELETE_SANDBOX, args).await?;
        Ok(())
    }

    /// Raise [`RmcpClientError::NotConnected`] unless `connect()` has
    /// succeeded (a session id is present).
    async fn ensure_session(&self) -> Result<(), RmcpClientError> {
        if self.session.read().await.is_some() {
            Ok(())
        } else {
            Err(RmcpClientError::NotConnected)
        }
    }

    /// Pull an id string out of a tool result: first from a JSON text
    /// payload under `primary` then any of the fallbacks, then from a
    /// bare-text body.
    fn extract_id(
        operation: &'static str,
        primary: &'static str,
        result: &McpToolResult,
    ) -> Result<String, RmcpClientError> {
        const FALLBACKS: [&str; 4] = ["sandbox_id", "vm_id", "id", "ckpt_id"];
        let candidates: [&str; 5] = [primary, FALLBACKS[0], FALLBACKS[1], FALLBACKS[2], FALLBACKS[3]];
        for block in &result.content {
            let Some(text) = block.text.as_deref() else {
                continue;
            };
            if let Ok(value) = serde_json::from_str::<Value>(text.trim()) {
                for field in candidates {
                    if let Some(s) = value.get(field).and_then(Value::as_str) {
                        if !s.is_empty() {
                            return Ok(s.to_string());
                        }
                    }
                }
            } else {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    return Ok(trimmed.to_string());
                }
            }
        }
        Err(RmcpClientError::Parse {
            operation,
            field: primary,
            body: result.joined_text().chars().take(500).collect(),
        })
    }
}

/// Find the first whitespace/comma-delimited `cvm_trk_*` token in `text`.
fn find_trial_key_token(text: &str) -> Option<String> {
    text.split(|c: char| c.is_whitespace() || c == ',' || c == '"' || c == '\'')
        .find(|token| token.starts_with("cvm_trk_"))
        .map(str::to_string)
}

// =====================================================================
// rmcp snippet generator
// =====================================================================

/// Return a ready-to-paste snippet configuring `rmcp`'s
/// [`StreamableHttpClientTransportConfig`](https://docs.rs/rmcp) for the
/// ChronoVM MCP endpoint — for projects that depend on `rmcp` directly.
///
/// When `api_key` is `Some`, the snippet installs the Bearer token via an
/// `Authorization` header injection; in zero-auth mode no header is added.
#[must_use]
pub fn rmcp_transport_snippet(api_key: Option<&str>) -> String {
    let auth_lines = match api_key {
        Some(key) => format!(
            r#"        .bearer_token("{key}")
"#
        ),
        None => String::new(),
    };
    format!(
        r#"use rmcp::transport::StreamableHttpClientTransportConfig;

// ChronoVM live MCP server: 16 tools / 7 prompts / 39 resources.
let config = StreamableHttpClientTransportConfig::with_uri("https://chronovm.com/mcp");{auth_lines}
let transport = config.build().expect("valid ChronoVM MCP transport");
let service = rmcp::Service::new(transport);
let client = service.connect().await.expect("chronovm mcp handshake");
"#
    )
}

// =====================================================================
// Drop: best-effort session teardown
// =====================================================================

impl Drop for RmcpChronoVMClient {
    fn drop(&mut self) {
        // Best-effort async DELETE /mcp on drop: spawn onto the runtime if
        // one is active (fire-and-forget; a leaked session expires server-side).
        if tokio::runtime::Handle::try_current().is_ok() {
            let client = self.client.clone();
            let url = self.cfg.mcp_url.clone();
            let api_key = self.cfg.api_key.clone();
            let session = self.session.clone();
            tokio::spawn(async move {
                let sid = session.write().await.take();
                let Some(sid) = sid else { return };
                let mut req = client.delete(&url);
                if let Some(key) = api_key.as_deref() {
                    req = req.bearer_auth(key);
                }
                let _ = req.header("MCP-Session-Id", sid).send().await;
            });
        }
    }
}

// =====================================================================
// Tests (local mock TCP/HTTP server — no live API, no external deps)
// =====================================================================

#[cfg(test)]
mod tests;