// Core Vibe Kanban executor contract: types mirroring BloopAI/vibe-kanban's
// `crates/executors/src/executors/mod.rs`.
use std::collections::BTreeMap;
use std::path::Path;


/// Capability flags advertised by an executor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BaseAgentCapability {
    /// The executor supports forking sessions to arbitrary messages.
    SessionFork,
    /// The executor supports a setup phase.
    SetupHelper,
    /// The executor tracks context token usage.
    ContextUsage,
}

/// Configuration for an executor instance.
#[derive(Debug, Clone)]
pub struct ExecutorConfig {
    /// Command template to invoke (e.g., `"my-agent {prompt}"`).
    pub agent_command: String,
    /// vCPU count for newly created sandboxes.
    pub vcpus: u32,
    /// Memory in MiB for newly created sandboxes.
    pub mem_mib: u32,
    /// Template name for fresh sandboxes.
    pub template: String,
}

impl Default for ExecutorConfig {
    fn default() -> Self {
        Self {
            agent_command: "claude".to_string(),
            vcpus: 4,
            mem_mib: 4096,
            template: "coding-agent".to_string(),
        }
    }
}

/// Environment variables passed to a session.
#[derive(Debug, Clone, Default)]
pub struct ExecutionEnv {
    /// Map of variable name to value.
    pub vars: BTreeMap<String, String>,
}

/// A spawned session: sandbox + checkpoint metadata.
#[derive(Debug, Clone)]
pub struct SpawnedSession {
    /// Session identifier (stable across follow-ups).
    pub session_id: String,
    /// ChronoVM sandbox id.
    pub sandbox_id: String,
    /// Latest checkpoint id after the last exec.
    pub checkpoint_id: String,
    /// Stdout from the agent run.
    pub stdout: String,
    /// Stderr from the agent run.
    pub stderr: String,
    /// Exit code (0 = success).
    pub exit_code: i32,
}

/// The executor contract: synchronous trait for capability discovery and
/// override application; async trait for the lifecycle operations.
#[async_trait::async_trait]
pub trait StandardCodingAgentExecutor: Send + Sync {
    /// Advertise which capabilities this executor supports.
    fn capabilities(&self) -> Vec<BaseAgentCapability>;

    /// Apply config overrides (e.g., template, vcpus, agent_command).
    fn apply_overrides(&mut self, config: &ExecutorConfig);

    /// Spawn a fresh session with the given prompt.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors and reports a missing sandbox id.
    async fn spawn(
        &self,
        current_dir: &Path,
        prompt: &str,
        env: &ExecutionEnv,
    ) -> Result<SpawnedSession, crate::error::ExecutorError>;

    /// Spawn a follow-up turn in an existing session.
    ///
    /// If `reset_to_message_id` is `Some(msg_id)`, forks from that message's
    /// checkpoint; otherwise reuses the session's current sandbox.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors and reports a missing session.
    async fn spawn_follow_up(
        &self,
        current_dir: &Path,
        prompt: &str,
        session_id: &str,
        reset_to_message_id: Option<&str>,
        env: &ExecutionEnv,
    ) -> Result<SpawnedSession, crate::error::ExecutorError>;
}