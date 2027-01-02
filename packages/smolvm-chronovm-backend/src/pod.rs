//! OCI process spec types mirroring `smol-machines/smolvm`'s `PodBackend`
//! trait contract from `crates/smolvm-shim/src/backend.rs`.

use serde::{Deserialize, Serialize};

/// Standard I/O configuration for a pod or exec process.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Stdio {
    /// Path to stdin (host filesystem).
    pub stdin: String,
    /// Path to stdout (host filesystem).
    pub stdout: String,
    /// Path to stderr (host filesystem).
    pub stderr: String,
    /// Whether to allocate a pseudo-terminal.
    pub terminal: bool,
}

/// OCI process specification for a container or exec.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessSpec {
    /// Path to the OCI bundle directory.
    pub bundle: String,
    /// Path to the root filesystem.
    pub rootfs: String,
    /// I/O redirection configuration.
    pub stdio: Stdio,
    /// Optional JSON-encoded OCI exec spec (`{"args": [...], "cwd": "...",
    /// "env": [...]}`). When `None`, falls back to a default command.
    pub exec_spec: Option<Vec<u8>>,
}

/// Process exit information.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ExitInfo {
    /// Exit status code.
    pub status: u32,
    /// Wall-clock time of exit (nanoseconds since Unix epoch).
    pub exited_at_ns: i64,
    /// Whether the process was killed by OOM.
    pub oom: bool,
}

/// Parsed OCI exec spec from the JSON payload in [`ProcessSpec::exec_spec`].
#[derive(Debug, Clone, Deserialize)]
pub struct ExecSpec {
    /// Command arguments (first element is the program).
    pub args: Vec<String>,
    /// Working directory (optional).
    #[serde(default)]
    pub cwd: Option<String>,
    /// Environment variables as `KEY=VALUE` pairs (optional).
    #[serde(default)]
    pub env: Vec<String>,
}

impl ProcessSpec {
    /// Attempt to parse the `exec_spec` JSON bytes into an [`ExecSpec`].
    ///
    /// Returns `Ok(None)` when `exec_spec` is `None`.
    ///
    /// # Errors
    ///
    /// Returns [`crate::error::ChronoVmError::ExecSpecParse`] when the JSON
    /// is malformed.
    pub fn parse_exec_spec(&self) -> Result<Option<ExecSpec>, crate::error::ChronoVmError> {
        match self.exec_spec.as_ref() {
            None => Ok(None),
            Some(bytes) => {
                let spec: ExecSpec = serde_json::from_slice(bytes).map_err(|e| {
                    crate::error::ChronoVmError::ExecSpecParse(e.to_string())
                })?;
                Ok(Some(spec))
            }
        }
    }

    /// Render a shell command from the parsed exec spec. Falls back to a
    /// default command (`/bin/sh -c 'echo default'`) when no exec_spec is
    /// present.
    ///
    /// The command is shell-quoted to handle spaces, special characters, etc.
    ///
    /// # Errors
    ///
    /// Propagates [`Self::parse_exec_spec`] errors.
    pub fn render_command(&self) -> Result<String, crate::error::ChronoVmError> {
        match self.parse_exec_spec()? {
            Some(spec) if !spec.args.is_empty() => {
                let mut parts: Vec<String> = Vec::with_capacity(spec.args.len());
                for arg in &spec.args {
                    parts.push(crate::client::shell_quote(arg));
                }
                Ok(parts.join(" "))
            }
            _ => {
                // Fallback: default command.
                Ok("/bin/sh -c 'echo default'".to_string())
            }
        }
    }

    /// Render the full command with an optional timeout and cwd prefix.
    ///
    /// The output is:
    /// ```text
    /// [timeout <secs>] cd <cwd> && <cmd>
    /// ```
    ///
    /// # Errors
    ///
    /// Propagates [`Self::render_command`] errors.
    pub fn render_command_with_timeout(
        &self,
        timeout_secs: u32,
    ) -> Result<String, crate::error::ChronoVmError> {
        let cmd = self.render_command()?;
        let cwd = self
            .parse_exec_spec()
            .ok()
            .flatten()
            .and_then(|spec| spec.cwd);
        Ok(crate::client::build_command_with_timeout(
            &cmd, cwd.as_deref(), timeout_secs,
        ))
    }
}

impl Stdio {
    /// Create a default stdio configuration with `/dev/null` for all three
    /// streams and no terminal.
    #[must_use]
    pub fn default_no_terminal() -> Self {
        Self {
            stdin: "/dev/null".to_string(),
            stdout: "/dev/null".to_string(),
            stderr: "/dev/null".to_string(),
            terminal: false,
        }
    }
}

impl Default for Stdio {
    fn default() -> Self {
        Self::default_no_terminal()
    }
}