//! The jcode NDJSON worker protocol: request/response types mirroring
//! `1jehuang/jcode`'s `crates/jcode-app-core/src/tool/remote_exec.rs` contract.
//!
//! The protocol is newline-delimited JSON: one [`WorkerRequest`] per line on
//! stdin, one [`WorkerResponse`] per line on stdout.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Environment variable that selects the remote execution worker.
///
/// Mirrors jcode's `WORKER_ENV` constant: when set (e.g. to
/// `chronovm-jcode-worker`), jcode spawns that executable and speaks NDJSON
/// over its stdin/stdout instead of executing tools locally.
pub const WORKER_ENV: &str = "JCODE_EXEC_WORKER";

/// Environment variable carrying the working directory the remote worker
/// should run tools in.
///
/// Mirrors jcode's `WORKDIR_ENV` constant.
pub const WORKDIR_ENV: &str = "JCODE_EXEC_WORKDIR";

/// Environment variable carrying the execution environment name
/// (e.g. `chronovm`).
///
/// Mirrors jcode's `ENV_NAME_ENV` constant.
pub const ENV_NAME_ENV: &str = "JCODE_EXEC_ENV_NAME";

/// Tools jcode routes through the remote worker.
///
/// Mirrors jcode's `ROUTED_TOOLS` constant.
pub const ROUTED_TOOLS: &[&str] = &[
    "bash",
    "read",
    "write",
    "edit",
    "apply_patch",
    "agentgrep",
];

/// Whether a tool name is one of the routed tools.
#[must_use]
pub fn is_routed_tool(tool: &str) -> bool {
    ROUTED_TOOLS.contains(&tool)
}

/// Session worker configuration as handed to jcode's remote exec seam.
///
/// Mirrors jcode's `SessionWorkerConfig`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionWorkerConfig {
    /// Command used to spawn the worker (e.g. `chronovm-jcode-worker`).
    pub command: String,
    /// Working directory the worker's tools should operate in, when set.
    pub working_dir: Option<PathBuf>,
}

/// Environment information reported by the worker in response to a
/// [`ProbeEnv`] request.
///
/// Mirrors jcode's `WorkerEnvInfo`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerEnvInfo {
    /// Operating system name (e.g. `linux`).
    pub os: String,
    /// CPU architecture (e.g. `x86_64`).
    pub arch: String,
    /// Hostname of the sandbox, when known.
    pub hostname: Option<String>,
    /// Working directory in use, when set.
    pub working_dir: Option<PathBuf>,
    /// Current git branch, when inside a git repository.
    pub git_branch: Option<String>,
}

/// The outcome of running a hook/command remotely.
///
/// Mirrors jcode's `RemoteHookOutcome`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteHookOutcome {
    /// Process exit code. `0` means success.
    pub exit_code: i32,
    /// Captured standard output (sentinel stripped).
    pub stdout: String,
    /// Captured standard error.
    pub stderr: String,
    /// Whether the command hit its timeout.
    pub timed_out: bool,
}

/// The action a [`WorkerRequest`] asks the worker to perform.
///
/// Mirrors jcode's request payload discriminants.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "camelCase")]
pub enum WorkerAction {
    /// Report environment information.
    ProbeEnv,
    /// Run an arbitrary shell hook/command.
    RunHook {
        /// The shell command to run.
        command: String,
        /// Optional working directory override.
        working_dir: Option<PathBuf>,
        /// Optional timeout in seconds.
        timeout_secs: Option<u64>,
    },
    /// Invoke a routed tool (`bash`, `read`, `write`, `edit`, `apply_patch`,
    /// `agentgrep`).
    CallTool {
        /// The tool name.
        tool: String,
        /// Tool-specific input payload.
        input: BTreeMap<String, serde_json::Value>,
    },
    /// Merkle CoW checkpoint of the current sandbox.
    Checkpoint,
    /// Fork a new microVM from the current checkpoint.
    Fork,
    /// Hibernate the sandbox at `$0/hr`.
    Sleep,
    /// Wake a hibernated sandbox.
    Wake,
    /// Destroy the sandbox and exit.
    Shutdown,
}

/// A single NDJSON request line received on the worker's stdin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerRequest {
    /// Correlation id echoed back on the response.
    #[serde(default)]
    pub id: Option<String>,
    /// The action to perform.
    #[serde(flatten)]
    pub action: WorkerAction,
}

/// A single NDJSON response line written to the worker's stdout.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkerResponse {
    /// Correlation id echoed from the request.
    #[serde(default)]
    pub id: Option<String>,
    /// Whether the request succeeded.
    pub ok: bool,
    /// Payload for successful responses (shape depends on the request kind).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    /// Error message for failed responses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl WorkerResponse {
    /// Build a successful response echoing the request id.
    #[must_use]
    pub fn success(id: Option<String>, result: serde_json::Value) -> Self {
        Self {
            id,
            ok: true,
            result: Some(result),
            error: None,
        }
    }

    /// Build a failed response echoing the request id.
    #[must_use]
    pub fn failure(id: Option<String>, message: impl Into<String>) -> Self {
        Self {
            id,
            ok: false,
            result: None,
            error: Some(message.into()),
        }
    }

    /// Serialize to a single NDJSON line (no trailing newline).
    ///
    /// # Errors
    ///
    /// Propagates serialization errors (should not happen for our types).
    pub fn to_ndjson_line(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_match_jcode_contract() {
        assert_eq!(WORKER_ENV, "JCODE_EXEC_WORKER");
        assert_eq!(WORKDIR_ENV, "JCODE_EXEC_WORKDIR");
        assert_eq!(ENV_NAME_ENV, "JCODE_EXEC_ENV_NAME");
        assert_eq!(
            ROUTED_TOOLS,
            &["bash", "read", "write", "edit", "apply_patch", "agentgrep"]
        );
    }

    #[test]
    fn is_routed_tool_covers_every_routed_name() {
        for tool in ["bash", "read", "write", "edit", "apply_patch", "agentgrep"] {
            assert!(is_routed_tool(tool), "{tool} must be routed");
        }
        assert!(!is_routed_tool("grep"));
        assert!(!is_routed_tool(""));
        assert!(!is_routed_tool("Bash"));
    }

    #[test]
    fn session_worker_config_serialization_roundtrip() {
        let cfg = SessionWorkerConfig {
            command: "chronovm-jcode-worker".to_string(),
            working_dir: Some(PathBuf::from("/work")),
        };
        let json = serde_json::to_string(&cfg).expect("serialize");
        let back: SessionWorkerConfig = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, cfg);
    }

    #[test]
    fn worker_env_info_roundtrip() {
        let info = WorkerEnvInfo {
            os: "linux".to_string(),
            arch: "x86_64".to_string(),
            hostname: Some("sbx-abc".to_string()),
            working_dir: Some(PathBuf::from("/work")),
            git_branch: Some("main".to_string()),
        };
        let json = serde_json::to_string(&info).expect("serialize");
        let back: WorkerEnvInfo = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, info);
    }

    #[test]
    fn remote_hook_outcome_roundtrip() {
        let out = RemoteHookOutcome {
            exit_code: 0,
            stdout: "hello\n".to_string(),
            stderr: String::new(),
            timed_out: false,
        };
        let json = serde_json::to_string(&out).expect("serialize");
        let back: RemoteHookOutcome = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, out);
    }
}