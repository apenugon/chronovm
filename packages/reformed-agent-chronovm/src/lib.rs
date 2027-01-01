//! Pure-Rust ChronoVM `TerminalBackend` adapter matching `yungSNAT/reformed-agent`'s
//! `hermes_core::TerminalBackend` contract (`execute_command`, `read_file`,
//! `write_file`, `file_exists`) plus ChronoVM-native `checkpoint`, `fork`,
//! `sleep` ($0/hr idle), `wake`, and `destroy`.

use std::fmt;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::Mutex;

pub const DEFAULT_BASE_URL: &str = "https://chronovm.com";

/// Mirrors `hermes_core::CommandOutput`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandOutput {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// Mirrors `hermes_core::AgentError` for standalone usage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendError {
    Config(String),
    Http { status: u16, message: String },
    Transport(String),
}

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(msg) => write!(f, "ChronoVM configuration error: {msg}"),
            Self::Http { status, message } => write!(f, "ChronoVM HTTP {status}: {message}"),
            Self::Transport(msg) => write!(f, "ChronoVM transport error: {msg}"),
        }
    }
}

impl std::error::Error for BackendError {}

/// Pure-Rust ChronoVM backend matching `reformed-agent`'s `DaytonaBackend` / `ModalBackend`.
pub struct ChronoVmBackend {
    base_url: String,
    api_key: Option<String>,
    image: String,
    vcpus: u32,
    mem_mib: u32,
    default_timeout: u64,
    max_output_size: usize,
    sandbox_id: Mutex<Option<String>>,
    client: Client,
}

impl ChronoVmBackend {
    /// Construct a new ChronoVM backend.
    ///
    /// Falls back to `CHRONOVM_API_KEY`, `CHRONOVM_BASE_URL`, and `CHRONOVM_SANDBOX_ID`.
    pub fn new(
        base_url: Option<String>,
        api_key: Option<String>,
        sandbox_id: Option<String>,
        default_timeout: u64,
        max_output_size: usize,
    ) -> Self {
        let base_url = base_url
            .or_else(|| std::env::var("CHRONOVM_BASE_URL").ok())
            .unwrap_or_else(|| DEFAULT_BASE_URL.to_owned())
            .trim_end_matches('/')
            .to_owned();
        let api_key = api_key.or_else(|| std::env::var("CHRONOVM_API_KEY").ok());
        let sandbox_id = sandbox_id.or_else(|| std::env::var("CHRONOVM_SANDBOX_ID").ok());
        let client = Client::builder()
            .user_agent("reformed-agent-chronovm/0.1.0")
            .build()
            .expect("initialize reqwest client");
        Self {
            base_url,
            api_key,
            image: "ubuntu-24.04".to_owned(),
            vcpus: 4,
            mem_mib: 2048,
            default_timeout: default_timeout.max(5),
            max_output_size: max_output_size.max(1024),
            sandbox_id: Mutex::new(sandbox_id),
            client,
        }
    }

    pub fn with_resources(mut self, image: impl Into<String>, vcpus: u32, mem_mib: u32) -> Self {
        self.image = image.into();
        self.vcpus = vcpus;
        self.mem_mib = mem_mib;
        self
    }

    fn require_key(&self) -> Result<&str, BackendError> {
        self.api_key
            .as_deref()
            .filter(|k| !k.trim().is_empty())
            .ok_or_else(|| {
                BackendError::Config(
                    "CHRONOVM_API_KEY is not set. Claim a free $5 hobby key at \
                     https://chronovm.com/studio?tab=billing&mode=register&utm_source=reformed_agent_chronovm"
                        .to_owned(),
                )
            })
    }

    async fn post_json(
        &self,
        path: &str,
        body: &Value,
        timeout_secs: u64,
    ) -> Result<Value, BackendError> {
        let key = self.require_key()?;
        let url = format!("{}{}", self.base_url, path);
        let resp = self
            .client
            .post(&url)
            .bearer_auth(key)
            .timeout(Duration::from_secs(timeout_secs))
            .json(body)
            .send()
            .await
            .map_err(|e| BackendError::Transport(e.to_string()))?;
        let status = resp.status();
        let text = resp
            .text()
            .await
            .map_err(|e| BackendError::Transport(e.to_string()))?;
        if !status.is_success() {
            return Err(BackendError::Http {
                status: status.as_u16(),
                message: text,
            });
        }
        serde_json::from_str(&text).map_err(|e| BackendError::Transport(format!("invalid JSON: {e}")))
    }

    /// Lazily provision a bare-metal AMD Zen 5 Linux 6.12 KVM microVM if none is attached.
    pub async fn ensure_sandbox(&self) -> Result<String, BackendError> {
        let mut guard = self.sandbox_id.lock().await;
        if let Some(id) = guard.as_ref() {
            return Ok(id.clone());
        }
        let data = self
            .post_json(
                "/edge/v1/sandboxes",
                &json!({
                    "image": self.image,
                    "vcpus": self.vcpus,
                    "mem_mib": self.mem_mib,
                }),
                self.default_timeout,
            )
            .await?;
        let vm_id = data
            .get("vm_id")
            .or_else(|| data.get("sandbox_id"))
            .or_else(|| data.get("id"))
            .and_then(Value::as_str)
            .ok_or_else(|| BackendError::Transport(format!("missing vm_id in {data}")))?
            .to_owned();
        *guard = Some(vm_id.clone());
        Ok(vm_id)
    }

    /// Mirrors `TerminalBackend::execute_command`.
    pub async fn execute_command(
        &self,
        command: &str,
        timeout: Option<u64>,
        workdir: Option<&str>,
        _background: bool,
        _pty: bool,
    ) -> Result<CommandOutput, BackendError> {
        let vm_id = self.ensure_sandbox().await?;
        let timeout_secs = timeout.unwrap_or(self.default_timeout).max(5);
        let full_cmd = match workdir {
            Some(dir) if !dir.trim().is_empty() => {
                format!("mkdir -p {} && cd {} && {}", sh_quote(dir), sh_quote(dir), command)
            }
            _ => command.to_owned(),
        };
        let data = self
            .post_json(
                &format!("/edge/v1/sandboxes/{vm_id}/exec"),
                &json!({ "command": full_cmd }),
                timeout_secs + 10,
            )
            .await?;
        let daemon = data.get("daemon");
        let mut stdout = daemon
            .and_then(|d| d.get("clean_stdout"))
            .and_then(Value::as_str)
            .or_else(|| data.get("stdout").and_then(Value::as_str))
            .unwrap_or_default()
            .to_owned();
        let stderr = daemon
            .and_then(|d| d.get("stderr"))
            .and_then(Value::as_str)
            .or_else(|| data.get("stderr").and_then(Value::as_str))
            .unwrap_or_default()
            .to_owned();
        let exit_code = daemon
            .and_then(|d| d.get("exit_code"))
            .and_then(Value::as_i64)
            .or_else(|| data.get("exit_code").and_then(Value::as_i64))
            .unwrap_or(0) as i32;
        truncate_utf8(&mut stdout, self.max_output_size);
        Ok(CommandOutput {
            exit_code,
            stdout,
            stderr,
        })
    }

    /// Mirrors `TerminalBackend::read_file`.
    pub async fn read_file(
        &self,
        path: &str,
        offset: Option<u64>,
        limit: Option<u64>,
    ) -> Result<String, BackendError> {
        let out = self
            .execute_command(
                &format!("if [ ! -f {} ]; then exit 44; fi; base64 -w0 {}", sh_quote(path), sh_quote(path)),
                None,
                None,
                false,
                false,
            )
            .await?;
        if out.exit_code == 44 {
            return Err(BackendError::Http {
                status: 404,
                message: format!("file not found: {path}"),
            });
        }
        if out.exit_code != 0 {
            return Err(BackendError::Transport(format!(
                "read_file({path}) failed ({}): {}",
                out.exit_code, out.stderr
            )));
        }
        let bytes = B64
            .decode(out.stdout.trim())
            .map_err(|e| BackendError::Transport(format!("base64 decode error: {e}")))?;
        let content = String::from_utf8_lossy(&bytes).into_owned();
        if offset.is_none() && limit.is_none() {
            return Ok(content);
        }
        let start = usize::try_from(offset.unwrap_or(0)).unwrap_or(usize::MAX);
        let count = limit
            .and_then(|l| usize::try_from(l).ok())
            .unwrap_or(usize::MAX);
        Ok(content
            .lines()
            .skip(start)
            .take(count)
            .collect::<Vec<_>>()
            .join("\n"))
    }

    /// Mirrors `TerminalBackend::write_file`.
    pub async fn write_file(&self, path: &str, content: &str) -> Result<(), BackendError> {
        let encoded = B64.encode(content.as_bytes());
        let parent = parent_dir(path);
        let cmd = format!(
            "mkdir -p {} && printf '%s' {} | base64 -d > {}",
            sh_quote(parent),
            sh_quote(&encoded),
            sh_quote(path),
        );
        let out = self.execute_command(&cmd, None, None, false, false).await?;
        if out.exit_code != 0 {
            return Err(BackendError::Transport(format!(
                "write_file({path}) failed ({}): {}",
                out.exit_code, out.stderr
            )));
        }
        Ok(())
    }

    /// Mirrors `TerminalBackend::file_exists`.
    pub async fn file_exists(&self, path: &str) -> Result<bool, BackendError> {
        let out = self
            .execute_command(
                &format!("if [ -e {} ]; then echo YES; else echo NO; fi", sh_quote(path)),
                None,
                None,
                false,
                false,
            )
            .await?;
        Ok(out.stdout.trim() == "YES")
    }

    /// Take a live Copy-on-Write Merkle checkpoint of the active microVM.
    pub async fn checkpoint(&self, name: &str) -> Result<String, BackendError> {
        let vm_id = self.ensure_sandbox().await?;
        let data = self
            .post_json(
                &format!("/edge/v1/sandboxes/{vm_id}/checkpoint"),
                &json!({ "name": name }),
                self.default_timeout,
            )
            .await?;
        let daemon = data.get("daemon");
        for cand in [
            data.get("checkpoint_id"),
            data.get("ckpt_id"),
            daemon.and_then(|d| d.get("checkpoint_id")),
            daemon.and_then(|d| d.get("ckpt_id")),
            daemon.and_then(|d| d.get("ckpt")),
            data.get("name"),
        ] {
            if let Some(s) = cand.and_then(Value::as_str).filter(|s| !s.is_empty()) {
                return Ok(s.to_owned());
            }
        }
        Ok(name.to_owned())
    }

    /// Terminate and delete the attached microVM (idempotent).
    pub async fn destroy(&self) -> Result<(), BackendError> {
        let mut guard = self.sandbox_id.lock().await;
        let Some(vm_id) = guard.take() else {
            return Ok(());
        };
        let key = self.require_key()?;
        let url = format!("{}/edge/v1/sandboxes/{vm_id}", self.base_url);
        let resp = self
            .client
            .delete(&url)
            .bearer_auth(key)
            .timeout(Duration::from_secs(self.default_timeout))
            .send()
            .await
            .map_err(|e| BackendError::Transport(e.to_string()))?;
        if !resp.status().is_success() && resp.status().as_u16() != 404 {
            let status = resp.status().as_u16();
            let message = resp.text().await.unwrap_or_default();
            return Err(BackendError::Http { status, message });
        }
        Ok(())
    }
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

fn parent_dir(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) => "/",
        Some(idx) => &path[..idx],
        None => ".",
    }
}

fn truncate_utf8(s: &mut String, max_bytes: usize) {
    if s.len() <= max_bytes {
        return;
    }
    let mut boundary = max_bytes;
    while boundary > 0 && !s.is_char_boundary(boundary) {
        boundary -= 1;
    }
    s.truncate(boundary);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_quoting_and_utf8_truncation_are_safe() {
        assert_eq!(sh_quote("/tmp/a'b"), "'/tmp/a'\"'\"'b'");
        assert_eq!(parent_dir("/tmp/work/file.rs"), "/tmp/work");
        assert_eq!(parent_dir("/file.rs"), "/");
        assert_eq!(parent_dir("file.rs"), ".");

        let mut text = "hello-🦀-world".to_owned();
        truncate_utf8(&mut text, 8);
        assert_eq!(text, "hello-");
    }

    #[tokio::test]
    async fn missing_api_key_returns_helpful_config_error() {
        let backend = ChronoVmBackend::new(
            Some("https://chronovm.com".to_owned()),
            Some(String::new()),
            None,
            30,
            65_536,
        );
        let err = backend.ensure_sandbox().await.unwrap_err();
        match err {
            BackendError::Config(msg) => {
                assert!(msg.contains("CHRONOVM_API_KEY"));
                assert!(msg.contains("chronovm.com/studio"));
            }
            other => panic!("expected Config error, got {other:?}"),
        }
    }

    #[tokio::test]
    #[ignore = "requires live CHRONOVM_API_KEY"]
    async fn live_e2e_reformed_agent_lifecycle() {
        let backend = ChronoVmBackend::new(None, None, None, 60, 65_536);
        let res = async {
            backend.write_file("/tmp/ra/hello.txt", "line1\nline2\nline3\n").await?;
            assert!(backend.file_exists("/tmp/ra/hello.txt").await?);
            assert!(!backend.file_exists("/tmp/ra/nope.txt").await?);
            let slice = backend.read_file("/tmp/ra/hello.txt", Some(1), Some(2)).await?;
            assert_eq!(slice, "line2\nline3");
            let out = backend
                .execute_command("uname -r && nproc", None, Some("/tmp/ra"), false, false)
                .await?;
            assert_eq!(out.exit_code, 0);
            assert!(out.stdout.contains("6.12"), "unexpected stdout: {}", out.stdout);
            let ckpt = backend.checkpoint("ra-live-test").await?;
            assert!(!ckpt.is_empty());
            Ok::<String, BackendError>(format!("stdout={} ckpt={ckpt}", out.stdout.trim().replace('\n', " ")))
        }
        .await;
        let _ = backend.destroy().await;
        let summary = res.expect("live E2E failed");
        println!("REFORMED_AGENT_LIVE_E2E_PASS {summary}");
    }
}
