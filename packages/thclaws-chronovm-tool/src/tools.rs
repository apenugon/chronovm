//! Nine concrete [`Tool`] implementations for the ChronoVM Edge REST seam:
//! create, exec, write_file, read_file, checkpoint, fork, sleep, wake, destroy.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};

use crate::client::{decode_base64_lenient, encode_base64};
use crate::contract::{AuditSummary, AuditToolKind, OffBox, Tool};
use crate::engine::ChronoVmEngine;
use crate::error::Error;

fn non_empty_str(v: Option<&Value>) -> Option<&str> {
    v.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn extract_sandbox_name(input: &Value) -> Result<&str, Error> {
    non_empty_str(input.get("sandbox_id")).ok_or_else(|| {
        Error::Invalid("missing required field: sandbox_id".to_string())
    })
}

fn sandbox_targets(sandbox: &str) -> Vec<String> {
    vec![sandbox.to_string()]
}

fn sandbox_target_string(sandbox: &str) -> String {
    sandbox.to_string()
}

/// [`chronovm_create_sandbox`] — provision a new Linux 6.12 KVM microVM.
pub struct CreateSandboxTool {
    engine: Arc<ChronoVmEngine>,
}

impl CreateSandboxTool {
    /// Build a new [`CreateSandboxTool`] with the given engine.
    #[must_use]
    pub fn new(engine: Arc<ChronoVmEngine>) -> Self {
        Self { engine }
    }
}

#[async_trait]
impl Tool for CreateSandboxTool {
    fn name(&self) -> &'static str {
        "chronovm_create_sandbox"
    }

    fn description(&self) -> &'static str {
        "Provision a new ChronoVM bare-metal AMD Zen 5 Linux 6.12 KVM microVM. \
         The sandbox is registered under the provided name and is ready for \
         exec/write_file/read_file operations. A /workspace directory is \
         automatically created and verified."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "name": {
                    "type": "string",
                    "description": "Caller-chosen name to register the VM under (required)"
                },
                "template": {
                    "type": "string",
                    "description": "Sandbox template id (default: coding-agent)"
                },
                "vcpus": {
                    "type": "integer",
                    "description": "vCPU count (default: 2)"
                },
                "mem_mib": {
                    "type": "integer",
                    "description": "Memory in MiB (default: 2048)"
                }
            },
            "required": ["name"]
        })
    }

    async fn call(&self, input: Value) -> Result<String, Error> {
        let name = non_empty_str(input.get("name"))
            .ok_or_else(|| Error::Invalid("missing required field: name".to_string()))?;
        let template = non_empty_str(input.get("template"))
            .unwrap_or(crate::client::DEFAULT_TEMPLATE);
        let vcpus = input
            .get("vcpus")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(crate::client::DEFAULT_VCPUS);
        let mem_mib = input
            .get("mem_mib")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(crate::client::DEFAULT_MEM_MIB);

        let sandbox_id = self
            .engine
            .create_registered_sandbox(name, template, vcpus, mem_mib)
            .await?;

        Ok(json!({
            "success": true,
            "name": name,
            "sandbox_id": sandbox_id,
            "template": template,
            "vcpus": vcpus,
            "mem_mib": mem_mib
        })
        .to_string())
    }

    fn requires_approval(&self, _input: &Value) -> bool {
        true
    }

    fn approval_summary(&self, input: &Value) -> Option<String> {
        let name = non_empty_str(input.get("name"))?;
        Some(format!(
            "Create microVM \"{name}\" (template: {}, {}/{} vCPU/MiB)",
            non_empty_str(input.get("template")).unwrap_or(crate::client::DEFAULT_TEMPLATE),
            input
                .get("vcpus")
                .and_then(Value::as_u64)
                .unwrap_or(u64::from(crate::client::DEFAULT_VCPUS)),
            input
                .get("mem_mib")
                .and_then(Value::as_u64)
                .unwrap_or(u64::from(crate::client::DEFAULT_MEM_MIB))
        ))
    }

    fn audit_kind(&self) -> AuditToolKind {
        AuditToolKind::Sandbox
    }

    fn audit_summary(&self, input: &Value) -> Option<AuditSummary> {
        let name = non_empty_str(input.get("name"))?;
        Some(AuditSummary {
            targets: sandbox_targets(name),
            summary: Some(format!("Create microVM \"{name}\"")),
        })
    }

    fn parallelizable(&self) -> bool {
        false
    }

    fn off_box(&self, _input: &Value) -> OffBox {
        OffBox::CloudCompute
    }
}

/// [`chronovm_exec`] — run a shell command inside a microVM.
pub struct ExecTool {
    engine: Arc<ChronoVmEngine>,
}

impl ExecTool {
    /// Build a new [`ExecTool`] with the given engine.
    #[must_use]
    pub fn new(engine: Arc<ChronoVmEngine>) -> Self {
        Self { engine }
    }
}

#[async_trait]
impl Tool for ExecTool {
    fn name(&self) -> &'static str {
        "chronovm_exec"
    }

    fn description(&self) -> &'static str {
        "Run a shell command inside a ChronoVM microVM with optional cwd and \
         wall-clock timeout. Supports logical sandbox names registered via \
         chronovm_create_sandbox or chronovm_fork."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "sandbox_id": {
                    "type": "string",
                    "description": "Sandbox name or id (required)"
                },
                "command": {
                    "type": "string",
                    "description": "Shell command to run (required)"
                },
                "cwd": {
                    "type": "string",
                    "description": "Working directory (default: none)"
                },
                "timeout_secs": {
                    "type": "integer",
                    "description": "Wall-clock timeout in seconds (default: none)"
                }
            },
            "required": ["sandbox_id", "command"]
        })
    }

    async fn call(&self, input: Value) -> Result<String, Error> {
        let sandbox_name = extract_sandbox_name(&input)?;
        let command = non_empty_str(input.get("command"))
            .ok_or_else(|| Error::Invalid("missing required field: command".to_string()))?;
        let cwd = non_empty_str(input.get("cwd"));
        let timeout_secs = input
            .get("timeout_secs")
            .and_then(Value::as_u64)
            .filter(|&v| v > 0);

        let sandbox_id = self.engine.resolve_sandbox_id(sandbox_name).await;
        let outcome = self
            .engine
            .exec_in(&sandbox_id, command, cwd, timeout_secs)
            .await?;

        Ok(json!({
            "success": outcome.is_success(),
            "sandbox_id": sandbox_id,
            "exit_code": outcome.exit_code,
            "stdout": outcome.stdout,
            "stderr": outcome.stderr
        })
        .to_string())
    }

    fn requires_approval(&self, _input: &Value) -> bool {
        true
    }

    fn approval_summary(&self, input: &Value) -> Option<String> {
        let sandbox = sandbox_target_string(non_empty_str(input.get("sandbox_id"))?);
        let command = non_empty_str(input.get("command"))?;
        let cwd = non_empty_str(input.get("cwd"));
        let timeout = input
            .get("timeout_secs")
            .and_then(Value::as_u64)
            .filter(|&v| v > 0);
        let mut parts = vec![format!("Exec on \"{sandbox}\"")];
        if let Some(dir) = cwd {
            parts.push(format!("cwd={dir}"));
        }
        if let Some(secs) = timeout {
            parts.push(format!("timeout={secs}s"));
        }
        parts.push(format!("cmd: {command}"));
        Some(parts.join(" "))
    }

    fn audit_kind(&self) -> AuditToolKind {
        AuditToolKind::Sandbox
    }

    fn audit_summary(&self, input: &Value) -> Option<AuditSummary> {
        let sandbox = sandbox_target_string(non_empty_str(input.get("sandbox_id"))?);
        let command = non_empty_str(input.get("command"))?;
        Some(AuditSummary {
            targets: sandbox_targets(&sandbox),
            summary: Some(format!("Exec in \"{sandbox}\": {command}")),
        })
    }

    fn parallelizable(&self) -> bool {
        false
    }

    fn off_box(&self, _input: &Value) -> OffBox {
        OffBox::CloudCompute
    }
}

/// [`chronovm_write_file`] — write a file inside a microVM (base64 round-trip).
pub struct WriteFileTool {
    engine: Arc<ChronoVmEngine>,
}

impl WriteFileTool {
    /// Build a new [`WriteFileTool`] with the given engine.
    #[must_use]
    pub fn new(engine: Arc<ChronoVmEngine>) -> Self {
        Self { engine }
    }
}

#[async_trait]
impl Tool for WriteFileTool {
    fn name(&self) -> &'static str {
        "chronovm_write_file"
    }

    fn description(&self) -> &'static str {
        "Write a file inside a ChronoVM microVM from a base64 payload. Parent \
         directories are created automatically."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "sandbox_id": {
                    "type": "string",
                    "description": "Sandbox name or id (required)"
                },
                "path": {
                    "type": "string",
                    "description": "Absolute file path inside the VM (required)"
                },
                "content_b64": {
                    "type": "string",
                    "description": "Base64-encoded file content (required)"
                }
            },
            "required": ["sandbox_id", "path", "content_b64"]
        })
    }

    async fn call(&self, input: Value) -> Result<String, Error> {
        let sandbox_name = extract_sandbox_name(&input)?;
        let path = non_empty_str(input.get("path"))
            .ok_or_else(|| Error::Invalid("missing required field: path".to_string()))?;
        let content_b64 = non_empty_str(input.get("content_b64"))
            .ok_or_else(|| Error::Invalid("missing required field: content_b64".to_string()))?;

        let content = decode_base64_lenient(content_b64).ok_or_else(|| {
            Error::Invalid("invalid base64 payload: content_b64".to_string())
        })?;

        let sandbox_id = self.engine.resolve_sandbox_id(sandbox_name).await;
        self.engine
            .write_file_bytes(&sandbox_id, path, &content, None)
            .await?;

        Ok(json!({
            "success": true,
            "sandbox_id": sandbox_id,
            "path": path,
            "bytes_written": content.len()
        })
        .to_string())
    }

    fn requires_approval(&self, _input: &Value) -> bool {
        true
    }

    fn approval_summary(&self, input: &Value) -> Option<String> {
        let sandbox = sandbox_target_string(non_empty_str(input.get("sandbox_id"))?);
        let path = non_empty_str(input.get("path"))?;
        let bytes = non_empty_str(input.get("content_b64"))
            .and_then(decode_base64_lenient)
            .map(|v| v.len())
            .unwrap_or(0);
        Some(format!("Write {bytes} bytes to \"{path}\" on \"{sandbox}\""))
    }

    fn audit_kind(&self) -> AuditToolKind {
        AuditToolKind::Sandbox
    }

    fn audit_summary(&self, input: &Value) -> Option<AuditSummary> {
        let sandbox = sandbox_target_string(non_empty_str(input.get("sandbox_id"))?);
        let path = non_empty_str(input.get("path"))?;
        Some(AuditSummary {
            targets: sandbox_targets(&sandbox),
            summary: Some(format!("Write \"{path}\" on \"{sandbox}\"")),
        })
    }

    fn parallelizable(&self) -> bool {
        false
    }

    fn off_box(&self, _input: &Value) -> OffBox {
        OffBox::CloudCompute
    }
}

/// [`chronovm_read_file`] — read a file from a microVM (base64 round-trip).
pub struct ReadFileTool {
    engine: Arc<ChronoVmEngine>,
}

impl ReadFileTool {
    /// Build a new [`ReadFileTool`] with the given engine.
    #[must_use]
    pub fn new(engine: Arc<ChronoVmEngine>) -> Self {
        Self { engine }
    }
}

#[async_trait]
impl Tool for ReadFileTool {
    fn name(&self) -> &'static str {
        "chronovm_read_file"
    }

    fn description(&self) -> &'static str {
        "Read a file from a ChronoVM microVM and return its content as base64."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "sandbox_id": {
                    "type": "string",
                    "description": "Sandbox name or id (required)"
                },
                "path": {
                    "type": "string",
                    "description": "Absolute file path inside the VM (required)"
                }
            },
            "required": ["sandbox_id", "path"]
        })
    }

    async fn call(&self, input: Value) -> Result<String, Error> {
        let sandbox_name = extract_sandbox_name(&input)?;
        let path = non_empty_str(input.get("path"))
            .ok_or_else(|| Error::Invalid("missing required field: path".to_string()))?;

        let sandbox_id = self.engine.resolve_sandbox_id(sandbox_name).await;
        let content = self.engine.read_file_bytes(&sandbox_id, path, None).await?;
        let content_b64 = encode_base64(&content);

        Ok(json!({
            "success": true,
            "sandbox_id": sandbox_id,
            "path": path,
            "content_b64": content_b64,
            "bytes_read": content.len()
        })
        .to_string())
    }

    fn requires_approval(&self, _input: &Value) -> bool {
        false
    }

    fn approval_summary(&self, _input: &Value) -> Option<String> {
        None
    }

    fn audit_kind(&self) -> AuditToolKind {
        AuditToolKind::Sandbox
    }

    fn audit_summary(&self, input: &Value) -> Option<AuditSummary> {
        let sandbox = sandbox_target_string(non_empty_str(input.get("sandbox_id"))?);
        let path = non_empty_str(input.get("path"))?;
        Some(AuditSummary {
            targets: sandbox_targets(&sandbox),
            summary: Some(format!("Read \"{path}\" from \"{sandbox}\"")),
        })
    }

    fn parallelizable(&self) -> bool {
        true
    }

    fn off_box(&self, _input: &Value) -> OffBox {
        OffBox::CloudCompute
    }
}

/// [`chronovm_checkpoint`] — Merkle CoW snapshot of a microVM.
pub struct CheckpointTool {
    engine: Arc<ChronoVmEngine>,
}

impl CheckpointTool {
    /// Build a new [`CheckpointTool`] with the given engine.
    #[must_use]
    pub fn new(engine: Arc<ChronoVmEngine>) -> Self {
        Self { engine }
    }
}

#[async_trait]
impl Tool for CheckpointTool {
    fn name(&self) -> &'static str {
        "chronovm_checkpoint"
    }

    fn description(&self) -> &'static str {
        "Take a Merkle CoW checkpoint of a ChronoVM microVM (~7.44 ms). The \
         checkpoint id can be passed to chronovm_fork to create a new VM from \
         this snapshot."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "sandbox_id": {
                    "type": "string",
                    "description": "Sandbox name or id to checkpoint (required)"
                }
            },
            "required": ["sandbox_id"]
        })
    }

    async fn call(&self, input: Value) -> Result<String, Error> {
        let sandbox_name = extract_sandbox_name(&input)?;
        let sandbox_id = self.engine.resolve_sandbox_id(sandbox_name).await;
        let ckpt_id = self.engine.checkpoint_sandbox(&sandbox_id).await?;

        Ok(json!({
            "success": true,
            "sandbox_id": sandbox_id,
            "ckpt_id": ckpt_id
        })
        .to_string())
    }

    fn requires_approval(&self, _input: &Value) -> bool {
        true
    }

    fn approval_summary(&self, input: &Value) -> Option<String> {
        let sandbox = sandbox_target_string(non_empty_str(input.get("sandbox_id"))?);
        Some(format!("Checkpoint microVM \"{sandbox}\""))
    }

    fn audit_kind(&self) -> AuditToolKind {
        AuditToolKind::Sandbox
    }

    fn audit_summary(&self, input: &Value) -> Option<AuditSummary> {
        let sandbox = sandbox_target_string(non_empty_str(input.get("sandbox_id"))?);
        Some(AuditSummary {
            targets: sandbox_targets(&sandbox),
            summary: Some(format!("Checkpoint \"{sandbox}\"")),
        })
    }

    fn parallelizable(&self) -> bool {
        true
    }

    fn off_box(&self, _input: &Value) -> OffBox {
        OffBox::CloudCompute
    }
}

/// [`chronovm_fork`] — create a new microVM from a checkpoint.
pub struct ForkTool {
    engine: Arc<ChronoVmEngine>,
}

impl ForkTool {
    /// Build a new [`ForkTool`] with the given engine.
    #[must_use]
    pub fn new(engine: Arc<ChronoVmEngine>) -> Self {
        Self { engine }
    }
}

#[async_trait]
impl Tool for ForkTool {
    fn name(&self) -> &'static str {
        "chronovm_fork"
    }

    fn description(&self) -> &'static str {
        "Fork a new ChronoVM microVM from a checkpoint (~11.45 ms CoW fork). \
         The forked VM inherits the checkpointed filesystem and memory state."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "ckpt_id": {
                    "type": "string",
                    "description": "Checkpoint id to fork from (required)"
                },
                "name": {
                    "type": "string",
                    "description": "Logical name for the forked VM (default: ckpt_id)"
                },
                "vcpus": {
                    "type": "integer",
                    "description": "vCPU count (default: 2)"
                },
                "mem_mib": {
                    "type": "integer",
                    "description": "Memory in MiB (default: 2048)"
                }
            },
            "required": ["ckpt_id"]
        })
    }

    async fn call(&self, input: Value) -> Result<String, Error> {
        let ckpt_id = non_empty_str(input.get("ckpt_id"))
            .ok_or_else(|| Error::Invalid("missing required field: ckpt_id".to_string()))?;
        let name = non_empty_str(input.get("name")).unwrap_or(ckpt_id);
        let vcpus = input
            .get("vcpus")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(crate::client::DEFAULT_VCPUS);
        let mem_mib = input
            .get("mem_mib")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(crate::client::DEFAULT_MEM_MIB);

        let forked_sandbox_id = self.engine.fork_sandbox(ckpt_id, vcpus, mem_mib).await?;

        // Register the fork under its logical name so subsequent tool calls can reference it by name.
        if name != ckpt_id {
            self.engine
                .register_sandbox(name, forked_sandbox_id.clone())
                .await;
        }

        Ok(json!({
            "success": true,
            "ckpt_id": ckpt_id,
            "name": name,
            "sandbox_id": forked_sandbox_id,
            "vcpus": vcpus,
            "mem_mib": mem_mib
        })
        .to_string())
    }

    fn requires_approval(&self, _input: &Value) -> bool {
        true
    }

    fn approval_summary(&self, input: &Value) -> Option<String> {
        let ckpt_id = non_empty_str(input.get("ckpt_id"))?;
        let name = non_empty_str(input.get("name")).unwrap_or(ckpt_id);
        Some(format!(
            "Fork microVM \"{name}\" from checkpoint \"{ckpt_id}\""
        ))
    }

    fn audit_kind(&self) -> AuditToolKind {
        AuditToolKind::Sandbox
    }

    fn audit_summary(&self, input: &Value) -> Option<AuditSummary> {
        let ckpt_id = non_empty_str(input.get("ckpt_id"))?;
        let name = non_empty_str(input.get("name")).unwrap_or(ckpt_id);
        Some(AuditSummary {
            targets: sandbox_targets(name),
            summary: Some(format!("Fork \"{name}\" from checkpoint \"{ckpt_id}\"")),
        })
    }

    fn parallelizable(&self) -> bool {
        false
    }

    fn off_box(&self, _input: &Value) -> OffBox {
        OffBox::CloudCompute
    }
}

/// [`chronovm_sleep`] — hibernate a microVM at `$0/hr`.
pub struct SleepTool {
    engine: Arc<ChronoVmEngine>,
}

impl SleepTool {
    /// Build a new [`SleepTool`] with the given engine.
    #[must_use]
    pub fn new(engine: Arc<ChronoVmEngine>) -> Self {
        Self { engine }
    }
}

#[async_trait]
impl Tool for SleepTool {
    fn name(&self) -> &'static str {
        "chronovm_sleep"
    }

    fn description(&self) -> &'static str {
        "Hibernate a ChronoVM microVM at $0/hr. The VM's memory and disk state \
         are preserved; wake it later with chronovm_wake."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "sandbox_id": {
                    "type": "string",
                    "description": "Sandbox name or id to sleep (required)"
                }
            },
            "required": ["sandbox_id"]
        })
    }

    async fn call(&self, input: Value) -> Result<String, Error> {
        let sandbox_name = extract_sandbox_name(&input)?;
        let sandbox_id = self.engine.resolve_sandbox_id(sandbox_name).await;
        self.engine.sleep_sandbox(&sandbox_id).await?;

        Ok(json!({
            "success": true,
            "sandbox_id": sandbox_id,
            "state": "sleeping"
        })
        .to_string())
    }

    fn requires_approval(&self, _input: &Value) -> bool {
        true
    }

    fn approval_summary(&self, input: &Value) -> Option<String> {
        let sandbox = sandbox_target_string(non_empty_str(input.get("sandbox_id"))?);
        Some(format!("Sleep microVM \"{sandbox}\""))
    }

    fn audit_kind(&self) -> AuditToolKind {
        AuditToolKind::Sandbox
    }

    fn audit_summary(&self, input: &Value) -> Option<AuditSummary> {
        let sandbox = sandbox_target_string(non_empty_str(input.get("sandbox_id"))?);
        Some(AuditSummary {
            targets: sandbox_targets(&sandbox),
            summary: Some(format!("Sleep \"{sandbox}\"")),
        })
    }

    fn parallelizable(&self) -> bool {
        false
    }

    fn off_box(&self, _input: &Value) -> OffBox {
        OffBox::CloudCompute
    }
}

/// [`chronovm_wake`] — resume a hibernated microVM.
pub struct WakeTool {
    engine: Arc<ChronoVmEngine>,
}

impl WakeTool {
    /// Build a new [`WakeTool`] with the given engine.
    #[must_use]
    pub fn new(engine: Arc<ChronoVmEngine>) -> Self {
        Self { engine }
    }
}

#[async_trait]
impl Tool for WakeTool {
    fn name(&self) -> &'static str {
        "chronovm_wake"
    }

    fn description(&self) -> &'static str {
        "Wake a hibernated ChronoVM microVM. Restores the VM to its running \
         state with all prior memory and disk state intact."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "sandbox_id": {
                    "type": "string",
                    "description": "Sandbox name or id to wake (required)"
                }
            },
            "required": ["sandbox_id"]
        })
    }

    async fn call(&self, input: Value) -> Result<String, Error> {
        let sandbox_name = extract_sandbox_name(&input)?;
        let sandbox_id = self.engine.resolve_sandbox_id(sandbox_name).await;
        self.engine.wake_sandbox(&sandbox_id).await?;

        Ok(json!({
            "success": true,
            "sandbox_id": sandbox_id,
            "state": "running"
        })
        .to_string())
    }

    fn requires_approval(&self, _input: &Value) -> bool {
        true
    }

    fn approval_summary(&self, input: &Value) -> Option<String> {
        let sandbox = sandbox_target_string(non_empty_str(input.get("sandbox_id"))?);
        Some(format!("Wake microVM \"{sandbox}\""))
    }

    fn audit_kind(&self) -> AuditToolKind {
        AuditToolKind::Sandbox
    }

    fn audit_summary(&self, input: &Value) -> Option<AuditSummary> {
        let sandbox = sandbox_target_string(non_empty_str(input.get("sandbox_id"))?);
        Some(AuditSummary {
            targets: sandbox_targets(&sandbox),
            summary: Some(format!("Wake \"{sandbox}\"")),
        })
    }

    fn parallelizable(&self) -> bool {
        false
    }

    fn off_box(&self, _input: &Value) -> OffBox {
        OffBox::CloudCompute
    }
}

/// [`chronovm_destroy`] — destroy a microVM (idempotent 404).
pub struct DestroyTool {
    engine: Arc<ChronoVmEngine>,
}

impl DestroyTool {
    /// Build a new [`DestroyTool`] with the given engine.
    #[must_use]
    pub fn new(engine: Arc<ChronoVmEngine>) -> Self {
        Self { engine }
    }
}

#[async_trait]
impl Tool for DestroyTool {
    fn name(&self) -> &'static str {
        "chronovm_destroy"
    }

    fn description(&self) -> &'static str {
        "Destroy a ChronoVM microVM. Idempotent: destroying an already-destroyed \
         sandbox (404) is treated as success."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "sandbox_id": {
                    "type": "string",
                    "description": "Sandbox name or id to destroy (required)"
                }
            },
            "required": ["sandbox_id"]
        })
    }

    async fn call(&self, input: Value) -> Result<String, Error> {
        let sandbox_name = extract_sandbox_name(&input)?;
        let sandbox_id = self.engine.resolve_sandbox_id(sandbox_name).await;

        // Treat 404 as idempotent success (handled by engine.destroy_sandbox)
        self.engine.destroy_sandbox(&sandbox_id).await?;

        // Unregister from tracking
        let _ = self.engine.unregister_take_sandbox(sandbox_name).await;

        Ok(json!({
            "success": true,
            "sandbox_id": sandbox_id
        })
        .to_string())
    }

    fn requires_approval(&self, _input: &Value) -> bool {
        true
    }

    fn approval_summary(&self, input: &Value) -> Option<String> {
        let sandbox = sandbox_target_string(non_empty_str(input.get("sandbox_id"))?);
        Some(format!("Destroy microVM \"{sandbox}\""))
    }

    fn audit_kind(&self) -> AuditToolKind {
        AuditToolKind::Sandbox
    }

    fn audit_summary(&self, input: &Value) -> Option<AuditSummary> {
        let sandbox = sandbox_target_string(non_empty_str(input.get("sandbox_id"))?);
        Some(AuditSummary {
            targets: sandbox_targets(&sandbox),
            summary: Some(format!("Destroy \"{sandbox}\"")),
        })
    }

    fn parallelizable(&self) -> bool {
        false
    }

    fn off_box(&self, _input: &Value) -> OffBox {
        OffBox::CloudCompute
    }
}