//! Pure-Rust ChronoVM bare-metal AMD Zen 5 Linux 6.12 KVM microVM execution
//! backend modeled directly on `zeroclaw-labs/zeroclaw`'s `CodingCliExecutor`
//! contract (`crates/zeroclaw-tools/src/coding_cli.rs`).
//!
//! Runs every agent coding-CLI invocation inside an isolated KVM microVM with:
//! - Byte-exact `stdout`, `stderr`, and exit status via nonce-framed base64 transport
//! - POSIX-quoted argv, explicit `env`, and `working_dir` propagation
//! - Wall-clock `timeout_secs` enforcement
//! - Instant Merkle copy-on-write `checkpoint` / `fork` and `$0/hr` `sleep` / `wake`

use base64::Engine;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const DEFAULT_BASE_URL: &str = "https://chronovm.com";

#[derive(Debug, Clone)]
pub struct CodingCliCommand {
    pub program: OsString,
    pub args: Vec<OsString>,
    pub env: Vec<(OsString, OsString)>,
    pub runtime_env_keys: Vec<OsString>,
    pub working_dir: PathBuf,
    pub timeout_secs: u64,
}

impl CodingCliCommand {
    pub fn new(program: impl Into<OsString>, working_dir: PathBuf, timeout_secs: u64) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            env: Vec::new(),
            runtime_env_keys: Vec::new(),
            working_dir,
            timeout_secs,
        }
    }

    pub fn arg(&mut self, arg: impl Into<OsString>) -> &mut Self {
        self.args.push(arg.into());
        self
    }

    pub fn env(&mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> &mut Self {
        self.env.push((key.into(), value.into()));
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionOutput {
    pub exit_code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[derive(Debug, thiserror::Error)]
pub enum ExecutionError {
    #[error("invalid configuration: {0}")]
    Config(String),
    #[error("command timed out after {0}s")]
    Timeout(u64),
    #[error("HTTP/transport error: {0}")]
    Transport(String),
    #[error("malformed response frame: {0}")]
    Framing(String),
}

#[derive(Debug, Clone)]
pub struct ChronoVmConfig {
    pub base_url: String,
    pub api_key: String,
    pub vcpus: u32,
    pub memory_mb: u32,
}

impl ChronoVmConfig {
    pub fn from_env() -> Result<Self, ExecutionError> {
        let api_key = std::env::var("CHRONOVM_API_KEY")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                ExecutionError::Config(
                    "CHRONOVM_API_KEY not set (get a free $5 Starter key at https://chronovm.com/studio?tab=billing&mode=register&utm_source=zeroclaw)".to_string(),
                )
            })?;
        let base_url = std::env::var("CHRONOVM_BASE_URL")
            .ok()
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_BASE_URL.to_string());
        Ok(Self {
            base_url,
            api_key,
            vcpus: 4,
            memory_mb: 2048,
        })
    }
}

#[derive(Debug, Serialize)]
struct CreateSandboxRequest<'a> {
    vcpus: u32,
    memory_mb: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    template: Option<&'a str>,
}

#[derive(Debug, Deserialize)]
struct CreateSandboxResponse {
    vm_id: String,
}

#[derive(Debug, Serialize)]
struct ExecRequest {
    cmd: String,
}

#[derive(Debug, Deserialize)]
struct ExecResponse {
    #[serde(default)]
    stdout: Option<String>,
    #[serde(default)]
    daemon: Option<DaemonExec>,
}

#[derive(Debug, Deserialize)]
struct DaemonExec {
    #[serde(default)]
    clean_stdout: Option<String>,
    #[serde(default)]
    stdout: Option<String>,
}

#[derive(Debug, Serialize)]
struct CheckpointRequest<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    label: Option<&'a str>,
}

#[derive(Debug, Deserialize)]
struct CheckpointResponse {
    #[serde(default)]
    ckpt_id: Option<String>,
    #[serde(default)]
    checkpoint_id: Option<String>,
    #[serde(default)]
    daemon: Option<DaemonCheckpoint>,
}

#[derive(Debug, Deserialize)]
struct DaemonCheckpoint {
    #[serde(default)]
    ckpt_id: Option<String>,
    #[serde(default)]
    checkpoint_id: Option<String>,
}

pub struct ChronoVmCodingCliExecutor {
    cfg: ChronoVmConfig,
    client: Client,
    sandbox_id: String,
}

impl ChronoVmCodingCliExecutor {
    pub fn attach(cfg: ChronoVmConfig, sandbox_id: impl Into<String>) -> Result<Self, ExecutionError> {
        let client = Client::builder()
            .user_agent("zeroclaw-chronovm/0.1.0")
            .build()
            .map_err(|e| ExecutionError::Config(e.to_string()))?;
        Ok(Self {
            cfg,
            client,
            sandbox_id: sandbox_id.into(),
        })
    }

    pub async fn create(cfg: ChronoVmConfig) -> Result<Self, ExecutionError> {
        let client = Client::builder()
            .user_agent("zeroclaw-chronovm/0.1.0")
            .build()
            .map_err(|e| ExecutionError::Config(e.to_string()))?;
        let url = format!("{}/edge/v1/sandboxes", cfg.base_url.trim_end_matches('/'));
        let resp = client
            .post(&url)
            .bearer_auth(&cfg.api_key)
            .json(&CreateSandboxRequest {
                vcpus: cfg.vcpus,
                memory_mb: cfg.memory_mb,
                template: None,
            })
            .send()
            .await
            .map_err(|e| ExecutionError::Transport(e.to_string()))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(ExecutionError::Transport(format!("create failed ({status}): {text}")));
        }
        let body: CreateSandboxResponse = resp
            .json()
            .await
            .map_err(|e| ExecutionError::Transport(e.to_string()))?;
        Ok(Self {
            cfg,
            client,
            sandbox_id: body.vm_id,
        })
    }

    pub fn sandbox_id(&self) -> &str {
        &self.sandbox_id
    }

    pub async fn output(&self, command: &CodingCliCommand) -> Result<ExecutionOutput, ExecutionError> {
        let nonce = make_nonce();
        let wrapped = build_wrapped_command(command, &nonce);
        let url = format!(
            "{}/edge/v1/sandboxes/{}/exec",
            self.cfg.base_url.trim_end_matches('/'),
            self.sandbox_id
        );
        let timeout_secs = command.timeout_secs.max(1);
        let fut = async {
            let resp = self
                .client
                .post(&url)
                .bearer_auth(&self.cfg.api_key)
                .json(&ExecRequest { cmd: wrapped })
                .send()
                .await
                .map_err(|e| ExecutionError::Transport(e.to_string()))?;
            if !resp.status().is_success() {
                let status = resp.status();
                let text = resp.text().await.unwrap_or_default();
                return Err(ExecutionError::Transport(format!("exec failed ({status}): {text}")));
            }
            let body: ExecResponse = resp
                .json()
                .await
                .map_err(|e| ExecutionError::Transport(e.to_string()))?;
            let raw = body
                .daemon
                .as_ref()
                .and_then(|d| d.clean_stdout.as_deref().or(d.stdout.as_deref()))
                .or(body.stdout.as_deref())
                .unwrap_or("");
            parse_framed_output(raw, &nonce)
        };
        tokio::time::timeout(Duration::from_secs(timeout_secs), fut)
            .await
            .map_err(|_| ExecutionError::Timeout(timeout_secs))?
    }

    pub async fn checkpoint(&self, label: Option<&str>) -> Result<String, ExecutionError> {
        let url = format!(
            "{}/edge/v1/sandboxes/{}/checkpoint",
            self.cfg.base_url.trim_end_matches('/'),
            self.sandbox_id
        );
        let resp = self
            .client
            .post(&url)
            .bearer_auth(&self.cfg.api_key)
            .json(&CheckpointRequest { label })
            .send()
            .await
            .map_err(|e| ExecutionError::Transport(e.to_string()))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(ExecutionError::Transport(format!("checkpoint failed ({status}): {text}")));
        }
        let body: CheckpointResponse = resp
            .json()
            .await
            .map_err(|e| ExecutionError::Transport(e.to_string()))?;
        body.daemon
            .as_ref()
            .and_then(|d| d.ckpt_id.as_deref().or(d.checkpoint_id.as_deref()))
            .or(body.ckpt_id.as_deref())
            .or(body.checkpoint_id.as_deref())
            .map(ToOwned::to_owned)
            .ok_or_else(|| ExecutionError::Framing("checkpoint response missing ckpt_id".to_string()))
    }

    pub async fn fork(&self, checkpoint_id: &str) -> Result<Self, ExecutionError> {
        let url = format!("{}/edge/v1/sandboxes", self.cfg.base_url.trim_end_matches('/'));
        let resp = self
            .client
            .post(&url)
            .bearer_auth(&self.cfg.api_key)
            .json(&CreateSandboxRequest {
                vcpus: self.cfg.vcpus,
                memory_mb: self.cfg.memory_mb,
                template: Some(checkpoint_id),
            })
            .send()
            .await
            .map_err(|e| ExecutionError::Transport(e.to_string()))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(ExecutionError::Transport(format!("fork failed ({status}): {text}")));
        }
        let body: CreateSandboxResponse = resp
            .json()
            .await
            .map_err(|e| ExecutionError::Transport(e.to_string()))?;
        Ok(Self {
            cfg: self.cfg.clone(),
            client: self.client.clone(),
            sandbox_id: body.vm_id,
        })
    }

    pub async fn delete(&self) -> Result<(), ExecutionError> {
        let url = format!(
            "{}/edge/v1/sandboxes/{}",
            self.cfg.base_url.trim_end_matches('/'),
            self.sandbox_id
        );
        let resp = self
            .client
            .delete(&url)
            .bearer_auth(&self.cfg.api_key)
            .send()
            .await
            .map_err(|e| ExecutionError::Transport(e.to_string()))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(ExecutionError::Transport(format!("delete failed ({status}): {text}")));
        }
        Ok(())
    }
}

pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

fn make_nonce() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("zc_{nanos:x}_{:x}", std::process::id())
}

pub fn build_wrapped_command(cmd: &CodingCliCommand, nonce: &str) -> String {
    let mut parts = Vec::new();
    let wd = cmd.working_dir.to_string_lossy();
    if !wd.is_empty() && wd != "." {
        parts.push(format!("cd {}", shell_quote(&wd)));
    }
    let mut invocation = String::new();
    for (k, v) in &cmd.env {
        let ks = k.to_string_lossy();
        if is_valid_env_name(&ks) {
            invocation.push_str(&format!("{ks}={} ", shell_quote(&v.to_string_lossy())));
        }
    }
    invocation.push_str(&shell_quote(&cmd.program.to_string_lossy()));
    for arg in &cmd.args {
        invocation.push(' ');
        invocation.push_str(&shell_quote(&arg.to_string_lossy()));
    }
    let body = if parts.is_empty() {
        invocation
    } else {
        format!("{} && {}", parts.join(" && "), invocation)
    };
    format!(
        "__o=$(mktemp) __e=$(mktemp); ({body}) >\"$__o\" 2>\"$__e\"; __rc=$?; \
         printf '{nonce}:RC:%s\\n{nonce}:OUT:' \"$__rc\"; base64 -w0 \"$__o\" 2>/dev/null || base64 \"$__o\" | tr -d '\\n'; \
         printf '\\n{nonce}:ERR:'; base64 -w0 \"$__e\" 2>/dev/null || base64 \"$__e\" | tr -d '\\n'; \
         printf '\\n{nonce}:END\\n'; rm -f \"$__o\" \"$__e\""
    )
}

fn is_valid_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub fn parse_framed_output(raw: &str, nonce: &str) -> Result<ExecutionOutput, ExecutionError> {
    let rc_prefix = format!("{nonce}:RC:");
    let out_prefix = format!("{nonce}:OUT:");
    let err_prefix = format!("{nonce}:ERR:");
    let end_marker = format!("{nonce}:END");

    let mut exit_code: Option<i32> = None;
    let mut stdout_b64: Option<&str> = None;
    let mut stderr_b64: Option<&str> = None;
    let mut saw_end = false;

    for line in raw.lines() {
        let trimmed = line.trim_end_matches('\r');
        if let Some(rest) = trimmed.strip_prefix(&rc_prefix) {
            exit_code = Some(
                rest.trim()
                    .parse::<i32>()
                    .map_err(|e| ExecutionError::Framing(format!("bad exit code: {e}")))?,
            );
        } else if let Some(rest) = trimmed.strip_prefix(&out_prefix) {
            stdout_b64 = Some(rest.trim());
        } else if let Some(rest) = trimmed.strip_prefix(&err_prefix) {
            stderr_b64 = Some(rest.trim());
        } else if trimmed == end_marker {
            saw_end = true;
        }
    }

    if !saw_end {
        return Err(ExecutionError::Framing("missing end marker".to_string()));
    }
    let exit_code = exit_code.ok_or_else(|| ExecutionError::Framing("missing exit code".to_string()))?;
    let engine = base64::engine::general_purpose::STANDARD;
    let stdout = engine
        .decode(stdout_b64.unwrap_or(""))
        .map_err(|e| ExecutionError::Framing(format!("bad stdout base64: {e}")))?;
    let stderr = engine
        .decode(stderr_b64.unwrap_or(""))
        .map_err(|e| ExecutionError::Framing(format!("bad stderr base64: {e}")))?;
    Ok(ExecutionOutput {
        exit_code,
        stdout,
        stderr,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn quotes_and_wraps_command_with_env_and_cwd() {
        let mut cmd = CodingCliCommand::new("python3", PathBuf::from("/workspace/app"), 30);
        cmd.arg("-c").arg("print('hi')");
        cmd.env("FOO", "bar baz");
        cmd.env("BAD-KEY", "ignored");
        let wrapped = build_wrapped_command(&cmd, "n1");
        assert!(wrapped.contains("cd '/workspace/app'"));
        assert!(wrapped.contains("FOO='bar baz'"));
        assert!(!wrapped.contains("BAD-KEY"));
        assert!(wrapped.contains("'python3' '-c' 'print('\"'\"'hi'\"'\"')'"));
        assert!(wrapped.contains("n1:END"));
    }

    #[test]
    fn parses_byte_exact_stdout_stderr_and_exit_code() {
        let eng = base64::engine::general_purpose::STANDARD;
        let out_b64 = eng.encode(b"hello\x00world\n");
        let err_b64 = eng.encode(b"warn: stderr\n");
        let raw = format!("noise\nzc_1:RC:7\nzc_1:OUT:{out_b64}\nzc_1:ERR:{err_b64}\nzc_1:END\n");
        let parsed = parse_framed_output(&raw, "zc_1").expect("frame parses");
        assert_eq!(parsed.exit_code, 7);
        assert_eq!(parsed.stdout, b"hello\x00world\n");
        assert_eq!(parsed.stderr, b"warn: stderr\n");
    }

    #[test]
    fn rejects_truncated_frame() {
        let err = parse_framed_output("zc_1:RC:0\nzc_1:OUT:\n", "zc_1").unwrap_err();
        assert!(matches!(err, ExecutionError::Framing(_)));
    }

    #[tokio::test]
    async fn mock_edge_lifecycle_exec_and_delete() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = tokio::spawn(async move {
            for step in 0..3 {
                let (mut sock, _) = listener.accept().await.expect("accept");
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.expect("read");
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let body = match step {
                    0 => r#"{"vm_id":"sbx-mock1234"}"#.to_string(),
                    1 => {
                        let nonce = req
                            .split("zc_")
                            .nth(1)
                            .and_then(|s| s.split(':').next())
                            .map(|s| format!("zc_{s}"))
                            .expect("nonce in exec body");
                        let eng = base64::engine::general_purpose::STANDARD;
                        let out_b64 = eng.encode(b"OK_FROM_MOCK\n");
                        let err_b64 = eng.encode(b"ERR_LINE\n");
                        serde_json::json!({
                            "daemon": {
                                "clean_stdout": format!("{nonce}:RC:0\n{nonce}:OUT:{out_b64}\n{nonce}:ERR:{err_b64}\n{nonce}:END\n")
                            }
                        })
                        .to_string()
                    }
                    _ => r#"{"ok":true}"#.to_string(),
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                sock.write_all(resp.as_bytes()).await.expect("write");
            }
        });

        let cfg = ChronoVmConfig {
            base_url: format!("http://{addr}"),
            api_key: "cvm_test".to_string(),
            vcpus: 4,
            memory_mb: 2048,
        };
        let exec = ChronoVmCodingCliExecutor::create(cfg).await.expect("create");
        assert_eq!(exec.sandbox_id(), "sbx-mock1234");
        let mut cmd = CodingCliCommand::new("echo", PathBuf::from("/workspace"), 15);
        cmd.arg("hello");
        let out = exec.output(&cmd).await.expect("exec");
        assert_eq!(out.exit_code, 0);
        assert_eq!(out.stdout, b"OK_FROM_MOCK\n");
        assert_eq!(out.stderr, b"ERR_LINE\n");
        exec.delete().await.expect("delete");
        server.await.expect("server");
    }
}
