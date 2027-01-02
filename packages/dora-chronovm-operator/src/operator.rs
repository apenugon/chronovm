//! [`ChronoVmDoraOperator`]: the Dora dataflow operator backed by ChronoVM.
//!
//! Implements the [`AsyncDoraOperator`] trait, handling events on input ports:
//! - `"create_sandbox"` — provision a microVM
//! - `"exec"` — run a shell command
//! - `"write_file"` — write a file (base64 round-trip)
//! - `"read_file"` — read a file (base64 round-trip)
//! - `"checkpoint"` — Merkle CoW snapshot
//! - `"fork"` — create a child VM from a checkpoint
//! - `"sleep"` — hibernate at `$0/hr`
//! - `"wake"` — resume a hibernated VM
//! - `"destroy"` — destroy a VM (idempotent 404)
//!
//! On `DoraEvent::Stop`, automatically destroys all tracked active sandboxes.

use async_trait::async_trait;
use serde_json::{json, Value};
use tracing::{debug, info, warn};

use crate::contract::{AsyncDoraOperator, DoraEvent, DoraOutput, DoraStatus, OperatorError};
use crate::engine::ChronoVmEngine;
use crate::error::Error;

/// Dora operator implementing the [`AsyncDoraOperator`] contract, backed by
/// ChronoVM bare-metal AMD Zen 5 Linux microVMs.
pub struct ChronoVmDoraOperator {
    engine: ChronoVmEngine,
}

impl ChronoVmDoraOperator {
    /// Build an operator with an explicit engine.
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self { engine }
    }

    /// Build an operator from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmEngine::from_env`] errors.
    pub fn from_env() -> Result<Self, Error> {
        Ok(Self {
            engine: ChronoVmEngine::from_env()?,
        })
    }

    /// Build an operator with an explicit API key.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmEngine::from_api_key`] errors.
    pub fn from_api_key(api_key: impl Into<String>) -> Result<Self, Error> {
        Ok(Self {
            engine: ChronoVmEngine::from_api_key(api_key)?,
        })
    }

    /// Accessor for the underlying engine.
    #[must_use]
    pub fn engine(&self) -> &ChronoVmEngine {
        &self.engine
    }
}

#[async_trait]
impl AsyncDoraOperator for ChronoVmDoraOperator {
    async fn on_event(
        &self,
        event: DoraEvent,
    ) -> Result<(DoraStatus, Vec<DoraOutput>), OperatorError> {
        match event {
            DoraEvent::Input { id, payload } => self.handle_input(id, payload).await,
            DoraEvent::InputClosed { id } => {
                debug!("input closed: {id}");
                Ok((DoraStatus::Continue, vec![]))
            }
            DoraEvent::Stop => {
                info!("stop event received, destroying all sandboxes");
                match self.engine.destroy_all_sandboxes().await {
                    Ok(()) => Ok((DoraStatus::Stop, vec![])),
                    Err(e) => {
                        warn!("cleanup destroy_all failed: {e}");
                        Ok((DoraStatus::Stop, vec![]))
                    }
                }
            }
            DoraEvent::Error(msg) => {
                warn!("operator error event: {msg}");
                Ok((DoraStatus::Stop, vec![]))
            }
        }
    }
}

impl ChronoVmDoraOperator {
    /// Dispatch an input event by port id.
    async fn handle_input(
        &self,
        id: String,
        payload: Value,
    ) -> Result<(DoraStatus, Vec<DoraOutput>), OperatorError> {
        match id.as_str() {
            "create_sandbox" => self.handle_create_sandbox(payload).await,
            "exec" => self.handle_exec(payload).await,
            "write_file" => self.handle_write_file(payload).await,
            "read_file" => self.handle_read_file(payload).await,
            "checkpoint" => self.handle_checkpoint(payload).await,
            "fork" => self.handle_fork(payload).await,
            "sleep" => self.handle_sleep(payload).await,
            "wake" => self.handle_wake(payload).await,
            "destroy" => self.handle_destroy(payload).await,
            _ => {
                warn!("unknown input port: {id}");
                Ok((
                    DoraStatus::Continue,
                    vec![DoraOutput {
                        id: "error".to_string(),
                        payload: json!({ "error": format!("unknown port: {id}") }),
                    }],
                ))
            }
        }
    }

    /// Handle `"create_sandbox"` input.
    async fn handle_create_sandbox(
        &self,
        payload: Value,
    ) -> Result<(DoraStatus, Vec<DoraOutput>), OperatorError> {
        let name = match payload.get("name").and_then(|v| v.as_str()) {
            Some(n) => n,
            None => {
                return Ok((
                    DoraStatus::Continue,
                    vec![DoraOutput {
                        id: "error".to_string(),
                        payload: json!({"port": "create_sandbox", "error": "missing 'name'"}),
                    }],
                ))
            }
        };
        let template = payload
            .get("template")
            .and_then(|v| v.as_str())
            .unwrap_or("coding-agent");
        let vcpus = payload.get("vcpus").and_then(|v| v.as_u64()).unwrap_or(2) as u32;
        let mem_mib = payload
            .get("mem_mib")
            .and_then(|v| v.as_u64())
            .unwrap_or(2048) as u32;

        match self
            .engine
            .create_registered_sandbox(name, template, vcpus, mem_mib, true)
            .await
        {
            Ok(sandbox_id) => Ok((
                DoraStatus::Continue,
                vec![DoraOutput {
                    id: "sandbox_created".to_string(),
                    payload: json!({
                        "name": name,
                        "sandbox_id": sandbox_id,
                        "template": template,
                        "vcpus": vcpus,
                        "mem_mib": mem_mib,
                    }),
                }],
            )),
            Err(e) => Ok((
                DoraStatus::Continue,
                vec![DoraOutput {
                    id: "error".to_string(),
                    payload: json!({
                        "port": "create_sandbox",
                        "error": e.to_string(),
                    }),
                }],
            )),
        }
    }

    /// Handle `"exec"` input.
    async fn handle_exec(
        &self,
        payload: Value,
    ) -> Result<(DoraStatus, Vec<DoraOutput>), OperatorError> {
        let sandbox = match payload.get("sandbox").and_then(|v| v.as_str()) {
            Some(s) => s,
            None => {
                return Ok((
                    DoraStatus::Continue,
                    vec![DoraOutput {
                        id: "error".to_string(),
                        payload: json!({"port": "exec", "error": "missing 'sandbox'"}),
                    }],
                ))
            }
        };
        let command = match payload.get("command").and_then(|v| v.as_str()) {
            Some(c) => c,
            None => {
                return Ok((
                    DoraStatus::Continue,
                    vec![DoraOutput {
                        id: "error".to_string(),
                        payload: json!({"port": "exec", "error": "missing 'command'"}),
                    }],
                ))
            }
        };
        let cwd = payload.get("cwd").and_then(|v| v.as_str());
        let timeout_secs = payload.get("timeout_secs").and_then(|v| v.as_u64());

        let sandbox_id = self.engine.resolve_sandbox_id(sandbox).await;

        match self
            .engine
            .exec_in(&sandbox_id, command, cwd, timeout_secs)
            .await
        {
            Ok(outcome) => Ok((
                DoraStatus::Continue,
                vec![DoraOutput {
                    id: "exec_result".to_string(),
                    payload: json!({
                        "sandbox": sandbox,
                        "command": command,
                        "exit_code": outcome.exit_code,
                        "stdout": outcome.stdout,
                        "stderr": outcome.stderr,
                    }),
                }],
            )),
            Err(e) => Ok((
                DoraStatus::Continue,
                vec![DoraOutput {
                    id: "error".to_string(),
                    payload: json!({
                        "port": "exec",
                        "error": e.to_string(),
                    }),
                }],
            )),
        }
    }

    /// Handle `"write_file"` input.
    async fn handle_write_file(
        &self,
        payload: Value,
    ) -> Result<(DoraStatus, Vec<DoraOutput>), OperatorError> {
        let sandbox = match payload.get("sandbox").and_then(|v| v.as_str()) {
            Some(s) => s,
            None => {
                return Ok((
                    DoraStatus::Continue,
                    vec![DoraOutput {
                        id: "error".to_string(),
                        payload: json!({"port": "write_file", "error": "missing 'sandbox'"}),
                    }],
                ))
            }
        };
        let path = match payload.get("path").and_then(|v| v.as_str()) {
            Some(p) => p,
            None => {
                return Ok((
                    DoraStatus::Continue,
                    vec![DoraOutput {
                        id: "error".to_string(),
                        payload: json!({"port": "write_file", "error": "missing 'path'"}),
                    }],
                ))
            }
        };
        let content = match payload.get("content").and_then(|v| v.as_str()) {
            Some(s) => s.as_bytes().to_vec(),
            None => {
                return Ok((
                    DoraStatus::Continue,
                    vec![DoraOutput {
                        id: "error".to_string(),
                        payload: json!({"port": "write_file", "error": "missing 'content'"}),
                    }],
                ))
            }
        };

        let sandbox_id = self.engine.resolve_sandbox_id(sandbox).await;

        match self
            .engine
            .write_file(&sandbox_id, path, &content, None)
            .await
        {
            Ok(()) => Ok((
                DoraStatus::Continue,
                vec![DoraOutput {
                    id: "file_written".to_string(),
                    payload: json!({
                        "sandbox": sandbox,
                        "path": path,
                        "bytes": content.len(),
                    }),
                }],
            )),
            Err(e) => Ok((
                DoraStatus::Continue,
                vec![DoraOutput {
                    id: "error".to_string(),
                    payload: json!({
                        "port": "write_file",
                        "error": e.to_string(),
                    }),
                }],
            )),
        }
    }

    /// Handle `"read_file"` input.
    async fn handle_read_file(
        &self,
        payload: Value,
    ) -> Result<(DoraStatus, Vec<DoraOutput>), OperatorError> {
        let sandbox = match payload.get("sandbox").and_then(|v| v.as_str()) {
            Some(s) => s,
            None => {
                return Ok((
                    DoraStatus::Continue,
                    vec![DoraOutput {
                        id: "error".to_string(),
                        payload: json!({"port": "read_file", "error": "missing 'sandbox'"}),
                    }],
                ))
            }
        };
        let path = match payload.get("path").and_then(|v| v.as_str()) {
            Some(p) => p,
            None => {
                return Ok((
                    DoraStatus::Continue,
                    vec![DoraOutput {
                        id: "error".to_string(),
                        payload: json!({"port": "read_file", "error": "missing 'path'"}),
                    }],
                ))
            }
        };

        let sandbox_id = self.engine.resolve_sandbox_id(sandbox).await;

        match self.engine.read_file(&sandbox_id, path, None).await {
            Ok(bytes) => {
                let text = String::from_utf8_lossy(&bytes);
                Ok((
                    DoraStatus::Continue,
                    vec![DoraOutput {
                        id: "file_content".to_string(),
                        payload: json!({
                            "sandbox": sandbox,
                            "path": path,
                            "bytes": bytes,
                            "text": text,
                        }),
                    }],
                ))
            }
            Err(e) => Ok((
                DoraStatus::Continue,
                vec![DoraOutput {
                    id: "error".to_string(),
                    payload: json!({
                        "port": "read_file",
                        "error": e.to_string(),
                    }),
                }],
            )),
        }
    }

    /// Handle `"checkpoint"` input.
    async fn handle_checkpoint(
        &self,
        payload: Value,
    ) -> Result<(DoraStatus, Vec<DoraOutput>), OperatorError> {
        let sandbox = match payload.get("sandbox").and_then(|v| v.as_str()) {
            Some(s) => s,
            None => {
                return Ok((
                    DoraStatus::Continue,
                    vec![DoraOutput {
                        id: "error".to_string(),
                        payload: json!({"port": "checkpoint", "error": "missing 'sandbox'"}),
                    }],
                ))
            }
        };

        let sandbox_id = self.engine.resolve_sandbox_id(sandbox).await;

        match self.engine.checkpoint_sandbox(&sandbox_id).await {
            Ok(ckpt_id) => Ok((
                DoraStatus::Continue,
                vec![DoraOutput {
                    id: "checkpoint_created".to_string(),
                    payload: json!({
                        "sandbox": sandbox,
                        "checkpoint_id": ckpt_id,
                    }),
                }],
            )),
            Err(e) => Ok((
                DoraStatus::Continue,
                vec![DoraOutput {
                    id: "error".to_string(),
                    payload: json!({
                        "port": "checkpoint",
                        "error": e.to_string(),
                    }),
                }],
            )),
        }
    }

    /// Handle `"fork"` input.
    async fn handle_fork(
        &self,
        payload: Value,
    ) -> Result<(DoraStatus, Vec<DoraOutput>), OperatorError> {
        let name = match payload.get("name").and_then(|v| v.as_str()) {
            Some(n) => n,
            None => {
                return Ok((
                    DoraStatus::Continue,
                    vec![DoraOutput {
                        id: "error".to_string(),
                        payload: json!({"port": "fork", "error": "missing 'name'"}),
                    }],
                ))
            }
        };
        let checkpoint_id = match payload.get("checkpoint_id").and_then(|v| v.as_str()) {
            Some(c) => c,
            None => {
                return Ok((
                    DoraStatus::Continue,
                    vec![DoraOutput {
                        id: "error".to_string(),
                        payload: json!({"port": "fork", "error": "missing 'checkpoint_id'"}),
                    }],
                ))
            }
        };

        match self
            .engine
            .create_registered_sandbox(name, checkpoint_id, 2, 2048, true)
            .await
        {
            Ok(sandbox_id) => Ok((
                DoraStatus::Continue,
                vec![DoraOutput {
                    id: "sandbox_forked".to_string(),
                    payload: json!({
                        "name": name,
                        "sandbox_id": sandbox_id,
                        "checkpoint_id": checkpoint_id,
                    }),
                }],
            )),
            Err(e) => Ok((
                DoraStatus::Continue,
                vec![DoraOutput {
                    id: "error".to_string(),
                    payload: json!({
                        "port": "fork",
                        "error": e.to_string(),
                    }),
                }],
            )),
        }
    }

    /// Handle `"sleep"` input.
    async fn handle_sleep(
        &self,
        payload: Value,
    ) -> Result<(DoraStatus, Vec<DoraOutput>), OperatorError> {
        let sandbox = match payload.get("sandbox").and_then(|v| v.as_str()) {
            Some(s) => s,
            None => {
                return Ok((
                    DoraStatus::Continue,
                    vec![DoraOutput {
                        id: "error".to_string(),
                        payload: json!({"port": "sleep", "error": "missing 'sandbox'"}),
                    }],
                ))
            }
        };

        let sandbox_id = self.engine.resolve_sandbox_id(sandbox).await;

        match self.engine.sleep_sandbox(&sandbox_id).await {
            Ok(()) => Ok((
                DoraStatus::Continue,
                vec![DoraOutput {
                    id: "sandbox_slept".to_string(),
                    payload: json!({
                        "sandbox": sandbox,
                        "state": "sleeping",
                    }),
                }],
            )),
            Err(e) => Ok((
                DoraStatus::Continue,
                vec![DoraOutput {
                    id: "error".to_string(),
                    payload: json!({
                        "port": "sleep",
                        "error": e.to_string(),
                    }),
                }],
            )),
        }
    }

    /// Handle `"wake"` input.
    async fn handle_wake(
        &self,
        payload: Value,
    ) -> Result<(DoraStatus, Vec<DoraOutput>), OperatorError> {
        let sandbox = match payload.get("sandbox").and_then(|v| v.as_str()) {
            Some(s) => s,
            None => {
                return Ok((
                    DoraStatus::Continue,
                    vec![DoraOutput {
                        id: "error".to_string(),
                        payload: json!({"port": "wake", "error": "missing 'sandbox'"}),
                    }],
                ))
            }
        };

        let sandbox_id = self.engine.resolve_sandbox_id(sandbox).await;

        match self.engine.wake_sandbox(&sandbox_id).await {
            Ok(()) => Ok((
                DoraStatus::Continue,
                vec![DoraOutput {
                    id: "sandbox_woken".to_string(),
                    payload: json!({
                        "sandbox": sandbox,
                        "state": "ready",
                    }),
                }],
            )),
            Err(e) => Ok((
                DoraStatus::Continue,
                vec![DoraOutput {
                    id: "error".to_string(),
                    payload: json!({
                        "port": "wake",
                        "error": e.to_string(),
                    }),
                }],
            )),
        }
    }

    /// Handle `"destroy"` input (idempotent: 404 is Ok).
    async fn handle_destroy(
        &self,
        payload: Value,
    ) -> Result<(DoraStatus, Vec<DoraOutput>), OperatorError> {
        let sandbox = match payload.get("sandbox").and_then(|v| v.as_str()) {
            Some(s) => s,
            None => {
                return Ok((
                    DoraStatus::Continue,
                    vec![DoraOutput {
                        id: "error".to_string(),
                        payload: json!({"port": "destroy", "error": "missing 'sandbox'"}),
                    }],
                ))
            }
        };

        match self.engine.destroy_registered_sandbox(sandbox).await {
            Ok(()) => Ok((
                DoraStatus::Continue,
                vec![DoraOutput {
                    id: "sandbox_destroyed".to_string(),
                    payload: json!({
                        "sandbox": sandbox,
                        "state": "destroyed",
                    }),
                }],
            )),
            Err(e) => Ok((
                DoraStatus::Continue,
                vec![DoraOutput {
                    id: "error".to_string(),
                    payload: json!({
                        "port": "destroy",
                        "error": e.to_string(),
                    }),
                }],
            )),
        }
    }
}