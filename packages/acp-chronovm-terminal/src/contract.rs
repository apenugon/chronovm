//! The upstream Agent Client Protocol client-side contract, re-declared
//! inline to avoid pulling in the whole
//! [`agentclientprotocol/agent-client-protocol`] workspace.
//!
//! Mirrors `agent-client-protocol-schema/src/v1/client.rs`:
//! [`WriteTextFileRequest`], [`ReadTextFileRequest`],
//! [`CreateTerminalRequest`], [`TerminalOutputRequest`],
//! [`WaitForTerminalExitRequest`], [`KillTerminalRequest`],
//! [`ReleaseTerminalRequest`], the [`AgentRequest`] enum, the
//! [`ClientResponse`] enum and the [`AcpClientHandler`] trait.

use std::collections::BTreeMap;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

/// Stable identifier for this handler implementation family.
pub const CHRONOVM_ACP_HANDLER_NAME: &str = "chronovm-acp-terminal";

/// Stable name reported by [`ChronoVmAcpClient`].
#[must_use]
pub fn acp_handler_name() -> &'static str {
    CHRONOVM_ACP_HANDLER_NAME
}

/// Write `content` to `path` inside the session sandbox.
///
/// Mirrors upstream `WriteTextFileRequest`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WriteTextFileRequest {
    /// ACP session identifier.
    pub session_id: String,
    /// Absolute (or session-relative) path to write.
    pub path: String,
    /// Full UTF-8 file content.
    pub content: String,
}

/// Empty response for a successful write.
///
/// Mirrors upstream `WriteTextFileResponse`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WriteTextFileResponse {}

/// Read `path` from the session sandbox.
///
/// Mirrors upstream `ReadTextFileRequest`. `line` is a 1-based start line;
/// `limit` caps how many lines are returned. `None` = whole file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadTextFileRequest {
    /// ACP session identifier.
    pub session_id: String,
    /// Path to read.
    pub path: String,
    /// 1-based start line (inclusive). `None` = start of file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    /// Maximum number of lines to return. `None` = rest of file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// File content (optionally line-sliced) returned by a read.
///
/// Mirrors upstream `ReadTextFileResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadTextFileResponse {
    /// The (sliced) file content.
    pub content: String,
}

/// Spawn a terminal running `command args` inside the session sandbox.
///
/// Mirrors upstream `CreateTerminalRequest`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateTerminalRequest {
    /// ACP session identifier.
    pub session_id: String,
    /// Program to run.
    pub command: String,
    /// argv[1..] passed to `command`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// Extra environment variables (sorted deterministically on render).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// Working directory for the terminal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Cap on how many output bytes are buffered / returned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_byte_limit: Option<u64>,
}

/// Handle for a spawned terminal.
///
/// Mirrors upstream `CreateTerminalResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateTerminalResponse {
    /// Opaque terminal id (this crate: the in-VM process id).
    pub terminal_id: String,
}

/// Poll buffered output of a terminal.
///
/// Mirrors upstream `TerminalOutputRequest`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalOutputRequest {
    /// ACP session identifier.
    pub session_id: String,
    /// Terminal id from [`CreateTerminalResponse`].
    pub terminal_id: String,
}

/// Buffered output snapshot.
///
/// Mirrors upstream `TerminalOutputResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalOutputResponse {
    /// Captured stdout+stderr bytes (after `output_byte_limit` truncation).
    pub output: String,
    /// Whether the buffer was truncated to the limit.
    pub truncated: bool,
    /// Exit status, when the process has already exited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_status: Option<i32>,
}

/// Block until a terminal's process exits.
///
/// Mirrors upstream `WaitForTerminalExitRequest`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitForTerminalExitRequest {
    /// ACP session identifier.
    pub session_id: String,
    /// Terminal id from [`CreateTerminalResponse`].
    pub terminal_id: String,
}

/// Final exit information.
///
/// Mirrors upstream `WaitForTerminalExitResponse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaitForTerminalExitResponse {
    /// Process exit code (when terminated normally).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// Terminating signal number (when killed by a signal).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<String>,
}

/// Kill a terminal's process.
///
/// Mirrors upstream `KillTerminalRequest`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KillTerminalRequest {
    /// ACP session identifier.
    pub session_id: String,
    /// Terminal id from [`CreateTerminalResponse`].
    pub terminal_id: String,
}

/// Empty response for a successful kill.
///
/// Mirrors upstream `KillTerminalResponse`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KillTerminalResponse {}

/// Release terminal-side resources (buffer, pty) without killing the
/// process.
///
/// Mirrors upstream `ReleaseTerminalRequest`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseTerminalRequest {
    /// ACP session identifier.
    pub session_id: String,
    /// Terminal id from [`CreateTerminalResponse`].
    pub terminal_id: String,
}

/// Empty response for a successful release.
///
/// Mirrors upstream `ReleaseTerminalResponse`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseTerminalResponse {}

/// The client-side `AgentRequest` enum this dispatcher handles.
///
/// Tagged by a `method`-style discriminator mirroring upstream's
/// `#[serde(tag = "method")]`-style RPC envelope (variant naming follows
/// the upstream request types).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "camelCase")]
pub enum AgentRequest {
    /// [`WriteTextFileRequest`] (`session/update`-adjacent fs write).
    #[serde(rename = "fs/writeTextFile")]
    WriteTextFile(WriteTextFileRequest),
    /// [`ReadTextFileRequest`].
    #[serde(rename = "fs/readTextFile")]
    ReadTextFile(ReadTextFileRequest),
    /// [`CreateTerminalRequest`].
    #[serde(rename = "terminal/create")]
    CreateTerminal(CreateTerminalRequest),
    /// [`TerminalOutputRequest`].
    #[serde(rename = "terminal/output")]
    TerminalOutput(TerminalOutputRequest),
    /// [`WaitForTerminalExitRequest`].
    #[serde(rename = "terminal/waitForExit")]
    WaitForTerminalExit(WaitForTerminalExitRequest),
    /// [`KillTerminalRequest`].
    #[serde(rename = "terminal/kill")]
    KillTerminal(KillTerminalRequest),
    /// [`ReleaseTerminalRequest`].
    #[serde(rename = "terminal/release")]
    ReleaseTerminal(ReleaseTerminalRequest),
}

/// The client-side `ClientResponse` enum: one variant per handled request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "camelCase")]
pub enum ClientResponse {
    /// Response to [`AgentRequest::WriteTextFile`].
    #[serde(rename = "fs/writeTextFile")]
    WriteTextFile(WriteTextFileResponse),
    /// Response to [`AgentRequest::ReadTextFile`].
    #[serde(rename = "fs/readTextFile")]
    ReadTextFile(ReadTextFileResponse),
    /// Response to [`AgentRequest::CreateTerminal`].
    #[serde(rename = "terminal/create")]
    CreateTerminal(CreateTerminalResponse),
    /// Response to [`AgentRequest::TerminalOutput`].
    #[serde(rename = "terminal/output")]
    TerminalOutput(TerminalOutputResponse),
    /// Response to [`AgentRequest::WaitForTerminalExit`].
    #[serde(rename = "terminal/waitForExit")]
    WaitForTerminalExit(WaitForTerminalExitResponse),
    /// Response to [`AgentRequest::KillTerminal`].
    #[serde(rename = "terminal/kill")]
    KillTerminal(KillTerminalResponse),
    /// Response to [`AgentRequest::ReleaseTerminal`].
    #[serde(rename = "terminal/release")]
    ReleaseTerminal(ReleaseTerminalResponse),
}

/// The upstream `AcpClientHandler` trait, re-declared inline: dispatch a
/// client-side [`AgentRequest`] to the backend and produce a
/// [`ClientResponse`].
#[async_trait]
pub trait AcpClientHandler: Send + Sync {
    /// Handle one [`AgentRequest`], mapping it to a [`ClientResponse`].
    ///
    /// # Errors
    ///
    /// Propagates backend / validation / transport errors.
    async fn handle_request(
        &self,
        req: AgentRequest,
    ) -> Result<ClientResponse, crate::error::Error>;
}

/// Validate that a session id is non-blank, returning a trimmed copy.
///
/// # Errors
///
/// Returns [`crate::error::Error::InvalidRequest`] when blank.
pub fn validate_session_id(raw: &str) -> Result<String, crate::error::Error> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(crate::error::Error::InvalidRequest(
            "agent request has blank session_id".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_request_write_text_file_serde_roundtrip() {
        let req = AgentRequest::WriteTextFile(WriteTextFileRequest {
            session_id: "s1".into(),
            path: "/work/a.txt".into(),
            content: "hello\n".into(),
        });
        let json = serde_json::to_string(&req).expect("serialize");
        assert!(json.contains("fs/writeTextFile"), "json: {json}");
        let back: AgentRequest = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, req);
    }

    #[test]
    fn agent_request_read_text_file_skips_none_line_fields() {
        let req = ReadTextFileRequest {
            session_id: "s1".into(),
            path: "/a".into(),
            line: None,
            limit: None,
        };
        let json = serde_json::to_string(&req).expect("serialize");
        assert!(!json.contains("\"line\""), "json: {json}");
        assert!(!json.contains("\"limit\""), "json: {json}");
    }

    #[test]
    fn agent_request_create_terminal_full_serde() {
        let mut env = BTreeMap::new();
        env.insert("RUST_LOG".to_string(), "debug".to_string());
        let req = CreateTerminalRequest {
            session_id: "s1".into(),
            command: "cargo".into(),
            args: vec!["test".into()],
            env,
            cwd: Some("/work".into()),
            output_byte_limit: Some(1024),
        };
        let json = serde_json::to_string(&req).expect("serialize");
        let back: CreateTerminalRequest = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, req);
    }

    #[test]
    fn agent_request_tag_variants_are_stable() {
        let req = AgentRequest::KillTerminal(KillTerminalRequest {
            session_id: "s1".into(),
            terminal_id: "t1".into(),
        });
        let json = serde_json::to_string(&req).expect("serialize");
        assert!(json.contains("terminal/kill"), "json: {json}");
    }

    #[test]
    fn validate_session_id_trims_and_rejects_blank() {
        assert_eq!(validate_session_id("  s1  ").expect("valid"), "s1");
        assert!(validate_session_id("  \t ").is_err());
    }
}