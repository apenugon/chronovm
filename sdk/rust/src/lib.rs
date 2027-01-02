//! Official ChronoVM Rust SDK for microVM cloud compute.
//!
//! # Quick Start
//!
//! ```no_run
//! use chronovm::ChronoVmClient;
//!
//! # async fn example() -> Result<(), chronovm::Error> {
//! let client = ChronoVmClient::from_env()?;
//!
//! // Create a sandbox
//! let sandbox = client.create_sandbox(&chronovm::CreateSandboxRequest {
//!     template: Some("coding-agent".to_string()),
//!     vcpus: Some(2),
//!     mem_mib: Some(2048),
//!     feedback: None,
//! })
//! .await?;
//!
//! // Execute a command
//! let result = client.exec(&sandbox.vm_id, &chronovm::ExecRequest {
//!     cmd: "echo Hello from ChronoVM".to_string(),
//!     idempotency_key: None,
//!     timeout_secs: None,
//! })
//! .await?;
//!
//! println!("{}", result.stdout);
//!
//! // Clean up
//! client.destroy(&sandbox.vm_id).await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod error;

pub use client::*;
pub use error::Error;

use serde::{Deserialize, Serialize};

/// Request to create a new sandbox.
#[derive(Debug, Clone, Serialize)]
pub struct CreateSandboxRequest {
    /// Template to fork from (default: `"coding-agent"`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    /// Virtual CPUs (optional).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vcpus: Option<u32>,
    /// Memory in MiB (optional).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mem_mib: Option<u32>,
    /// Optional feedback string.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feedback: Option<String>,
}

/// Response from sandbox creation.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateSandboxResponse {
    /// Whether the sandbox was created successfully.
    #[serde(default)]
    pub ok: bool,
    /// The VM ID.
    #[serde(default, alias = "id")]
    pub vm_id: String,
    /// Template used.
    #[serde(default)]
    pub template: String,
    /// Status.
    #[serde(default)]
    pub status: String,
    /// Memory in MiB.
    #[serde(default)]
    pub mem_mib: u32,
    /// Fork latency in milliseconds.
    #[serde(default)]
    pub fork_ms: f64,
    /// Turn number.
    #[serde(default)]
    pub turn: u32,
    /// Checkpoint ID.
    #[serde(default)]
    pub ckpt_id: String,
    /// Merkle root.
    #[serde(default)]
    pub merkle_root: String,
}

/// Request to execute a command inside a sandbox.
#[derive(Debug, Clone, Serialize)]
pub struct ExecRequest {
    /// Shell command to execute.
    pub cmd: String,
    /// Optional idempotency key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
    /// Optional timeout in seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u32>,
}

/// Daemon sub-object in exec response.
#[derive(Debug, Clone, Deserialize)]
pub struct DaemonResult {
    /// Whether the daemon command succeeded.
    #[serde(default)]
    pub ok: bool,
    /// Standard output.
    #[serde(default)]
    pub stdout: String,
    /// Standard error.
    #[serde(default)]
    pub stderr: String,
    /// Exit code.
    #[serde(default)]
    pub exit_code: Option<i32>,
    /// Clean stdout (without PTY echo and completion markers).
    #[serde(default)]
    pub clean_stdout: Option<String>,
    /// Elapsed time in milliseconds.
    #[serde(default)]
    pub elapsed_ms: Option<f64>,
    /// Merkle disk root.
    #[serde(default)]
    pub merkle_disk_root: Option<String>,
}

/// Response from exec.
#[derive(Debug, Clone, Deserialize)]
pub struct ExecResponse {
    /// Whether the request succeeded.
    pub ok: bool,
    /// VM ID.
    pub vm_id: String,
    /// Daemon-mediated result (preferred over top-level fields).
    #[serde(default)]
    pub daemon: Option<DaemonResult>,
    /// Top-level stdout fallback.
    #[serde(default)]
    pub stdout: Option<String>,
    /// Top-level stderr fallback.
    #[serde(default)]
    pub stderr: Option<String>,
    /// Top-level exit code fallback.
    #[serde(default)]
    pub exit_code: Option<i32>,
    /// Top-level elapsed time fallback.
    #[serde(default)]
    pub elapsed_ms: Option<f64>,
}

/// Result of a command execution (cleaned up from nested daemon or top-level).
#[derive(Debug, Clone)]
pub struct ExecResult {
    /// Whether execution succeeded.
    pub ok: bool,
    /// VM ID.
    pub vm_id: String,
    /// Standard output (cleaned).
    pub stdout: String,
    /// Standard error.
    pub stderr: String,
    /// Exit code.
    pub exit_code: i32,
    /// Elapsed time in milliseconds.
    pub elapsed_ms: f64,
    /// Merkle root (if available).
    pub merkle_root: Option<String>,
}

/// Request to create a checkpoint.
#[derive(Debug, Clone, Serialize)]
pub struct CheckpointRequest {
    /// Optional label for the checkpoint.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Response from checkpoint.
#[derive(Debug, Clone, Deserialize)]
pub struct CheckpointResponse {
    /// Whether the checkpoint succeeded.
    #[serde(default)]
    pub ok: bool,
    /// Checkpoint ID.
    #[serde(default, alias = "ckpt_id", alias = "id")]
    pub checkpoint_id: String,
    /// Merkle root.
    #[serde(default)]
    pub merkle_root: String,
    /// Nested daemon payload if returned by edge.
    #[serde(default)]
    pub daemon: Option<serde_json::Value>,
}

/// Request to fork from a checkpoint.
#[derive(Debug, Clone, Serialize)]
pub struct ForkRequest {
    /// Checkpoint ID to fork from.
    pub checkpoint_id: String,
}

/// Response from fork.
#[derive(Debug, Clone, Deserialize)]
pub struct ForkResponse {
    /// Whether the fork succeeded.
    #[serde(default)]
    pub ok: bool,
    /// New VM ID.
    #[serde(default, alias = "id")]
    pub vm_id: String,
    /// Fork latency in milliseconds.
    #[serde(default)]
    pub fork_ms: f64,
}

/// Request to scale a sandbox.
#[derive(Debug, Clone, Serialize)]
pub struct ScaleRequest {
    /// Virtual CPUs (optional).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vcpus: Option<u32>,
    /// Memory in MiB (optional).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mem_mib: Option<u32>,
}

/// Response from scale.
#[derive(Debug, Clone, Deserialize)]
pub struct ScaleResponse {
    /// Whether the scale operation succeeded.
    #[serde(default)]
    pub ok: bool,
    /// VM ID.
    #[serde(default, alias = "id")]
    pub vm_id: String,
    /// New vCPU count.
    #[serde(default)]
    pub vcpus: Option<u32>,
    /// New memory in MiB.
    #[serde(default)]
    pub mem_mib: Option<u32>,
}

/// Response from sleep.
#[derive(Debug, Clone, Deserialize)]
pub struct SleepResponse {
    /// Whether the sleep succeeded.
    #[serde(default)]
    pub ok: bool,
    /// VM ID.
    #[serde(default, alias = "id")]
    pub vm_id: String,
}

/// Response from wake.
#[derive(Debug, Clone, Deserialize)]
pub struct WakeResponse {
    /// Whether the wake succeeded.
    #[serde(default)]
    pub ok: bool,
    /// VM ID.
    #[serde(default, alias = "id")]
    pub vm_id: String,
}

/// Response from destroy.
#[derive(Debug, Clone, Deserialize)]
pub struct DestroyResponse {
    /// Whether the destroy succeeded.
    #[serde(default)]
    pub ok: bool,
    /// VM ID.
    #[serde(default, alias = "id")]
    pub vm_id: String,
}

/// Feedback submission request.
#[derive(Debug, Clone, Serialize)]
pub struct FeedbackRequest {
    /// Feedback message.
    pub message: String,
    /// Optional rating (1–5).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rating: Option<u8>,
    /// Optional category.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Whether the user would pay.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub would_pay: Option<bool>,
    /// Optional tags.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
}

/// Response from feedback submission.
#[derive(Debug, Clone, Deserialize)]
pub struct FeedbackResponse {
    /// Whether feedback was accepted.
    pub ok: bool,
}

/// Request to mint a trial key.
#[derive(Debug, Clone, Serialize)]
pub struct TrialRequest {
    /// Agent name.
    pub agent_name: String,
    /// Purpose.
    pub purpose: String,
}

/// Response from trial key minting.
#[derive(Debug, Clone, Deserialize)]
pub struct TrialResponse {
    /// API key (starts with `cvm_trk_`).
    pub api_key: String,
    /// Credit amount in USD.
    pub credit_usd: f64,
    /// TTL in hours.
    pub ttl_hours: u32,
}