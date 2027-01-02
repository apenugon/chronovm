//! Spider Agent custom-tool integration seam: nine tools for concurrent web-automation/research agents
//! backed by ChronoVM KVM microVMs.

use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use serde_json::{json, Value};
use tokio::sync::RwLock;
use tokio::task::JoinSet;
use tracing::warn;

use crate::client::{decode_base64_lenient, encode_base64};
use crate::engine::ChronoVmEngine;
use crate::error::Error;

/// Metadata describing a Spider Agent sandbox tool.
#[derive(Debug, Clone)]
pub struct CustomToolSpec {
    /// Tool name as it appears in tool_definitions.
    pub name: &'static str,
    /// Human-readable description for the agent.
    pub description: &'static str,
    /// JSON Schema for parameters (OpenAI/Spider compatible).
    pub parameters_schema: Value,
    /// Suggested ChronoVM template hint (coding-agent or desktop-agent).
    pub template_hint: &'static str,
}

/// Result of executing a custom tool.
#[derive(Debug, Clone)]
pub struct CustomToolResult {
    /// Whether the operation succeeded.
    pub success: bool,
    /// HTTP status code or process exit code.
    pub status_code: u16,
    /// JSON-serializable body / payload.
    pub body: Value,
    /// Wall-clock time in milliseconds.
    pub elapsed_ms: u64,
}

impl CustomToolResult {
    /// Build a success result.
    #[must_use]
    pub fn success(body: Value, elapsed_ms: u64) -> Self {
        Self {
            success: true,
            status_code: 200,
            body,
            elapsed_ms,
        }
    }

    /// Build a failure result.
    #[must_use]
    pub fn failure(status_code: u16, body: Value, elapsed_ms: u64) -> Self {
        Self {
            success: false,
            status_code,
            body,
            elapsed_ms,
        }
    }
}

/// The trait that all Spider Agent sandbox tools implement.
#[async_trait]
pub trait SpiderSandboxTool: Send + Sync {
    /// Get the tool specification.
    fn spec(&self) -> CustomToolSpec;

    /// Execute the tool with the given arguments.
    async fn execute(&self, args: Value) -> Result<CustomToolResult, Error>;
}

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

/// Tool: provision a new ChronoVM sandbox.
struct CreateSandboxTool {
    engine: Arc<ChronoVmEngine>,
}

#[async_trait]
impl SpiderSandboxTool for CreateSandboxTool {
    fn spec(&self) -> CustomToolSpec {
        CustomToolSpec {
            name: "chronovm_create_sandbox",
            description: "Provision a new ChronoVM bare-metal AMD Zen 5 Linux 6.12 KVM microVM. \
                          The sandbox is registered under the provided name and is ready for \
                          exec/write_file/read_file operations.",
            parameters_schema: json!({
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
            }),
            template_hint: "coding-agent",
        }
    }

    async fn execute(&self, args: Value) -> Result<CustomToolResult, Error> {
        let start = Instant::now();
        let name = non_empty_str(args.get("name"))
            .ok_or_else(|| Error::Invalid("missing required field: name".to_string()))?;
        let template = non_empty_str(args.get("template"))
            .unwrap_or(crate::client::DEFAULT_TEMPLATE);
        let vcpus = args
            .get("vcpus")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(crate::client::DEFAULT_VCPUS);
        let mem_mib = args
            .get("mem_mib")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(crate::client::DEFAULT_MEM_MIB);

        let sandbox_id = self
            .engine
            .create_registered_sandbox(name, template, vcpus, mem_mib)
            .await?;

        let elapsed = start.elapsed().as_millis() as u64;
        Ok(CustomToolResult::success(
            json!({
                "success": true,
                "name": name,
                "sandbox_id": sandbox_id,
                "template": template,
                "vcpus": vcpus,
                "mem_mib": mem_mib
            }),
            elapsed,
        ))
    }
}

/// Tool: run a shell command inside a microVM.
struct ExecTool {
    engine: Arc<ChronoVmEngine>,
}

#[async_trait]
impl SpiderSandboxTool for ExecTool {
    fn spec(&self) -> CustomToolSpec {
        CustomToolSpec {
            name: "chronovm_exec",
            description: "Run a shell command inside a ChronoVM microVM with optional cwd and \
                          wall-clock timeout.",
            parameters_schema: json!({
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
            }),
            template_hint: "coding-agent",
        }
    }

    async fn execute(&self, args: Value) -> Result<CustomToolResult, Error> {
        let start = Instant::now();
        let sandbox_name = extract_sandbox_name(&args)?;
        let command = non_empty_str(args.get("command"))
            .ok_or_else(|| Error::Invalid("missing required field: command".to_string()))?;
        let cwd = non_empty_str(args.get("cwd"));
        let timeout_secs = args
            .get("timeout_secs")
            .and_then(Value::as_u64)
            .filter(|&v| v > 0);

        let sandbox_id = self.engine.resolve_sandbox_id(sandbox_name).await;
        let outcome = self
            .engine
            .exec_in(&sandbox_id, command, cwd, timeout_secs)
            .await?;

        let elapsed = start.elapsed().as_millis() as u64;
        Ok(CustomToolResult::success(
            json!({
                "success": outcome.is_success(),
                "sandbox_id": sandbox_id,
                "exit_code": outcome.exit_code,
                "stdout": outcome.stdout,
                "stderr": outcome.stderr
            }),
            elapsed,
        ))
    }
}

/// Tool: write a file inside a microVM.
struct WriteFileTool {
    engine: Arc<ChronoVmEngine>,
}

#[async_trait]
impl SpiderSandboxTool for WriteFileTool {
    fn spec(&self) -> CustomToolSpec {
        CustomToolSpec {
            name: "chronovm_write_file",
            description: "Write a file inside a ChronoVM microVM from a base64 payload. \
                          Parent directories are created automatically.",
            parameters_schema: json!({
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
            }),
            template_hint: "coding-agent",
        }
    }

    async fn execute(&self, args: Value) -> Result<CustomToolResult, Error> {
        let start = Instant::now();
        let sandbox_name = extract_sandbox_name(&args)?;
        let path = non_empty_str(args.get("path"))
            .ok_or_else(|| Error::Invalid("missing required field: path".to_string()))?;
        let content_b64 = non_empty_str(args.get("content_b64"))
            .ok_or_else(|| Error::Invalid("missing required field: content_b64".to_string()))?;

        let content = decode_base64_lenient(content_b64)
            .ok_or_else(|| Error::Invalid("invalid base64 payload: content_b64".to_string()))?;

        let sandbox_id = self.engine.resolve_sandbox_id(sandbox_name).await;
        self.engine
            .write_file_bytes(&sandbox_id, path, &content, None)
            .await?;

        let elapsed = start.elapsed().as_millis() as u64;
        Ok(CustomToolResult::success(
            json!({
                "success": true,
                "sandbox_id": sandbox_id,
                "path": path,
                "bytes_written": content.len()
            }),
            elapsed,
        ))
    }
}

/// Tool: read a file from a microVM.
struct ReadFileTool {
    engine: Arc<ChronoVmEngine>,
}

#[async_trait]
impl SpiderSandboxTool for ReadFileTool {
    fn spec(&self) -> CustomToolSpec {
        CustomToolSpec {
            name: "chronovm_read_file",
            description: "Read a file from a ChronoVM microVM and return its content as base64.",
            parameters_schema: json!({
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
            }),
            template_hint: "coding-agent",
        }
    }

    async fn execute(&self, args: Value) -> Result<CustomToolResult, Error> {
        let start = Instant::now();
        let sandbox_name = extract_sandbox_name(&args)?;
        let path = non_empty_str(args.get("path"))
            .ok_or_else(|| Error::Invalid("missing required field: path".to_string()))?;

        let sandbox_id = self.engine.resolve_sandbox_id(sandbox_name).await;
        let content = self.engine.read_file_bytes(&sandbox_id, path, None).await?;
        let content_b64 = encode_base64(&content);

        let elapsed = start.elapsed().as_millis() as u64;
        Ok(CustomToolResult::success(
            json!({
                "success": true,
                "sandbox_id": sandbox_id,
                "path": path,
                "content_b64": content_b64,
                "bytes_read": content.len()
            }),
            elapsed,
        ))
    }
}

/// Tool: Merkle CoW checkpoint.
struct CheckpointTool {
    engine: Arc<ChronoVmEngine>,
}

#[async_trait]
impl SpiderSandboxTool for CheckpointTool {
    fn spec(&self) -> CustomToolSpec {
        CustomToolSpec {
            name: "chronovm_checkpoint",
            description: "Take a Merkle CoW checkpoint of a ChronoVM microVM (~7.44 ms).",
            parameters_schema: json!({
                "type": "object",
                "properties": {
                    "sandbox_id": {
                        "type": "string",
                        "description": "Sandbox name or id to checkpoint (required)"
                    }
                },
                "required": ["sandbox_id"]
            }),
            template_hint: "coding-agent",
        }
    }

    async fn execute(&self, args: Value) -> Result<CustomToolResult, Error> {
        let start = Instant::now();
        let sandbox_name = extract_sandbox_name(&args)?;
        let sandbox_id = self.engine.resolve_sandbox_id(sandbox_name).await;
        let ckpt_id = self.engine.checkpoint_sandbox(&sandbox_id).await?;

        let elapsed = start.elapsed().as_millis() as u64;
        Ok(CustomToolResult::success(
            json!({
                "success": true,
                "sandbox_id": sandbox_id,
                "ckpt_id": ckpt_id
            }),
            elapsed,
        ))
    }
}

/// Tool: fork a sandbox from a checkpoint.
struct ForkTool {
    engine: Arc<ChronoVmEngine>,
}

#[async_trait]
impl SpiderSandboxTool for ForkTool {
    fn spec(&self) -> CustomToolSpec {
        CustomToolSpec {
            name: "chronovm_fork",
            description: "Fork a new ChronoVM microVM from a checkpoint (~11.45 ms CoW fork).",
            parameters_schema: json!({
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
            }),
            template_hint: "coding-agent",
        }
    }

    async fn execute(&self, args: Value) -> Result<CustomToolResult, Error> {
        let start = Instant::now();
        let ckpt_id = non_empty_str(args.get("ckpt_id"))
            .ok_or_else(|| Error::Invalid("missing required field: ckpt_id".to_string()))?;
        let name = non_empty_str(args.get("name")).unwrap_or(ckpt_id);
        let vcpus = args
            .get("vcpus")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(crate::client::DEFAULT_VCPUS);
        let mem_mib = args
            .get("mem_mib")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(crate::client::DEFAULT_MEM_MIB);

        let sandbox_id = self
            .engine
            .fork_registered_sandbox(ckpt_id, name, vcpus, mem_mib)
            .await?;

        let elapsed = start.elapsed().as_millis() as u64;
        Ok(CustomToolResult::success(
            json!({
                "success": true,
                "ckpt_id": ckpt_id,
                "name": name,
                "sandbox_id": sandbox_id,
                "vcpus": vcpus,
                "mem_mib": mem_mib
            }),
            elapsed,
        ))
    }
}

/// Tool: hibernate a microVM.
struct SleepTool {
    engine: Arc<ChronoVmEngine>,
}

#[async_trait]
impl SpiderSandboxTool for SleepTool {
    fn spec(&self) -> CustomToolSpec {
        CustomToolSpec {
            name: "chronovm_sleep",
            description: "Hibernate a ChronoVM microVM at $0/hr. The VM's memory and disk state \
                          are preserved; wake it later with chronovm_wake.",
            parameters_schema: json!({
                "type": "object",
                "properties": {
                    "sandbox_id": {
                        "type": "string",
                        "description": "Sandbox name or id to sleep (required)"
                    }
                },
                "required": ["sandbox_id"]
            }),
            template_hint: "coding-agent",
        }
    }

    async fn execute(&self, args: Value) -> Result<CustomToolResult, Error> {
        let start = Instant::now();
        let sandbox_name = extract_sandbox_name(&args)?;
        let sandbox_id = self.engine.resolve_sandbox_id(sandbox_name).await;
        self.engine.sleep_sandbox(&sandbox_id).await?;

        let elapsed = start.elapsed().as_millis() as u64;
        Ok(CustomToolResult::success(
            json!({
                "success": true,
                "sandbox_id": sandbox_id,
                "state": "sleeping"
            }),
            elapsed,
        ))
    }
}

/// Tool: wake a hibernated microVM.
struct WakeTool {
    engine: Arc<ChronoVmEngine>,
}

#[async_trait]
impl SpiderSandboxTool for WakeTool {
    fn spec(&self) -> CustomToolSpec {
        CustomToolSpec {
            name: "chronovm_wake",
            description: "Wake a hibernated ChronoVM microVM. Restores the VM to its running \
                          state with all prior memory and disk state intact.",
            parameters_schema: json!({
                "type": "object",
                "properties": {
                    "sandbox_id": {
                        "type": "string",
                        "description": "Sandbox name or id to wake (required)"
                    }
                },
                "required": ["sandbox_id"]
            }),
            template_hint: "coding-agent",
        }
    }

    async fn execute(&self, args: Value) -> Result<CustomToolResult, Error> {
        let start = Instant::now();
        let sandbox_name = extract_sandbox_name(&args)?;
        let sandbox_id = self.engine.resolve_sandbox_id(sandbox_name).await;
        self.engine.wake_sandbox(&sandbox_id).await?;

        let elapsed = start.elapsed().as_millis() as u64;
        Ok(CustomToolResult::success(
            json!({
                "success": true,
                "sandbox_id": sandbox_id,
                "state": "running"
            }),
            elapsed,
        ))
    }
}

/// Tool: destroy a microVM (idempotent 404).
struct DestroyTool {
    engine: Arc<ChronoVmEngine>,
}

#[async_trait]
impl SpiderSandboxTool for DestroyTool {
    fn spec(&self) -> CustomToolSpec {
        CustomToolSpec {
            name: "chronovm_destroy",
            description: "Destroy a ChronoVM microVM. Idempotent: 404 is treated as success.",
            parameters_schema: json!({
                "type": "object",
                "properties": {
                    "sandbox_id": {
                        "type": "string",
                        "description": "Sandbox name or id to destroy (required)"
                    }
                },
                "required": ["sandbox_id"]
            }),
            template_hint: "coding-agent",
        }
    }

    async fn execute(&self, args: Value) -> Result<CustomToolResult, Error> {
        let start = Instant::now();
        let sandbox_name = extract_sandbox_name(&args)?;
        let sandbox_id = self.engine.resolve_sandbox_id(sandbox_name).await;
        self.engine.destroy_sandbox(&sandbox_id).await?;
        self.engine.unregister_take_sandbox(sandbox_name).await;

        let elapsed = start.elapsed().as_millis() as u64;
        Ok(CustomToolResult::success(
            json!({
                "success": true,
                "sandbox_id": sandbox_id,
                "state": "destroyed"
            }),
            elapsed,
        ))
    }
}

/// Tool definition export for OpenAI/Spider tool registration.
#[derive(Debug, Clone)]
pub struct ToolDefinition {
    /// Tool name.
    pub name: String,
    /// Human-readable description.
    pub description: String,
    /// JSON Schema for parameters.
    pub parameters: Value,
}

/// Concurrent-safe Spider Agent ChronoVM tool registry exposing nine tools.
pub struct SpiderChronoVmRegistry {
    engine: Arc<ChronoVmEngine>,
    tools: Arc<RwLock<Vec<Box<dyn SpiderSandboxTool>>>>,
}

impl SpiderChronoVmRegistry {
    /// Build a new registry with the given engine, registering all 9 tools.
    pub async fn new(engine: Arc<ChronoVmEngine>) -> Result<Self, Error> {
        let tools: Vec<Box<dyn SpiderSandboxTool>> = vec![
            Box::new(CreateSandboxTool {
                engine: Arc::clone(&engine),
            }),
            Box::new(ExecTool {
                engine: Arc::clone(&engine),
            }),
            Box::new(WriteFileTool {
                engine: Arc::clone(&engine),
            }),
            Box::new(ReadFileTool {
                engine: Arc::clone(&engine),
            }),
            Box::new(CheckpointTool {
                engine: Arc::clone(&engine),
            }),
            Box::new(ForkTool {
                engine: Arc::clone(&engine),
            }),
            Box::new(SleepTool {
                engine: Arc::clone(&engine),
            }),
            Box::new(WakeTool {
                engine: Arc::clone(&engine),
            }),
            Box::new(DestroyTool {
                engine: Arc::clone(&engine),
            }),
        ];

        Ok(Self {
            engine,
            tools: Arc::new(RwLock::new(tools)),
        })
    }

    /// Get access to the underlying engine.
    #[must_use]
    pub fn engine(&self) -> &Arc<ChronoVmEngine> {
        &self.engine
    }

    /// Export tool definitions for OpenAI/Spider tool registration.
    #[must_use]
    pub async fn tool_definitions(&self) -> Vec<ToolDefinition> {
        let tools = self.tools.read().await;
        tools
            .iter()
            .map(|tool| {
                let spec = tool.spec();
                ToolDefinition {
                    name: spec.name.to_string(),
                    description: spec.description.to_string(),
                    parameters: spec.parameters_schema.clone(),
                }
            })
            .collect()
    }

    /// Dispatch a tool call by name.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Invalid`] if the tool name is unknown.
    pub async fn dispatch(&self, name: &str, args: Value) -> Result<CustomToolResult, Error> {
        let tools = self.tools.read().await;
        let tool = tools
            .iter()
            .find(|t| t.spec().name == name)
            .ok_or_else(|| Error::Invalid(format!("unknown tool: {name}")))?;
        tool.execute(args).await
    }

    /// Fork N concurrent branches from a base checkpoint and execute commands
    /// in parallel, collecting outputs and cleaning up all branches.
    ///
    /// Returns a vector of (branch_name, result) tuples.
    ///
    /// # Errors
    ///
    /// Returns the first error encountered (best-effort: all branches are cleaned up).
    pub async fn run_parallel_crawl_fanout(
        &self,
        base_ckpt: &str,
        branch_commands: &[(&str, &str)],
    ) -> Result<Vec<(String, Value)>, Error> {
        let mut joinset = JoinSet::new();
        let mut cleanup_names = Vec::new();

        for (branch_name, command) in branch_commands {
            let engine = Arc::clone(&self.engine);
            let base_ckpt = base_ckpt.to_string();
            let branch_name = (*branch_name).to_string();
            let command = (*command).to_string();

            cleanup_names.push(branch_name.clone());
            joinset.spawn(async move {
                // Fork a new sandbox from the checkpoint
                let vcpus = crate::client::DEFAULT_VCPUS;
                let mem_mib = crate::client::DEFAULT_MEM_MIB;

                let sandbox_id = engine
                    .fork_registered_sandbox(&base_ckpt, &branch_name, vcpus, mem_mib)
                    .await?;

                // Run the command
                let outcome = engine.exec_in(&sandbox_id, &command, None, None).await?;

                Ok::<(String, Value), Error>((
                    branch_name,
                    json!({
                        "success": outcome.is_success(),
                        "sandbox_id": sandbox_id,
                        "exit_code": outcome.exit_code,
                        "stdout": outcome.stdout,
                        "stderr": outcome.stderr
                    }),
                ))
            });
        }

        // Collect results
        let mut results = Vec::new();
        let mut first_err: Option<Error> = None;

        while let Some(result) = joinset.join_next().await {
            match result {
                Ok(Ok((branch_name, output))) => {
                    results.push((branch_name, output));
                }
                Ok(Err(err)) => {
                    warn!("branch task failed: {err}");
                    if first_err.is_none() {
                        first_err = Some(err);
                    }
                }
                Err(join_err) => {
                    warn!("branch task panicked/cancelled: {join_err}");
                    if first_err.is_none() {
                        first_err = Some(Error::Process(format!("join error: {join_err}")));
                    }
                }
            }
        }

        // Cleanup all branches
        for name in cleanup_names {
            if let Err(e) = self.engine.destroy_registered_sandbox(&name).await {
                warn!("cleanup destroy of {name} failed: {e}");
            }
        }

        match first_err {
            Some(e) => Err(e),
            None => Ok(results),
        }
    }

    /// Clean up all tracked sandboxes.
    ///
    /// # Errors
    ///
    /// Returns the first error encountered (best-effort: continues on failures).
    pub async fn destroy_all_sandboxes(&self) -> Result<(), Error> {
        self.engine.destroy_all_sandboxes().await
    }
}