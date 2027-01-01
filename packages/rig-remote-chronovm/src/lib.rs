//! Pure-Rust ChronoVM bare-metal AMD Zen 5 KVM microVM transport for
//! [`0xPlaygrounds/rig`](https://github.com/0xPlaygrounds/rig) `[remote.hosts]`.
//!
//! Implements the exact transport contract documented in `crates/rig-tools/src/remote.rs`:
//! - Runs its last argument (a shell command line) in the remote sandbox's `$HOME`.
//! - Forwards `stdin` (including binary payloads for `write`/`edit` and held-open `stdin`
//!   for `guarded()` `spawn` cancellation).
//! - Separates remote `stdout` and `stderr` losslessly (byte-exact base64 framing).
//! - Propagates the remote process exit code, and exits with [`TRANSPORT_FAILED`] (`255`)
//!   whenever the transport itself fails.

use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Exit status expected by `rig-tools` when the transport itself fails (matching `ssh`).
pub const TRANSPORT_FAILED: i32 = 255;

/// Default ChronoVM Edge API base URL.
pub const DEFAULT_BASE_URL: &str = "https://chronovm.com";

/// Default per-command HTTP timeout in seconds.
pub const DEFAULT_TIMEOUT_SECS: u64 = 300;

/// How stdin should be wired into the remote shell invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StdinMode {
    /// Stdin is empty (`/dev/null`).
    Empty,
    /// Forward exact bytes into remote stdin before EOF.
    Bytes(Vec<u8>),
    /// Rig `spawn` `hold = true`: keep remote fd 0 open without EOF until the command finishes.
    HoldOpen,
}

/// Decoded remote execution outcome with byte-exact separated streams.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecOutcome {
    pub exit_code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Parsed CLI command for `chronovm-rig-exec`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliCommand {
    Exec {
        sandbox_id: String,
        command: String,
        base_url: Option<String>,
        timeout_secs: u64,
    },
    Create {
        vcpus: u32,
        memory_mb: u32,
        template: Option<String>,
        base_url: Option<String>,
    },
    Checkpoint {
        sandbox_id: String,
        base_url: Option<String>,
    },
    Fork {
        checkpoint_id: String,
        vcpus: u32,
        memory_mb: u32,
        base_url: Option<String>,
    },
    Delete {
        sandbox_id: String,
        base_url: Option<String>,
    },
}

/// Transport or API error (maps to exit code `255`).
#[derive(Debug)]
pub struct TransportError(pub String);

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TransportError {}

/// Single-quote a string for POSIX `sh`.
pub fn sh_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for ch in s.chars() {
        if ch == '\'' {
            out.push_str("'\"'\"'");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

/// Generate a collision-free framing nonce for one invocation.
pub fn make_nonce() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    format!("CVMRIG_{pid:x}_{nanos:x}")
}

/// Build the POSIX `sh` wrapper executed inside the ChronoVM guest that:
/// 1. Starts in `$HOME` (matching `ssh` / `koh exec`).
/// 2. Wires stdin according to `stdin_mode`.
/// 3. Captures `stdout` and `stderr` separately as base64 framed by `nonce`.
/// 4. Always removes temporary files and emits the inner exit code.
pub fn build_wrapped_command(command: &str, stdin_mode: &StdinMode, nonce: &str) -> String {
    let quoted_cmd = sh_quote(command);
    let run_block = match stdin_mode {
        StdinMode::Empty => {
            format!("sh -c {quoted_cmd} </dev/null >\"$_cvm_o\" 2>\"$_cvm_e\"")
        }
        StdinMode::Bytes(bytes) => {
            let b64 = BASE64.encode(bytes);
            format!(
                "printf '%s' {b64_q} | base64 -d | sh -c {quoted_cmd} >\"$_cvm_o\" 2>\"$_cvm_e\"",
                b64_q = sh_quote(&b64)
            )
        }
        StdinMode::HoldOpen => {
            // Open an unlinked FIFO read-write on fd 4 so remote fd 0 never sees spurious EOF
            // while Rig's `guarded()` waits on `read -r x <&3`.
            format!(
                "_cvm_f=$(mktemp -u /tmp/.cvm_hold.XXXXXX); \
                 mkfifo \"$_cvm_f\"; exec 4<>\"$_cvm_f\"; rm -f \"$_cvm_f\"; \
                 sh -c {quoted_cmd} <&4 >\"$_cvm_o\" 2>\"$_cvm_e\"; \
                 _cvm_rc=$?; exec 4>&-"
            )
        }
    };

    let capture_rc = if matches!(stdin_mode, StdinMode::HoldOpen) {
        ""
    } else {
        "; _cvm_rc=$?"
    };

    format!(
        "cd \"${{HOME:-/root}}\" 2>/dev/null || true; \
         _cvm_o=$(mktemp /tmp/.cvm_out.XXXXXX); \
         _cvm_e=$(mktemp /tmp/.cvm_err.XXXXXX); \
         {run_block}{capture_rc}; \
         printf '\\n{nonce}:OUT:%s\\n{nonce}:ERR:%s\\n{nonce}:RC:%s\\n' \
           \"$(base64 <\"$_cvm_o\" | tr -d '\\r\\n')\" \
           \"$(base64 <\"$_cvm_e\" | tr -d '\\r\\n')\" \
           \"$_cvm_rc\"; \
         rm -f \"$_cvm_o\" \"$_cvm_e\"; \
         exit 0"
    )
}

/// Parse the framed output emitted by [`build_wrapped_command`].
pub fn parse_framed_output(raw: &str, nonce: &str) -> Result<ExecOutcome, TransportError> {
    let out_prefix = format!("{nonce}:OUT:");
    let err_prefix = format!("{nonce}:ERR:");
    let rc_prefix = format!("{nonce}:RC:");

    let mut out_b64: Option<&str> = None;
    let mut err_b64: Option<&str> = None;
    let mut rc_val: Option<i32> = None;

    for line in raw.lines() {
        let trimmed = line.trim_end_matches('\r');
        if let Some(v) = trimmed.strip_prefix(&out_prefix) {
            out_b64 = Some(v);
        } else if let Some(v) = trimmed.strip_prefix(&err_prefix) {
            err_b64 = Some(v);
        } else if let Some(v) = trimmed.strip_prefix(&rc_prefix) {
            rc_val = v.trim().parse::<i32>().ok();
        }
    }

    let out_b64 = out_b64.ok_or_else(|| {
        TransportError("chronovm transport: missing stdout frame marker in exec response".into())
    })?;
    let err_b64 = err_b64.ok_or_else(|| {
        TransportError("chronovm transport: missing stderr frame marker in exec response".into())
    })?;
    let exit_code = rc_val.ok_or_else(|| {
        TransportError("chronovm transport: missing exit code frame marker in exec response".into())
    })?;

    let stdout = BASE64
        .decode(out_b64)
        .map_err(|e| TransportError(format!("chronovm transport: invalid stdout base64: {e}")))?;
    let stderr = BASE64
        .decode(err_b64)
        .map_err(|e| TransportError(format!("chronovm transport: invalid stderr base64: {e}")))?;

    Ok(ExecOutcome {
        exit_code,
        stdout,
        stderr,
    })
}

/// Parse CLI arguments for `chronovm-rig-exec`.
///
/// Supports both Rig `[remote.hosts]` form:
///   `chronovm-rig-exec <sandbox-id> [--sh] [--base-url URL] [--timeout SECS] <command>`
/// and lifecycle subcommands:
///   `chronovm-rig-exec create [--vcpus N] [--memory-mb N] [--template NAME]`
///   `chronovm-rig-exec checkpoint <sandbox-id>`
///   `chronovm-rig-exec fork <ckpt-id> [--vcpus N] [--memory-mb N]`
///   `chronovm-rig-exec delete <sandbox-id>`
pub fn parse_args<I, S>(args: I) -> Result<CliCommand, TransportError>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let items: Vec<String> = args.into_iter().map(Into::into).collect();
    if items.is_empty() {
        return Err(TransportError(
            "usage: chronovm-rig-exec <sandbox-id> [--sh] <shell-line> | create | checkpoint | fork | delete".into(),
        ));
    }

    match items[0].as_str() {
        "create" => {
            let mut vcpus = 8u32;
            let mut memory_mb = 2048u32;
            let mut template = None;
            let mut base_url = None;
            let mut i = 1;
            while i < items.len() {
                match items[i].as_str() {
                    "--vcpus" => {
                        i += 1;
                        vcpus = items
                            .get(i)
                            .ok_or_else(|| TransportError("--vcpus requires a value".into()))?
                            .parse()
                            .map_err(|_| TransportError("invalid --vcpus".into()))?;
                    }
                    "--memory-mb" => {
                        i += 1;
                        memory_mb = items
                            .get(i)
                            .ok_or_else(|| TransportError("--memory-mb requires a value".into()))?
                            .parse()
                            .map_err(|_| TransportError("invalid --memory-mb".into()))?;
                    }
                    "--template" => {
                        i += 1;
                        template = Some(
                            items
                                .get(i)
                                .ok_or_else(|| TransportError("--template requires a value".into()))?
                                .clone(),
                        );
                    }
                    "--base-url" => {
                        i += 1;
                        base_url = Some(
                            items
                                .get(i)
                                .ok_or_else(|| TransportError("--base-url requires a value".into()))?
                                .clone(),
                        );
                    }
                    other => {
                        return Err(TransportError(format!("unknown create flag: {other}")));
                    }
                }
                i += 1;
            }
            Ok(CliCommand::Create {
                vcpus,
                memory_mb,
                template,
                base_url,
            })
        }
        "checkpoint" => {
            let mut sandbox_id = None;
            let mut base_url = None;
            let mut i = 1;
            while i < items.len() {
                match items[i].as_str() {
                    "--base-url" => {
                        i += 1;
                        base_url = Some(
                            items
                                .get(i)
                                .ok_or_else(|| TransportError("--base-url requires a value".into()))?
                                .clone(),
                        );
                    }
                    val if sandbox_id.is_none() => sandbox_id = Some(val.to_owned()),
                    other => {
                        return Err(TransportError(format!("unexpected argument: {other}")));
                    }
                }
                i += 1;
            }
            let sandbox_id =
                sandbox_id.ok_or_else(|| TransportError("checkpoint requires <sandbox-id>".into()))?;
            Ok(CliCommand::Checkpoint {
                sandbox_id,
                base_url,
            })
        }
        "fork" => {
            let mut checkpoint_id = None;
            let mut vcpus = 8u32;
            let mut memory_mb = 2048u32;
            let mut base_url = None;
            let mut i = 1;
            while i < items.len() {
                match items[i].as_str() {
                    "--vcpus" => {
                        i += 1;
                        vcpus = items
                            .get(i)
                            .ok_or_else(|| TransportError("--vcpus requires a value".into()))?
                            .parse()
                            .map_err(|_| TransportError("invalid --vcpus".into()))?;
                    }
                    "--memory-mb" => {
                        i += 1;
                        memory_mb = items
                            .get(i)
                            .ok_or_else(|| TransportError("--memory-mb requires a value".into()))?
                            .parse()
                            .map_err(|_| TransportError("invalid --memory-mb".into()))?;
                    }
                    "--base-url" => {
                        i += 1;
                        base_url = Some(
                            items
                                .get(i)
                                .ok_or_else(|| TransportError("--base-url requires a value".into()))?
                                .clone(),
                        );
                    }
                    val if checkpoint_id.is_none() => checkpoint_id = Some(val.to_owned()),
                    other => {
                        return Err(TransportError(format!("unexpected argument: {other}")));
                    }
                }
                i += 1;
            }
            let checkpoint_id =
                checkpoint_id.ok_or_else(|| TransportError("fork requires <ckpt-id>".into()))?;
            Ok(CliCommand::Fork {
                checkpoint_id,
                vcpus,
                memory_mb,
                base_url,
            })
        }
        "delete" => {
            let mut sandbox_id = None;
            let mut base_url = None;
            let mut i = 1;
            while i < items.len() {
                match items[i].as_str() {
                    "--base-url" => {
                        i += 1;
                        base_url = Some(
                            items
                                .get(i)
                                .ok_or_else(|| TransportError("--base-url requires a value".into()))?
                                .clone(),
                        );
                    }
                    val if sandbox_id.is_none() => sandbox_id = Some(val.to_owned()),
                    other => {
                        return Err(TransportError(format!("unexpected argument: {other}")));
                    }
                }
                i += 1;
            }
            let sandbox_id =
                sandbox_id.ok_or_else(|| TransportError("delete requires <sandbox-id>".into()))?;
            Ok(CliCommand::Delete {
                sandbox_id,
                base_url,
            })
        }
        _ => {
            // Transport exec mode: optional `exec` prefix, `--sandbox`, `--base-url`, `--timeout`, `--sh`,
            // followed by the last positional argument = shell command line.
            let mut sandbox_id: Option<String> = None;
            let mut base_url: Option<String> = None;
            let mut timeout_secs = DEFAULT_TIMEOUT_SECS;
            let mut positionals: Vec<String> = Vec::new();
            let mut i = if items[0] == "exec" { 1 } else { 0 };
            let mut after_sh = false;

            while i < items.len() {
                if after_sh {
                    positionals.push(items[i].clone());
                    i += 1;
                    continue;
                }
                match items[i].as_str() {
                    "--sh" | "--" => {
                        after_sh = true;
                    }
                    "--sandbox" | "-s" => {
                        i += 1;
                        sandbox_id = Some(
                            items
                                .get(i)
                                .ok_or_else(|| TransportError("--sandbox requires a value".into()))?
                                .clone(),
                        );
                    }
                    "--base-url" => {
                        i += 1;
                        base_url = Some(
                            items
                                .get(i)
                                .ok_or_else(|| TransportError("--base-url requires a value".into()))?
                                .clone(),
                        );
                    }
                    "--timeout" => {
                        i += 1;
                        timeout_secs = items
                            .get(i)
                            .ok_or_else(|| TransportError("--timeout requires a value".into()))?
                            .parse()
                            .map_err(|_| TransportError("invalid --timeout".into()))?;
                    }
                    arg => positionals.push(arg.to_owned()),
                }
                i += 1;
            }

            let command = positionals
                .pop()
                .ok_or_else(|| TransportError("missing shell command argument".into()))?;
            let sandbox_id = sandbox_id
                .or_else(|| positionals.pop())
                .or_else(|| std::env::var("CHRONOVM_SANDBOX_ID").ok().filter(|s| !s.is_empty()))
                .ok_or_else(|| {
                    TransportError(
                        "missing sandbox ID (pass <sandbox-id> or set CHRONOVM_SANDBOX_ID)".into(),
                    )
                })?;

            if !positionals.is_empty() {
                return Err(TransportError(format!(
                    "unexpected extra positional arguments: {}",
                    positionals.join(" ")
                )));
            }

            Ok(CliCommand::Exec {
                sandbox_id,
                command,
                base_url,
                timeout_secs,
            })
        }
    }
}

/// Async HTTP client for the ChronoVM Edge API.
#[derive(Clone)]
pub struct ChronoVmClient {
    http: Client,
    base_url: String,
    api_key: String,
}

#[derive(Serialize)]
struct ExecRequest<'a> {
    command: &'a str,
    timeout_secs: u64,
}

#[derive(Deserialize)]
struct ExecResponse {
    #[serde(default)]
    clean_stdout: Option<String>,
    #[serde(default)]
    stdout: Option<String>,
    #[serde(default)]
    daemon: Option<DaemonExecPayload>,
}

#[derive(Deserialize)]
struct DaemonExecPayload {
    #[serde(default)]
    clean_stdout: Option<String>,
    #[serde(default)]
    stdout: Option<String>,
}

impl ChronoVmClient {
    /// Construct a client with rustls-tls and no ambient proxy surprises.
    pub fn new(base_url: impl Into<String>, api_key: impl Into<String>, timeout_secs: u64) -> Result<Self, TransportError> {
        let base_url = base_url.into().trim_end_matches('/').to_owned();
        let api_key = api_key.into();
        if api_key.trim().is_empty() {
            return Err(TransportError(
                "CHRONOVM_API_KEY is not set (get a free key at https://chronovm.com/studio?tab=billing&mode=register&utm_source=rig)".into(),
            ));
        }
        let http = Client::builder()
            .timeout(Duration::from_secs(timeout_secs.max(5)))
            .user_agent("rig-remote-chronovm/0.1.0")
            .build()
            .map_err(|e| TransportError(format!("failed to build HTTP client: {e}")))?;
        Ok(Self {
            http,
            base_url,
            api_key,
        })
    }

    /// Execute a command on `sandbox_id` with Rig-compatible stdin/stdout/stderr separation.
    pub async fn exec_rig(
        &self,
        sandbox_id: &str,
        command: &str,
        stdin_mode: &StdinMode,
        timeout_secs: u64,
    ) -> Result<ExecOutcome, TransportError> {
        let nonce = make_nonce();
        let wrapped = build_wrapped_command(command, stdin_mode, &nonce);
        let url = format!("{}/edge/v1/sandboxes/{sandbox_id}/exec", self.base_url);

        let resp = self
            .http
            .post(&url)
            .bearer_auth(&self.api_key)
            .json(&ExecRequest {
                command: &wrapped,
                timeout_secs,
            })
            .send()
            .await
            .map_err(|e| TransportError(format!("chronovm exec request failed: {e}")))?;

        let status = resp.status();
        let body = resp
            .text()
            .await
            .map_err(|e| TransportError(format!("chronovm exec read failed: {e}")))?;
        if !status.is_success() {
            return Err(TransportError(format!(
                "chronovm exec HTTP {status}: {}",
                body.chars().take(300).collect::<String>()
            )));
        }

        let parsed: ExecResponse = serde_json::from_str(&body)
            .map_err(|e| TransportError(format!("chronovm exec invalid JSON: {e}")))?;

        let raw = parsed
            .daemon
            .as_ref()
            .and_then(|d| d.clean_stdout.as_deref().or(d.stdout.as_deref()))
            .or(parsed.clean_stdout.as_deref())
            .or(parsed.stdout.as_deref())
            .ok_or_else(|| TransportError("chronovm exec response missing stdout".into()))?;

        parse_framed_output(raw, &nonce)
    }

    /// Create a new ChronoVM microVM and return its `vm_id`.
    pub async fn create_sandbox(
        &self,
        vcpus: u32,
        memory_mb: u32,
        template: Option<&str>,
    ) -> Result<String, TransportError> {
        let url = format!("{}/edge/v1/sandboxes", self.base_url);
        let mut payload = json!({
            "vcpus": vcpus,
            "memory_mb": memory_mb,
        });
        if let Some(t) = template {
            payload["template"] = json!(t);
        }
        let resp = self
            .http
            .post(&url)
            .bearer_auth(&self.api_key)
            .json(&payload)
            .send()
            .await
            .map_err(|e| TransportError(format!("chronovm create failed: {e}")))?;
        let status = resp.status();
        let body = resp
            .text()
            .await
            .map_err(|e| TransportError(format!("chronovm create read failed: {e}")))?;
        if !status.is_success() {
            return Err(TransportError(format!(
                "chronovm create HTTP {status}: {}",
                body.chars().take(300).collect::<String>()
            )));
        }
        let v: Value = serde_json::from_str(&body)
            .map_err(|e| TransportError(format!("chronovm create invalid JSON: {e}")))?;
        v.get("vm_id")
            .or_else(|| v.get("sandbox_id"))
            .or_else(|| v.get("id"))
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .ok_or_else(|| TransportError("chronovm create response missing vm_id".into()))
    }

    /// Create a Merkle CoW checkpoint of `sandbox_id` and return its `ckpt_id`.
    pub async fn checkpoint(&self, sandbox_id: &str) -> Result<String, TransportError> {
        let url = format!("{}/edge/v1/sandboxes/{sandbox_id}/checkpoint", self.base_url);
        let resp = self
            .http
            .post(&url)
            .bearer_auth(&self.api_key)
            .json(&json!({}))
            .send()
            .await
            .map_err(|e| TransportError(format!("chronovm checkpoint failed: {e}")))?;
        let status = resp.status();
        let body = resp
            .text()
            .await
            .map_err(|e| TransportError(format!("chronovm checkpoint read failed: {e}")))?;
        if !status.is_success() {
            return Err(TransportError(format!(
                "chronovm checkpoint HTTP {status}: {}",
                body.chars().take(300).collect::<String>()
            )));
        }
        let v: Value = serde_json::from_str(&body)
            .map_err(|e| TransportError(format!("chronovm checkpoint invalid JSON: {e}")))?;
        v.get("daemon")
            .and_then(|d| d.get("ckpt_id"))
            .or_else(|| v.get("ckpt_id"))
            .or_else(|| v.get("checkpoint_id"))
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .ok_or_else(|| TransportError("chronovm checkpoint response missing ckpt_id".into()))
    }

    /// Delete a ChronoVM sandbox.
    pub async fn delete_sandbox(&self, sandbox_id: &str) -> Result<(), TransportError> {
        let url = format!("{}/edge/v1/sandboxes/{sandbox_id}", self.base_url);
        let resp = self
            .http
            .delete(&url)
            .bearer_auth(&self.api_key)
            .send()
            .await
            .map_err(|e| TransportError(format!("chronovm delete failed: {e}")))?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(TransportError(format!(
                "chronovm delete HTTP {status}: {}",
                body.chars().take(300).collect::<String>()
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn parses_rig_remote_hosts_exec_args() {
        let cmd = parse_args(["sbx-1234abcd", "--sh", "sh -c 'echo hi'"]).unwrap();
        assert_eq!(
            cmd,
            CliCommand::Exec {
                sandbox_id: "sbx-1234abcd".into(),
                command: "sh -c 'echo hi'".into(),
                base_url: None,
                timeout_secs: DEFAULT_TIMEOUT_SECS,
            }
        );

        let cmd2 = parse_args([
            "exec",
            "--sandbox",
            "sbx-9999",
            "--timeout",
            "45",
            "--sh",
            "uname -a",
        ])
        .unwrap();
        assert_eq!(
            cmd2,
            CliCommand::Exec {
                sandbox_id: "sbx-9999".into(),
                command: "uname -a".into(),
                base_url: None,
                timeout_secs: 45,
            }
        );
    }

    #[test]
    fn parses_lifecycle_subcommands() {
        assert_eq!(
            parse_args(["create", "--vcpus", "8", "--memory-mb", "4096"]).unwrap(),
            CliCommand::Create {
                vcpus: 8,
                memory_mb: 4096,
                template: None,
                base_url: None,
            }
        );
        assert_eq!(
            parse_args(["checkpoint", "sbx-1"]).unwrap(),
            CliCommand::Checkpoint {
                sandbox_id: "sbx-1".into(),
                base_url: None,
            }
        );
        assert_eq!(
            parse_args(["fork", "ck-abcd", "--vcpus", "4"]).unwrap(),
            CliCommand::Fork {
                checkpoint_id: "ck-abcd".into(),
                vcpus: 4,
                memory_mb: 2048,
                base_url: None,
            }
        );
        assert_eq!(
            parse_args(["delete", "sbx-1"]).unwrap(),
            CliCommand::Delete {
                sandbox_id: "sbx-1".into(),
                base_url: None,
            }
        );
    }

    #[test]
    fn wraps_and_parses_binary_stdout_and_stderr_and_exit_code() {
        let nonce = "CVMRIG_test_1";
        let wrapped = build_wrapped_command("cat", &StdinMode::Bytes(vec![0, 255, 10]), nonce);
        assert!(wrapped.contains("base64 -d"));
        assert!(wrapped.contains("CVMRIG_test_1:OUT:"));

        let hold = build_wrapped_command("sleep 1", &StdinMode::HoldOpen, nonce);
        assert!(hold.contains("mkfifo"));
        assert!(hold.contains("exec 4<>"));

        let raw = format!(
            "noise before\n{nonce}:OUT:{}\n{nonce}:ERR:{}\n{nonce}:RC:42\n__CMD_DONE__:0\n",
            BASE64.encode([0u8, 1, 2, 255]),
            BASE64.encode(b"permission denied\n")
        );
        let out = parse_framed_output(&raw, nonce).unwrap();
        assert_eq!(out.exit_code, 42);
        assert_eq!(out.stdout, vec![0u8, 1, 2, 255]);
        assert_eq!(out.stderr, b"permission denied\n");
    }

    #[test]
    fn rejects_missing_frame_markers_as_transport_error() {
        let err = parse_framed_output("truncated output", "CVMRIG_missing").unwrap_err();
        assert!(err.to_string().contains("missing stdout frame marker"));
    }

    #[tokio::test]
    async fn mock_edge_exec_and_error_handling() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            // Request 1: exec -> return framed stdout + stderr + rc=7
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 8192];
            let n = sock.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let body_start = req.find("\r\n\r\n").unwrap() + 4;
            let req_json: Value = serde_json::from_str(&req[body_start..]).unwrap();
            let cmd = req_json["command"].as_str().unwrap();
            let marker_pos = cmd.find("CVMRIG_").unwrap();
            let end_pos = cmd[marker_pos..].find(":OUT:").unwrap();
            let nonce = &cmd[marker_pos..marker_pos + end_pos];

            let payload = json!({
                "ok": true,
                "daemon": {
                    "exit_code": 0,
                    "clean_stdout": format!(
                        "{nonce}:OUT:{}\n{nonce}:ERR:{}\n{nonce}:RC:7\n",
                        BASE64.encode(b"hello stdout\n"),
                        BASE64.encode(b"warn stderr\n")
                    )
                }
            })
            .to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                payload.len(),
                payload
            );
            sock.write_all(resp.as_bytes()).await.unwrap();

            // Request 2: HTTP 502 -> transport error
            let (mut sock2, _) = listener.accept().await.unwrap();
            let _ = sock2.read(&mut buf).await.unwrap();
            let resp2 = "HTTP/1.1 502 Bad Gateway\r\nContent-Length: 7\r\nConnection: close\r\n\r\nrestart";
            sock2.write_all(resp2.as_bytes()).await.unwrap();
        });

        let client = ChronoVmClient::new(format!("http://{addr}"), "cvm_test_key", 30).unwrap();
        let out = client
            .exec_rig("sbx-test", "echo hi", &StdinMode::Empty, 30)
            .await
            .unwrap();
        assert_eq!(out.exit_code, 7);
        assert_eq!(out.stdout, b"hello stdout\n");
        assert_eq!(out.stderr, b"warn stderr\n");

        let err = client
            .exec_rig("sbx-test", "echo fail", &StdinMode::Empty, 30)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("HTTP 502"));
        server.await.unwrap();
    }
}
