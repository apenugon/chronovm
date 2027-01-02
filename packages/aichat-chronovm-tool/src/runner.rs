//! [`ChronoVmAiChatRunner`]: executes tool calls against ChronoVM Edge,
//! implementing aichat's `llm-functions` contract.

use std::sync::Arc;

use base64::Engine;
use serde_json::{json, Value};

use crate::client::encode_base64;
use crate::declarations::function_declarations;
use crate::engine::ChronoVmEngine;
use crate::error::Error;

/// The ChronoVM tool runner implementing aichat's `llm-functions` contract.
///
/// Holds a shared [`ChronoVmEngine`] and exposes [`ChronoVmAiChatRunner::execute_tool`]
/// to run any of the 9 tools given their name and JSON arguments.
pub struct ChronoVmAiChatRunner {
    engine: Arc<ChronoVmEngine>,
}

impl ChronoVmAiChatRunner {
    /// Build a runner with an explicit engine.
    #[must_use]
    pub fn new(engine: Arc<ChronoVmEngine>) -> Self {
        Self { engine }
    }

    /// Build a runner from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates engine setup errors.
    pub fn from_env() -> Result<Self, Error> {
        Ok(Self {
            engine: Arc::new(ChronoVmEngine::from_env()?),
        })
    }

    /// Build a runner with an explicit API key.
    ///
    /// # Errors
    ///
    /// Propagates engine setup errors.
    pub fn from_api_key(api_key: impl Into<String>) -> Result<Self, Error> {
        Ok(Self {
            engine: Arc::new(ChronoVmEngine::from_api_key(api_key)?),
        })
    }

    /// Export all 9 function declarations.
    #[must_use]
    pub fn declarations() -> Vec<crate::declarations::FunctionDeclaration> {
        function_declarations()
    }

    /// Execute a tool by name with JSON arguments.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] variants for:
    /// - Unknown tool name
    /// - Invalid JSON arguments
    /// - ChronoVM HTTP/decode errors
    /// - Process failures (non-zero exit, timeouts)
    pub async fn execute_tool(&self, name: &str, json_args: &str) -> Result<Value, Error> {
        match name {
            "chronovm_create_sandbox" => self.execute_create_sandbox(json_args).await,
            "chronovm_exec" => self.execute_exec(json_args).await,
            "chronovm_write_file" => self.execute_write_file(json_args).await,
            "chronovm_read_file" => self.execute_read_file(json_args).await,
            "chronovm_checkpoint" => self.execute_checkpoint(json_args).await,
            "chronovm_fork" => self.execute_fork(json_args).await,
            "chronovm_sleep" => self.execute_sleep(json_args).await,
            "chronovm_wake" => self.execute_wake(json_args).await,
            "chronovm_destroy" => self.execute_destroy(json_args).await,
            _ => Err(Error::Invalid(format!(
                "unknown tool: {name} (expected one of: {})",
                Self::tool_names().join(", ")
            ))),
        }
    }

    /// List all 9 tool names.
    #[must_use]
    pub fn tool_names() -> Vec<&'static str> {
        vec![
            "chronovm_create_sandbox",
            "chronovm_exec",
            "chronovm_write_file",
            "chronovm_read_file",
            "chronovm_checkpoint",
            "chronovm_fork",
            "chronovm_sleep",
            "chronovm_wake",
            "chronovm_destroy",
        ]
    }

    async fn execute_create_sandbox(&self, json_args: &str) -> Result<Value, Error> {
        let obj: Value = serde_json::from_str(json_args)?;
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::Invalid("missing required field: name".to_string()))?;

        let template = obj
            .get("template")
            .and_then(Value::as_str)
            .unwrap_or("coding-agent");
        let vcpus = obj
            .get("vcpus")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(2);
        let mem_mib = obj
            .get("mem_mib")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(2048);

        let sandbox_id = self
            .engine
            .create_registered_sandbox(name, template, vcpus, mem_mib)
            .await?;

        Ok(json!({
            "name": name,
            "sandbox_id": sandbox_id,
            "success": true
        }))
    }

    async fn execute_exec(&self, json_args: &str) -> Result<Value, Error> {
        let obj: Value = serde_json::from_str(json_args)?;
        let sandbox_name = obj
            .get("sandbox_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::Invalid("missing required field: sandbox_id".to_string()))?;

        let command = obj
            .get("command")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::Invalid("missing required field: command".to_string()))?;

        let cwd = obj.get("cwd").and_then(Value::as_str).map(str::trim);

        let timeout_secs = obj.get("timeout_secs").and_then(Value::as_u64).filter(|&v| v > 0);

        let sandbox_id = self.engine.resolve_sandbox_id(sandbox_name).await;

        let outcome = self
            .engine
            .exec_in(&sandbox_id, command, cwd, timeout_secs)
            .await?;

        Ok(json!({
            "sandbox_id": sandbox_id,
            "stdout": outcome.stdout,
            "stderr": outcome.stderr,
            "exit_code": outcome.exit_code,
            "success": outcome.is_success()
        }))
    }

    async fn execute_write_file(&self, json_args: &str) -> Result<Value, Error> {
        let obj: Value = serde_json::from_str(json_args)?;
        let sandbox_name = obj
            .get("sandbox_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::Invalid("missing required field: sandbox_id".to_string()))?;

        let path = obj
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::Invalid("missing required field: path".to_string()))?;

        let content_b64 = obj
            .get("content_b64")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::Invalid("missing required field: content_b64".to_string()))?;

        let content = base64::engine::general_purpose::STANDARD
            .decode(content_b64)
            .map_err(|e| Error::Invalid(format!("invalid base64 payload: {e}")))?;

        let sandbox_id = self.engine.resolve_sandbox_id(sandbox_name).await;

        self.engine
            .write_file_bytes(&sandbox_id, path, &content, None)
            .await?;

        Ok(json!({
            "sandbox_id": sandbox_id,
            "path": path,
            "bytes_written": content.len(),
            "success": true
        }))
    }

    async fn execute_read_file(&self, json_args: &str) -> Result<Value, Error> {
        let obj: Value = serde_json::from_str(json_args)?;
        let sandbox_name = obj
            .get("sandbox_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::Invalid("missing required field: sandbox_id".to_string()))?;

        let path = obj
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::Invalid("missing required field: path".to_string()))?;

        let sandbox_id = self.engine.resolve_sandbox_id(sandbox_name).await;

        let content = self
            .engine
            .read_file_bytes(&sandbox_id, path, None)
            .await?;

        let content_b64 = encode_base64(&content);

        Ok(json!({
            "sandbox_id": sandbox_id,
            "path": path,
            "content_b64": content_b64,
            "bytes_read": content.len(),
            "success": true
        }))
    }

    async fn execute_checkpoint(&self, json_args: &str) -> Result<Value, Error> {
        let obj: Value = serde_json::from_str(json_args)?;
        let sandbox_name = obj
            .get("sandbox_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::Invalid("missing required field: sandbox_id".to_string()))?;

        let sandbox_id = self.engine.resolve_sandbox_id(sandbox_name).await;

        let ckpt_id = self.engine.checkpoint_sandbox(&sandbox_id).await?;

        Ok(json!({
            "sandbox_id": sandbox_id,
            "ckpt_id": ckpt_id,
            "success": true
        }))
    }

    async fn execute_fork(&self, json_args: &str) -> Result<Value, Error> {
        let obj: Value = serde_json::from_str(json_args)?;
        let ckpt_id = obj
            .get("ckpt_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::Invalid("missing required field: ckpt_id".to_string()))?;

        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(ckpt_id);

        let vcpus = obj
            .get("vcpus")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(2);
        let mem_mib = obj
            .get("mem_mib")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(2048);

        let forked_sandbox_id = self.engine.fork_sandbox(ckpt_id, vcpus, mem_mib).await?;

        // Register the fork under its logical name so subsequent tool calls can reference it by name.
        if name != ckpt_id {
            self.engine
                .register_sandbox(name, forked_sandbox_id.clone())
                .await;
        }

        Ok(json!({
            "ckpt_id": ckpt_id,
            "name": name,
            "sandbox_id": forked_sandbox_id,
            "success": true
        }))
    }

    async fn execute_sleep(&self, json_args: &str) -> Result<Value, Error> {
        let obj: Value = serde_json::from_str(json_args)?;
        let sandbox_name = obj
            .get("sandbox_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::Invalid("missing required field: sandbox_id".to_string()))?;

        let sandbox_id = self.engine.resolve_sandbox_id(sandbox_name).await;

        self.engine.sleep_sandbox(&sandbox_id).await?;

        Ok(json!({
            "sandbox_id": sandbox_id,
            "state": "sleeping",
            "success": true
        }))
    }

    async fn execute_wake(&self, json_args: &str) -> Result<Value, Error> {
        let obj: Value = serde_json::from_str(json_args)?;
        let sandbox_name = obj
            .get("sandbox_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::Invalid("missing required field: sandbox_id".to_string()))?;

        let sandbox_id = self.engine.resolve_sandbox_id(sandbox_name).await;

        self.engine.wake_sandbox(&sandbox_id).await?;

        Ok(json!({
            "sandbox_id": sandbox_id,
            "state": "running",
            "success": true
        }))
    }

    async fn execute_destroy(&self, json_args: &str) -> Result<Value, Error> {
        let obj: Value = serde_json::from_str(json_args)?;
        let sandbox_name = obj
            .get("sandbox_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::Invalid("missing required field: sandbox_id".to_string()))?;

        let sandbox_id = self.engine.resolve_sandbox_id(sandbox_name).await;

        // Treat 404 as idempotent success (handled by engine.destroy_sandbox)
        self.engine.destroy_sandbox(&sandbox_id).await?;

        // Unregister from tracking
        let _ = self.engine.unregister_take_sandbox(sandbox_name).await;

        Ok(json!({
            "sandbox_id": sandbox_id,
            "success": true
        }))
    }
}