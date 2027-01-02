//! Desktop action contract types mirroring `vercel-labs/agent-desktop`'s
//! remote action & screenshot/snapshot surface.

use serde::{Deserialize, Serialize};

/// A desktop action to perform inside a ChronoVM microVM, mirroring
/// `vercel-labs/agent-desktop`'s core action surface.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum DesktopAction {
    /// Open a URL in the default browser (Chromium on desktop-agent).
    OpenUrl(String),
    /// Launch a program with arguments.
    LaunchApp {
        /// Program name/path.
        program: String,
        /// Arguments to pass.
        args: Vec<String>,
    },
    /// Run a shell command with an optional working directory.
    RunCommand {
        /// Shell command to execute.
        command: String,
        /// Optional working directory.
        #[serde(default)]
        cwd: Option<String>,
    },
    /// Capture a screenshot and save it to the given path.
    CaptureScreen {
        /// Destination file path inside the VM.
        path: String,
    },
    /// Read a file from the desktop VM.
    ReadFile(String),
    /// Write a file to the desktop VM.
    WriteFile {
        /// Destination file path.
        path: String,
        /// Content to write (UTF-8 text or base64-encoded binary).
        content: String,
    },
}

/// Metadata about a provisioned desktop session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopSessionInfo {
    /// The sandbox (VM) id.
    pub sandbox_id: String,
    /// The template used (e.g. `"desktop-agent"`).
    pub template: String,
    /// vCPU count.
    pub vcpus: u32,
    /// Memory in MiB.
    pub mem_mib: u32,
}

/// Result of executing a desktop action inside a microVM.
#[derive(Debug, Clone)]
pub struct ActionResult {
    /// Standard output (sentinels stripped).
    pub stdout: String,
    /// Standard error.
    pub stderr: String,
    /// Process exit code.
    pub exit_code: i32,
    /// Optional binary payload (e.g. screenshot bytes when the action
    /// captures binary output).
    pub bytes: Option<Vec<u8>>,
}