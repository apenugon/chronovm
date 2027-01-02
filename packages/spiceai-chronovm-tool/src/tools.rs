//! The nine ChronoVM [`SpiceModelTool`] implementations exposed by
//! [`crate::catalog::ChronoVmToolCatalog`]:
//!
//! 1. `chronovm_create_sandbox` — provision a microVM under a name
//! 2. `chronovm_exec`          — run a shell command
//! 3. `chronovm_write_file`    — write a file (base64 round-trip)
//! 4. `chronovm_read_file`     — read a file (base64 round-trip)
//! 5. `chronovm_checkpoint`    — Merkle CoW snapshot
//! 6. `chronovm_fork`          — new VM from a checkpoint
//! 7. `chronovm_sleep`         — hibernate at `$0/hr`
//! 8. `chronovm_wake`          — resume a hibernated VM
//! 9. `chronovm_destroy`       — destroy a VM (idempotent 404)
//!
//! Every tool holds an `Arc<ChronoVmEngine>` so they share the HTTP client and
//! the sandbox registry, and every tool's `run` accepts the model-supplied raw
//! JSON `args` string.

use std::borrow::Cow;
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::Value;

use crate::client::decode_base64_lenient;
use crate::contract::{SpiceModelTool, ToolAccess};
use crate::engine::ChronoVmEngine;
use crate::error::Error;

/// Type alias for the boxed error the `SpiceModelTool::run` signature demands.
pub type ToolResult = Result<Value, Box<dyn std::error::Error + Send + Sync>>;

/// Parse a raw JSON `args` string into a JSON object, defaulting to `{}` when
/// the string is empty.
///
/// # Errors
///
/// Returns [`Error::Invalid`] when `args` is not valid JSON or not an object.
pub(crate) fn parse_args(args: &str) -> Result<Value, Error> {
    if args.trim().is_empty() {
        return Ok(Value::Object(serde_json::Map::new()));
    }
    let value: Value = serde_json::from_str(args)
        .map_err(|e| Error::Invalid(format!("arguments must be valid JSON: {e}")))?;
    if !value.is_object() {
        return Err(Error::Invalid("arguments must be a JSON object".to_string()));
    }
    Ok(value)
}

/// Read a required non-empty string field from a JSON object.
///
/// # Errors
///
/// Returns [`Error::Invalid`] when the field is missing, not a string, or
/// blank.
pub(crate) fn require_str(obj: &Value, field: &str) -> Result<String, Error> {
    obj.get(field)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .ok_or_else(|| Error::Invalid(format!("missing required string field: {field}")))
}

/// Read an optional string field (returns `None` when missing/blank).
pub(crate) fn opt_str(obj: &Value, field: &str) -> Option<String> {
    obj.get(field)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

/// Read an optional positive integer field (u64).
pub(crate) fn opt_u64(obj: &Value, field: &str) -> Option<u64> {
    obj.get(field).and_then(Value::as_u64).filter(|&v| v > 0)
}

/// Read an optional u32 field with a default.
pub(crate) fn opt_u32(obj: &Value, field: &str, default: u32) -> u32 {
    obj.get(field)
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(default)
}

/// Build a JSON result object from a [`crate::client::ExecOutcome`].
fn exec_result_json(
    sandbox_id: &str,
    out: &crate::client::ExecOutcome,
) -> Value {
    serde_json::json!({
        "sandbox_id": sandbox_id,
        "stdout": out.stdout,
        "stderr": out.stderr,
        "exit_code": out.exit_code,
        "success": out.is_success(),
    })
}

// ---- 1. chronovm_create_sandbox ----

/// Tool: provision a new ChronoVM microVM under a caller-chosen name.
#[derive(Debug)]
pub struct CreateSandboxTool {
    engine: Arc<ChronoVmEngine>,
}

impl CreateSandboxTool {
    /// Build the tool from a shared engine.
    #[must_use]
    pub fn new(engine: Arc<ChronoVmEngine>) -> Self {
        Self { engine }
    }
}

#[async_trait]
impl SpiceModelTool for CreateSandboxTool {
    fn name(&self) -> Cow<'_, str> {
        Cow::Borrowed("chronovm_create_sandbox")
    }

    fn description(&self) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(
            "Provision a new ChronoVM bare-metal AMD Zen 5 Linux KVM microVM. \
             Args: { name (required), template?, vcpus?, mem_mib?, provision? }. \
             Returns { name, sandbox_id }.",
        ))
    }

    fn parameters(&self) -> Option<Value> {
        Some(serde_json::json!({
            "type": "object",
            "properties": {
                "name": { "type": "string", "description": "Caller-chosen name to register the VM under" },
                "template": { "type": "string", "description": "Sandbox template id (default: coding-agent)" },
                "vcpus": { "type": "integer", "description": "vCPU count (default: 2)" },
                "mem_mib": { "type": "integer", "description": "Memory in MiB (default: 2048)" },
                "provision": { "type": "boolean", "description": "Create + verify the workspace dir (default: true)" }
            },
            "required": ["name"]
        }))
    }

    fn access(&self) -> ToolAccess {
        ToolAccess::ReadWrite
    }

    async fn run(&self, args: &str) -> ToolResult {
        let obj = parse_args(args)?;
        let name = require_str(&obj, "name")?;
        let template = opt_str(&obj, "template")
            .unwrap_or_else(|| self.engine.config().template.clone());
        let vcpus = opt_u32(&obj, "vcpus", self.engine.config().vcpus);
        let mem_mib = opt_u32(&obj, "mem_mib", self.engine.config().mem_mib);
        let provision = obj
            .get("provision")
            .and_then(Value::as_bool)
            .unwrap_or(true);

        let sandbox_id = self
            .engine
            .create_registered_sandbox(&name, &template, vcpus, mem_mib, provision)
            .await?;

        Ok(serde_json::json!({
            "name": name,
            "sandbox_id": sandbox_id,
            "template": template,
            "vcpus": vcpus,
            "mem_mib": mem_mib,
            "provisioned": provision,
        }))
    }
}

// ---- 2. chronovm_exec ----

/// Tool: run a shell command on a sandbox.
#[derive(Debug)]
pub struct ExecTool {
    engine: Arc<ChronoVmEngine>,
}

impl ExecTool {
    /// Build the tool from a shared engine.
    #[must_use]
    pub fn new(engine: Arc<ChronoVmEngine>) -> Self {
        Self { engine }
    }
}

#[async_trait]
impl SpiceModelTool for ExecTool {
    fn name(&self) -> Cow<'_, str> {
        Cow::Borrowed("chronovm_exec")
    }

    fn description(&self) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(
            "Run a POSIX shell command on a ChronoVM microVM. \
             Args: { sandbox (required: name or sbx id), command (required), cwd?, timeout_secs? }. \
             Returns { sandbox_id, stdout, stderr, exit_code, success }.",
        ))
    }

    fn parameters(&self) -> Option<Value> {
        Some(serde_json::json!({
            "type": "object",
            "properties": {
                "sandbox": { "type": "string", "description": "Registered name or raw sandbox id" },
                "command": { "type": "string", "description": "Shell command to run" },
                "cwd": { "type": "string", "description": "Working directory (optional)" },
                "timeout_secs": { "type": "integer", "description": "Wall-clock timeout in seconds (optional)" }
            },
            "required": ["sandbox", "command"]
        }))
    }

    fn access(&self) -> ToolAccess {
        ToolAccess::ReadWrite
    }

    async fn run(&self, args: &str) -> ToolResult {
        let obj = parse_args(args)?;
        let sandbox = require_str(&obj, "sandbox")?;
        let command = require_str(&obj, "command")?;
        let cwd = opt_str(&obj, "cwd");
        let timeout_secs = opt_u64(&obj, "timeout_secs");

        let sandbox_id = self.engine.resolve_sandbox_id_pub(&sandbox).await;
        let out = self
            .engine
            .exec_in(&sandbox_id, &command, cwd.as_deref(), timeout_secs)
            .await?;

        Ok(exec_result_json(&sandbox_id, &out))
    }
}

// ---- 3. chronovm_write_file ----

/// Tool: write a file into a sandbox via a base64 round-trip.
#[derive(Debug)]
pub struct WriteFileTool {
    engine: Arc<ChronoVmEngine>,
}

impl WriteFileTool {
    /// Build the tool from a shared engine.
    #[must_use]
    pub fn new(engine: Arc<ChronoVmEngine>) -> Self {
        Self { engine }
    }
}

#[async_trait]
impl SpiceModelTool for WriteFileTool {
    fn name(&self) -> Cow<'_, str> {
        Cow::Borrowed("chronovm_write_file")
    }

    fn description(&self) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(
            "Write a file into a ChronoVM microVM (parent dirs auto-created). \
             Args: { sandbox (required), path (required), content (required: raw text or {\"base64\": ...}), timeout_secs? }. \
             Returns { sandbox_id, path, bytes_written }.",
        ))
    }

    fn parameters(&self) -> Option<Value> {
        Some(serde_json::json!({
            "type": "object",
            "properties": {
                "sandbox": { "type": "string" },
                "path": { "type": "string" },
                "content": { "description": "Raw string content, or {\"base64\": \"...\"} for binary" },
                "timeout_secs": { "type": "integer" }
            },
            "required": ["sandbox", "path", "content"]
        }))
    }

    fn access(&self) -> ToolAccess {
        ToolAccess::ReadWrite
    }

    async fn run(&self, args: &str) -> ToolResult {
        let obj = parse_args(args)?;
        let sandbox = require_str(&obj, "sandbox")?;
        let path = require_str(&obj, "path")?;
        let timeout_secs = opt_u64(&obj, "timeout_secs");

        let bytes = content_to_bytes(obj.get("content"))?;
        let sandbox_id = self.engine.resolve_sandbox_id_pub(&sandbox).await;
        self.engine
            .write_file_bytes_pub(&sandbox_id, &path, &bytes, timeout_secs)
            .await?;

        Ok(serde_json::json!({
            "sandbox_id": sandbox_id,
            "path": path,
            "bytes_written": bytes.len(),
        }))
    }
}

/// Coerce a JSON `content` field into bytes: either a raw string, or an object
/// `{"base64": "..."}`.
///
/// # Errors
///
/// Returns [`Error::Invalid`] when the field is missing or the base64 is
/// malformed.
fn content_to_bytes(content: Option<&Value>) -> Result<Vec<u8>, Error> {
    match content {
        None => Err(Error::Invalid("missing required field: content".to_string())),
        Some(Value::String(s)) => Ok(s.as_bytes().to_vec()),
        Some(Value::Object(map)) => {
            if let Some(b64) = map.get("base64").and_then(Value::as_str) {
                decode_base64_lenient(b64)
                    .ok_or_else(|| Error::Invalid("content.base64 was not valid base64".to_string()))
            } else {
                Err(Error::Invalid(
                    "content object must have a string \"base64\" field".to_string(),
                ))
            }
        }
        Some(other) => Err(Error::Invalid(format!(
            "content must be a string or {{\"base64\": ...}}, got {other}"
        ))),
    }
}

// ---- 4. chronovm_read_file ----

/// Tool: read a file from a sandbox via a base64 round-trip.
#[derive(Debug)]
pub struct ReadFileTool {
    engine: Arc<ChronoVmEngine>,
}

impl ReadFileTool {
    /// Build the tool from a shared engine.
    #[must_use]
    pub fn new(engine: Arc<ChronoVmEngine>) -> Self {
        Self { engine }
    }
}

#[async_trait]
impl SpiceModelTool for ReadFileTool {
    fn name(&self) -> Cow<'_, str> {
        Cow::Borrowed("chronovm_read_file")
    }

    fn description(&self) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(
            "Read a file from a ChronoVM microVM. \
             Args: { sandbox (required), path (required), timeout_secs? }. \
             Returns { sandbox_id, path, bytes, base64, text }.",
        ))
    }

    fn parameters(&self) -> Option<Value> {
        Some(serde_json::json!({
            "type": "object",
            "properties": {
                "sandbox": { "type": "string" },
                "path": { "type": "string" },
                "timeout_secs": { "type": "integer" }
            },
            "required": ["sandbox", "path"]
        }))
    }

    fn access(&self) -> ToolAccess {
        ToolAccess::ReadOnly
    }

    async fn run(&self, args: &str) -> ToolResult {
        let obj = parse_args(args)?;
        let sandbox = require_str(&obj, "sandbox")?;
        let path = require_str(&obj, "path")?;
        let timeout_secs = opt_u64(&obj, "timeout_secs");

        let sandbox_id = self.engine.resolve_sandbox_id_pub(&sandbox).await;
        let bytes = self
            .engine
            .read_file_bytes_pub(&sandbox_id, &path, timeout_secs)
            .await?;

        Ok(serde_json::json!({
            "sandbox_id": sandbox_id,
            "path": path,
            "bytes": bytes.len(),
            "base64": crate::client::encode_base64(&bytes),
            "text": String::from_utf8_lossy(&bytes),
        }))
    }
}

// ---- 5. chronovm_checkpoint ----

/// Tool: take a Merkle CoW checkpoint of a sandbox.
#[derive(Debug)]
pub struct CheckpointTool {
    engine: Arc<ChronoVmEngine>,
}

impl CheckpointTool {
    /// Build the tool from a shared engine.
    #[must_use]
    pub fn new(engine: Arc<ChronoVmEngine>) -> Self {
        Self { engine }
    }
}

#[async_trait]
impl SpiceModelTool for CheckpointTool {
    fn name(&self) -> Cow<'_, str> {
        Cow::Borrowed("chronovm_checkpoint")
    }

    fn description(&self) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(
            "Take a Merkle CoW checkpoint (snapshot) of a ChronoVM microVM. \
             Args: { sandbox (required) }. Returns { sandbox_id, checkpoint_id }.",
        ))
    }

    fn parameters(&self) -> Option<Value> {
        Some(serde_json::json!({
            "type": "object",
            "properties": {
                "sandbox": { "type": "string" }
            },
            "required": ["sandbox"]
        }))
    }

    fn access(&self) -> ToolAccess {
        ToolAccess::ReadOnly
    }

    async fn run(&self, args: &str) -> ToolResult {
        let obj = parse_args(args)?;
        let sandbox = require_str(&obj, "sandbox")?;
        let sandbox_id = self.engine.resolve_sandbox_id_pub(&sandbox).await;
        let checkpoint_id = self.engine.checkpoint_sandbox(&sandbox_id).await?;
        Ok(serde_json::json!({
            "sandbox_id": sandbox_id,
            "checkpoint_id": checkpoint_id,
        }))
    }
}

// ---- 6. chronovm_fork ----

/// Tool: create a new VM from a checkpoint.
#[derive(Debug)]
pub struct ForkTool {
    engine: Arc<ChronoVmEngine>,
}

impl ForkTool {
    /// Build the tool from a shared engine.
    #[must_use]
    pub fn new(engine: Arc<ChronoVmEngine>) -> Self {
        Self { engine }
    }
}

#[async_trait]
impl SpiceModelTool for ForkTool {
    fn name(&self) -> Cow<'_, str> {
        Cow::Borrowed("chronovm_fork")
    }

    fn description(&self) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(
            "Fork a new ChronoVM microVM from a checkpoint. \
             Args: { name (required), checkpoint_id (required), vcpus?, mem_mib?, provision? }. \
             Returns { name, sandbox_id, checkpoint_id }.",
        ))
    }

    fn parameters(&self) -> Option<Value> {
        Some(serde_json::json!({
            "type": "object",
            "properties": {
                "name": { "type": "string" },
                "checkpoint_id": { "type": "string" },
                "vcpus": { "type": "integer" },
                "mem_mib": { "type": "integer" },
                "provision": { "type": "boolean" }
            },
            "required": ["name", "checkpoint_id"]
        }))
    }

    fn access(&self) -> ToolAccess {
        ToolAccess::ReadWrite
    }

    async fn run(&self, args: &str) -> ToolResult {
        let obj = parse_args(args)?;
        let name = require_str(&obj, "name")?;
        let checkpoint_id = require_str(&obj, "checkpoint_id")?;
        let vcpus = opt_u32(&obj, "vcpus", self.engine.config().vcpus);
        let mem_mib = opt_u32(&obj, "mem_mib", self.engine.config().mem_mib);
        let provision = obj
            .get("provision")
            .and_then(Value::as_bool)
            .unwrap_or(true);

        let sandbox_id = self
            .engine
            .create_registered_sandbox(&name, &checkpoint_id, vcpus, mem_mib, provision)
            .await?;

        Ok(serde_json::json!({
            "name": name,
            "sandbox_id": sandbox_id,
            "checkpoint_id": checkpoint_id,
        }))
    }
}

// ---- 7. chronovm_sleep ----

/// Tool: hibernate a sandbox.
#[derive(Debug)]
pub struct SleepTool {
    engine: Arc<ChronoVmEngine>,
}

impl SleepTool {
    /// Build the tool from a shared engine.
    #[must_use]
    pub fn new(engine: Arc<ChronoVmEngine>) -> Self {
        Self { engine }
    }
}

#[async_trait]
impl SpiceModelTool for SleepTool {
    fn name(&self) -> Cow<'_, str> {
        Cow::Borrowed("chronovm_sleep")
    }

    fn description(&self) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(
            "Hibernate a ChronoVM microVM at $0/hr idle billing. \
             Args: { sandbox (required) }. Returns { sandbox_id, state }.",
        ))
    }

    fn parameters(&self) -> Option<Value> {
        Some(serde_json::json!({
            "type": "object",
            "properties": { "sandbox": { "type": "string" } },
            "required": ["sandbox"]
        }))
    }

    fn access(&self) -> ToolAccess {
        ToolAccess::ReadWrite
    }

    async fn run(&self, args: &str) -> ToolResult {
        let obj = parse_args(args)?;
        let sandbox = require_str(&obj, "sandbox")?;
        let sandbox_id = self.engine.resolve_sandbox_id_pub(&sandbox).await;
        self.engine.sleep_sandbox(&sandbox_id).await?;
        Ok(serde_json::json!({
            "sandbox_id": sandbox_id,
            "state": "sleeping",
        }))
    }
}

// ---- 8. chronovm_wake ----

/// Tool: resume a hibernated sandbox.
#[derive(Debug)]
pub struct WakeTool {
    engine: Arc<ChronoVmEngine>,
}

impl WakeTool {
    /// Build the tool from a shared engine.
    #[must_use]
    pub fn new(engine: Arc<ChronoVmEngine>) -> Self {
        Self { engine }
    }
}

#[async_trait]
impl SpiceModelTool for WakeTool {
    fn name(&self) -> Cow<'_, str> {
        Cow::Borrowed("chronovm_wake")
    }

    fn description(&self) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(
            "Wake a hibernated ChronoVM microVM. \
             Args: { sandbox (required) }. Returns { sandbox_id, state }.",
        ))
    }

    fn parameters(&self) -> Option<Value> {
        Some(serde_json::json!({
            "type": "object",
            "properties": { "sandbox": { "type": "string" } },
            "required": ["sandbox"]
        }))
    }

    fn access(&self) -> ToolAccess {
        ToolAccess::ReadWrite
    }

    async fn run(&self, args: &str) -> ToolResult {
        let obj = parse_args(args)?;
        let sandbox = require_str(&obj, "sandbox")?;
        let sandbox_id = self.engine.resolve_sandbox_id_pub(&sandbox).await;
        self.engine.wake_sandbox(&sandbox_id).await?;
        Ok(serde_json::json!({
            "sandbox_id": sandbox_id,
            "state": "ready",
        }))
    }
}

// ---- 9. chronovm_destroy ----

/// Tool: destroy a sandbox (idempotent 404).
#[derive(Debug)]
pub struct DestroyTool {
    engine: Arc<ChronoVmEngine>,
}

impl DestroyTool {
    /// Build the tool from a shared engine.
    #[must_use]
    pub fn new(engine: Arc<ChronoVmEngine>) -> Self {
        Self { engine }
    }
}

#[async_trait]
impl SpiceModelTool for DestroyTool {
    fn name(&self) -> Cow<'_, str> {
        Cow::Borrowed("chronovm_destroy")
    }

    fn description(&self) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(
            "Destroy a ChronoVM microVM (idempotent: 404 is OK). \
             Args: { sandbox (required) }. Returns { sandbox_id, destroyed }.",
        ))
    }

    fn parameters(&self) -> Option<Value> {
        Some(serde_json::json!({
            "type": "object",
            "properties": { "sandbox": { "type": "string" } },
            "required": ["sandbox"]
        }))
    }

    fn access(&self) -> ToolAccess {
        ToolAccess::ReadWrite
    }

    async fn run(&self, args: &str) -> ToolResult {
        let obj = parse_args(args)?;
        let sandbox = require_str(&obj, "sandbox")?;
        // If the name is tracked, unregister it and destroy the underlying VM;
        // otherwise treat the name as a literal sandbox id.
        let sandbox_id = self.engine.unregister_take_sandbox_pub(&sandbox).await;
        let target = sandbox_id.clone().unwrap_or_else(|| sandbox.clone());
        self.engine.destroy_sandbox(&target).await?;
        Ok(serde_json::json!({
            "sandbox_id": target,
            "destroyed": true,
        }))
    }
}