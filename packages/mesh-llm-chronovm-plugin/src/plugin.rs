//! Mesh-LLM plugin surface: [`PluginMetadata`], declarative [`OperationSpec`],
//! structured [`ToolCallRequest`] / [`ToolCallResult`], and the dispatcher
//! [`MeshLlmChronoVmPlugin`].
//!
//! Modeled directly on `Mesh-LLM/mesh-llm`'s `mesh-llm-plugin` architecture,
//! with `OperationSpec.input_schema` as JSON Schema Draft-07 objects
//! compatible with Mesh-LLM's `list_tools` / MCP projection.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::client::ChronoVmClient;
use crate::error::{ChronoVmError, Result};

// =====================================================================
// Plugin metadata & operation specs
// =====================================================================

/// Plugin metadata advertised to the Mesh-LLM host (`list_tools` / MCP
/// `initialize` projection).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginMetadata {
    /// Plugin name, e.g. `"chronovm-sandbox"`.
    pub name: String,
    /// Semver version string.
    pub version: String,
    /// Human-readable description.
    pub description: String,
    /// Advertised capability tags.
    pub capabilities: Vec<String>,
}

impl PluginMetadata {
    /// The canonical ChronoVM sandbox plugin metadata.
    #[must_use]
    pub fn chronovm_sandbox() -> Self {
        Self {
            name: "chronovm-sandbox".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            description: "ChronoVM bare-metal KVM microVM sandbox operations \
                (create/exec/file I/O/checkpoint/fork/sleep/wake/destroy) for \
                the Mesh-LLM plugin runtime."
                .to_string(),
            capabilities: vec![
                "sandbox.create".to_string(),
                "sandbox.exec".to_string(),
                "sandbox.file.write".to_string(),
                "sandbox.file.read".to_string(),
                "sandbox.checkpoint".to_string(),
                "sandbox.fork".to_string(),
                "sandbox.sleep".to_string(),
                "sandbox.wake".to_string(),
                "sandbox.destroy".to_string(),
            ],
        }
    }
}

/// A declarative operation definition (JSON Schema Draft-07 input object),
/// projected to Mesh-LLM `list_tools` / MCP `tools/list`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OperationSpec {
    /// Operation name, e.g. `"chronovm_create_sandbox"`.
    pub name: String,
    /// Human-readable description.
    pub description: String,
    /// JSON Schema (Draft-07) describing the `arguments` object.
    pub input_schema: Value,
}

// =====================================================================
// Structured tool-call types (MCP & HTTP host-side projections)
// =====================================================================

/// One content block in a [`ToolCallResult`], mirroring MCP's content model.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolContent {
    /// A plain-text content block.
    Text {
        /// The text payload.
        text: String,
    },
}

/// Structured MCP-style tool-call request.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCallRequest {
    /// Operation name to dispatch.
    pub name: String,
    /// JSON arguments object.
    pub arguments: Value,
}

/// Structured MCP-style tool-call result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCallResult {
    /// Content blocks (text projections of the structured result).
    pub content: Vec<ToolContent>,
    /// Structured JSON payload (the host-side projection of the API result).
    pub structured_content: Option<Value>,
    /// Whether the call failed (validation or API error) — serialized as
    /// `isError` for the MCP host projection, accepting `is_error` as an
    /// alias.
    #[serde(rename = "isError", alias = "is_error", default)]
    pub is_error: bool,
}

impl ToolCallResult {
    /// Build a successful text result.
    fn ok_text(text: impl Into<String>, structured: Value) -> Self {
        Self {
            content: vec![ToolContent::Text { text: text.into() }],
            structured_content: Some(structured),
            is_error: false,
        }
    }

    /// Build an error result (never panics; carries the message in both the
    /// text and structured payloads).
    fn err(msg: impl std::fmt::Display) -> Self {
        Self {
            content: vec![ToolContent::Text {
                text: msg.to_string(),
            }],
            structured_content: Some(json!({ "error": msg.to_string() })),
            is_error: true,
        }
    }

    /// Concatenate all text content blocks.
    #[must_use]
    pub fn text(&self) -> String {
        self.content
            .iter()
            .map(|c| match c {
                ToolContent::Text { text } => text.clone(),
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

// =====================================================================
// The plugin dispatcher
// =====================================================================

/// The ChronoVM-backed Mesh-LLM plugin. Owns a [`ChronoVmClient`] and exposes
/// 9 typed sandbox operations via declarative [`OperationSpec`]s.
#[derive(Debug, Clone)]
pub struct MeshLlmChronoVmPlugin {
    client: ChronoVmClient,
    metadata: PluginMetadata,
}

impl MeshLlmChronoVmPlugin {
    /// Build the plugin around a custom client (e.g. one pointed at a local
    /// mock server in tests).
    #[must_use]
    pub fn with_client(client: ChronoVmClient) -> Self {
        Self {
            client,
            metadata: PluginMetadata::chronovm_sandbox(),
        }
    }

    /// Build the plugin from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmClient::from_env`].
    pub fn from_env() -> Result<Self> {
        Ok(Self::with_client(ChronoVmClient::from_env()?))
    }

    /// Build the plugin from a base URL with an optional API key.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmClient::new`].
    pub fn new(base_url: impl Into<String>, api_key: Option<String>) -> Result<Self> {
        Ok(Self::with_client(ChronoVmClient::new(crate::client::ChronoVmClientConfig {
            base_url: base_url.into(),
            api_key,
        })?))
    }

    /// The plugin's advertised metadata.
    #[must_use]
    pub fn metadata(&self) -> &PluginMetadata {
        &self.metadata
    }

    /// The 9 declarative operation specs (JSON Schema Draft-07 input
    /// objects), for Mesh-LLM `list_tools` / MCP `tools/list`.
    #[must_use]
    pub fn list_operations(&self) -> Vec<OperationSpec> {
        vec![
            OperationSpec {
                name: "chronovm_create_sandbox".to_string(),
                description: "Create a ChronoVM bare-metal KVM microVM sandbox \
                    from a template."
                    .to_string(),
                input_schema: json!({
                    "$schema": "http://json-schema.org/draft-07/schema#",
                    "type": "object",
                    "properties": {
                        "template": { "type": "string", "description": "Sandbox template id, e.g. 'coding-agent'." },
                        "vcpus": { "type": "integer", "minimum": 1, "default": 4, "description": "vCPU count." },
                        "mem_mib": { "type": "integer", "minimum": 128, "default": 4096, "description": "Memory in MiB." }
                    },
                    "required": ["template"],
                    "additionalProperties": false
                }),
            },
            OperationSpec {
                name: "chronovm_exec".to_string(),
                description: "Run a shell command inside a sandbox microVM."
                    .to_string(),
                input_schema: json!({
                    "$schema": "http://json-schema.org/draft-07/schema#",
                    "type": "object",
                    "properties": {
                        "sandbox_id": { "type": "string", "description": "Sandbox id." },
                        "command": { "type": "string", "description": "Shell command." },
                        "cwd": { "type": "string", "description": "Optional working directory." },
                        "env": { "type": "object", "additionalProperties": { "type": "string" }, "description": "Optional env vars." }
                    },
                    "required": ["sandbox_id", "command"],
                    "additionalProperties": false
                }),
            },
            OperationSpec {
                name: "chronovm_write_file".to_string(),
                description: "Write plain UTF-8 content to a file inside a \
                    sandbox (lossless base64 round-trip on the wire)."
                    .to_string(),
                input_schema: json!({
                    "$schema": "http://json-schema.org/draft-07/schema#",
                    "type": "object",
                    "properties": {
                        "sandbox_id": { "type": "string" },
                        "path": { "type": "string" },
                        "content": { "type": "string", "description": "Plain UTF-8 file content." }
                    },
                    "required": ["sandbox_id", "path", "content"],
                    "additionalProperties": false
                }),
            },
            OperationSpec {
                name: "chronovm_read_file".to_string(),
                description: "Read a file from a sandbox as plain UTF-8 \
                    (base64-decoded from the wire)."
                    .to_string(),
                input_schema: json!({
                    "$schema": "http://json-schema.org/draft-07/schema#",
                    "type": "object",
                    "properties": {
                        "sandbox_id": { "type": "string" },
                        "path": { "type": "string" }
                    },
                    "required": ["sandbox_id", "path"],
                    "additionalProperties": false
                }),
            },
            OperationSpec {
                name: "chronovm_checkpoint".to_string(),
                description: "Capture a Merkle copy-on-write checkpoint of a \
                    sandbox microVM."
                    .to_string(),
                input_schema: json!({
                    "$schema": "http://json-schema.org/draft-07/schema#",
                    "type": "object",
                    "properties": {
                        "sandbox_id": { "type": "string" }
                    },
                    "required": ["sandbox_id"],
                    "additionalProperties": false
                }),
            },
            OperationSpec {
                name: "chronovm_fork".to_string(),
                description: "Fork a checkpoint into a fresh microVM."
                    .to_string(),
                input_schema: json!({
                    "$schema": "http://json-schema.org/draft-07/schema#",
                    "type": "object",
                    "properties": {
                        "checkpoint_id": { "type": "string" },
                        "vcpus": { "type": "integer", "minimum": 1 },
                        "mem_mib": { "type": "integer", "minimum": 128 }
                    },
                    "required": ["checkpoint_id"],
                    "additionalProperties": false
                }),
            },
            OperationSpec {
                name: "chronovm_sleep".to_string(),
                description: "Hibernate a sandbox ($0/hr idle)."
                    .to_string(),
                input_schema: json!({
                    "$schema": "http://json-schema.org/draft-07/schema#",
                    "type": "object",
                    "properties": {
                        "sandbox_id": { "type": "string" }
                    },
                    "required": ["sandbox_id"],
                    "additionalProperties": false
                }),
            },
            OperationSpec {
                name: "chronovm_wake".to_string(),
                description: "Resume a hibernated sandbox."
                    .to_string(),
                input_schema: json!({
                    "$schema": "http://json-schema.org/draft-07/schema#",
                    "type": "object",
                    "properties": {
                        "sandbox_id": { "type": "string" }
                    },
                    "required": ["sandbox_id"],
                    "additionalProperties": false
                }),
            },
            OperationSpec {
                name: "chronovm_destroy".to_string(),
                description: "Destroy a sandbox microVM (idempotent on 404)."
                    .to_string(),
                input_schema: json!({
                    "$schema": "http://json-schema.org/draft-07/schema#",
                    "type": "object",
                    "properties": {
                        "sandbox_id": { "type": "string" }
                    },
                    "required": ["sandbox_id"],
                    "additionalProperties": false
                }),
            },
        ]
    }

    /// `GET /edge/health`.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmClient::health`].
    pub async fn health(&self) -> Result<Value> {
        self.client.health().await
    }

    /// Dispatch a structured [`ToolCallRequest`] to the ChronoVM Edge client.
    ///
    /// Validates arguments cleanly and returns structured JSON + text
    /// content; sets `is_error: true` on validation or API errors without
    /// panicking.
    pub async fn call_operation(&self, req: ToolCallRequest) -> ToolCallResult {
        match self.dispatch(&req).await {
            Ok(result) => result,
            Err(e) => ToolCallResult::err(e),
        }
    }

    async fn dispatch(&self, req: &ToolCallRequest) -> Result<ToolCallResult> {
        let args = &req.arguments;
        match req.name.as_str() {
            "chronovm_create_sandbox" => {
                let template = req_str(args, "template")?;
                let vcpus = opt_u32(args, "vcpus")?.unwrap_or(crate::client::DEFAULT_VCPUS);
                let mem_mib = opt_u32(args, "mem_mib")?.unwrap_or(crate::client::DEFAULT_MEM_MIB);
                let resp = self
                    .client
                    .create_sandbox(&template, vcpus, mem_mib)
                    .await?;
                let id = resp.sandbox_id()?;
                Ok(ToolCallResult::ok_text(
                    format!("sandbox {id} created"),
                    json!({ "sandbox_id": id }),
                ))
            }
            "chronovm_exec" => {
                let sandbox_id = req_str(args, "sandbox_id")?;
                let command = req_str(args, "command")?;
                let cwd = args.get("cwd").and_then(Value::as_str).map(str::to_string);
                let env = args.get("env").and_then(Value::as_object).cloned();
                let out = self
                    .client
                    .exec(&sandbox_id, &command, cwd.as_deref(), env.as_ref())
                    .await?;
                Ok(ToolCallResult::ok_text(
                    out.stdout.clone(),
                    json!({
                        "stdout": out.stdout,
                        "stderr": out.stderr,
                        "exit_code": out.exit_code
                    }),
                ))
            }
            "chronovm_write_file" => {
                let sandbox_id = req_str(args, "sandbox_id")?;
                let path = req_str(args, "path")?;
                let content = req_str(args, "content")?;
                self.client.write_file(&sandbox_id, &path, &content).await?;
                Ok(ToolCallResult::ok_text(
                    format!("wrote {} bytes to {path}", content.len()),
                    json!({ "sandbox_id": sandbox_id, "path": path, "bytes": content.len() }),
                ))
            }
            "chronovm_read_file" => {
                let sandbox_id = req_str(args, "sandbox_id")?;
                let path = req_str(args, "path")?;
                let content = self.client.read_file(&sandbox_id, &path).await?;
                Ok(ToolCallResult::ok_text(
                    content.clone(),
                    json!({ "sandbox_id": sandbox_id, "path": path, "content": content }),
                ))
            }
            "chronovm_checkpoint" => {
                let sandbox_id = req_str(args, "sandbox_id")?;
                let ckpt = self.client.checkpoint(&sandbox_id).await?;
                Ok(ToolCallResult::ok_text(
                    format!("checkpoint {ckpt} captured"),
                    json!({ "checkpoint_id": ckpt }),
                ))
            }
            "chronovm_fork" => {
                let checkpoint_id = req_str(args, "checkpoint_id")?;
                let vcpus = opt_u32(args, "vcpus")?;
                let mem_mib = opt_u32(args, "mem_mib")?;
                let resp = self
                    .client
                    .fork(&checkpoint_id, vcpus, mem_mib)
                    .await?;
                let id = resp.sandbox_id()?;
                Ok(ToolCallResult::ok_text(
                    format!("forked sandbox {id} from {checkpoint_id}"),
                    json!({ "sandbox_id": id, "checkpoint_id": checkpoint_id }),
                ))
            }
            "chronovm_sleep" => {
                let sandbox_id = req_str(args, "sandbox_id")?;
                self.client.sleep(&sandbox_id).await?;
                Ok(ToolCallResult::ok_text(
                    format!("sandbox {sandbox_id} asleep ($0/hr)"),
                    json!({ "sandbox_id": sandbox_id, "state": "sleeping" }),
                ))
            }
            "chronovm_wake" => {
                let sandbox_id = req_str(args, "sandbox_id")?;
                self.client.wake(&sandbox_id).await?;
                Ok(ToolCallResult::ok_text(
                    format!("sandbox {sandbox_id} awake"),
                    json!({ "sandbox_id": sandbox_id, "state": "running" }),
                ))
            }
            "chronovm_destroy" => {
                let sandbox_id = req_str(args, "sandbox_id")?;
                let destroyed = self.client.destroy(&sandbox_id).await?;
                Ok(ToolCallResult::ok_text(
                    if destroyed {
                        format!("sandbox {sandbox_id} destroyed")
                    } else {
                        format!("sandbox {sandbox_id} already gone (404 idempotent)")
                    },
                    json!({ "sandbox_id": sandbox_id, "destroyed": destroyed }),
                ))
            }
            other => Err(ChronoVmError::UnknownOperation(other.to_string())),
        }
    }
}

// =====================================================================
// Argument-validation helpers
// =====================================================================

/// Require a non-empty string argument.
fn req_str(args: &Value, name: &str) -> Result<String> {
    match args.get(name) {
        None | Some(Value::Null) => Err(ChronoVmError::missing_arg(name)),
        Some(Value::String(s)) if s.is_empty() => {
            Err(ChronoVmError::invalid_arg(name, "must be non-empty"))
        }
        Some(Value::String(s)) => Ok(s.clone()),
        Some(other) => Err(ChronoVmError::invalid_arg(
            name,
            format!("expected string, got {}", value_kind(other)),
        )),
    }
}

/// Optionally read a positive u32 argument.
fn opt_u32(args: &Value, name: &str) -> Result<Option<u32>> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .filter(|v| *v > 0)
            .map(Some)
            .ok_or_else(|| {
                ChronoVmError::invalid_arg(name, "must be a positive integer")
            }),
        Some(other) => Err(ChronoVmError::invalid_arg(
            name,
            format!("expected integer, got {}", value_kind(other)),
        )),
    }
}

/// A short human-readable name for a JSON value's kind (for error messages).
fn value_kind(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}