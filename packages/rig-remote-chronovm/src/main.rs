use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;
use std::time::Duration;

use rig_remote_chronovm::{
    parse_args, ChronoVmClient, CliCommand, StdinMode, DEFAULT_BASE_URL, TRANSPORT_FAILED,
};
use tokio::io::AsyncReadExt;

/// Probe stdin without blocking forever on Rig's `hold = true` `spawn` pipes:
/// - TTY -> `StdinMode::Empty`
/// - Immediate EOF (0 bytes) -> `StdinMode::Empty`
/// - Data arrives within 25 ms -> drain until EOF -> `StdinMode::Bytes`
/// - Pipe stays open with 0 bytes after 25 ms -> `StdinMode::HoldOpen` (returns stdin handle to monitor cancellation)
async fn probe_stdin() -> (StdinMode, Option<tokio::io::Stdin>) {
    if io::stdin().is_terminal() {
        return (StdinMode::Empty, None);
    }

    let mut stdin = tokio::io::stdin();
    let mut first = [0u8; 4096];
    match tokio::time::timeout(Duration::from_millis(25), stdin.read(&mut first)).await {
        Ok(Ok(0)) => (StdinMode::Empty, None),
        Ok(Ok(n)) => {
            let mut buf = Vec::with_capacity(n + 4096);
            buf.extend_from_slice(&first[..n]);
            let _ = stdin.read_to_end(&mut buf).await;
            (StdinMode::Bytes(buf), None)
        }
        Ok(Err(_)) => (StdinMode::Empty, None),
        Err(_) => (StdinMode::HoldOpen, Some(stdin)),
    }
}

fn resolve_base_url(flag: Option<String>) -> String {
    flag.or_else(|| std::env::var("CHRONOVM_BASE_URL").ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| DEFAULT_BASE_URL.to_owned())
}

fn resolve_api_key() -> String {
    std::env::var("CHRONOVM_API_KEY").unwrap_or_default()
}

fn fail(msg: impl AsRef<str>) -> ExitCode {
    let _ = writeln!(io::stderr(), "{}", msg.as_ref());
    ExitCode::from(TRANSPORT_FAILED as u8)
}

#[tokio::main]
async fn main() -> ExitCode {
    let cmd = match parse_args(std::env::args().skip(1)) {
        Ok(c) => c,
        Err(e) => return fail(e.to_string()),
    };

    let api_key = resolve_api_key();

    match cmd {
        CliCommand::Exec {
            sandbox_id,
            command,
            base_url,
            timeout_secs,
        } => {
            let client = match ChronoVmClient::new(resolve_base_url(base_url), api_key, timeout_secs) {
                Ok(c) => c,
                Err(e) => return fail(e.to_string()),
            };

            let (stdin_mode, hold_stdin) = probe_stdin().await;

            let outcome = if let Some(mut held) = hold_stdin {
                // Rig holds stdin open for `spawn` and closes it to cancel.
                let mut cancel_buf = [0u8; 64];
                tokio::select! {
                    res = client.exec_rig(&sandbox_id, &command, &stdin_mode, timeout_secs) => res,
                    _ = held.read(&mut cancel_buf) => {
                        return ExitCode::from(143u8);
                    }
                }
            } else {
                client
                    .exec_rig(&sandbox_id, &command, &stdin_mode, timeout_secs)
                    .await
            };

            match outcome {
                Ok(out) => {
                    if !out.stdout.is_empty() {
                        let _ = io::stdout().write_all(&out.stdout);
                        let _ = io::stdout().flush();
                    }
                    if !out.stderr.is_empty() {
                        let _ = io::stderr().write_all(&out.stderr);
                        let _ = io::stderr().flush();
                    }
                    // Exit 255 is reserved for Rig's TRANSPORT_FAILED; clamp remote 255 to 254.
                    let code = match out.exit_code {
                        c if c < 0 => 1u8,
                        255 => 254u8,
                        c => (c & 0xff) as u8,
                    };
                    ExitCode::from(code)
                }
                Err(e) => fail(e.to_string()),
            }
        }
        CliCommand::Create {
            vcpus,
            memory_mb,
            template,
            base_url,
        } => {
            let client = match ChronoVmClient::new(resolve_base_url(base_url), api_key, 60) {
                Ok(c) => c,
                Err(e) => return fail(e.to_string()),
            };
            match client
                .create_sandbox(vcpus, memory_mb, template.as_deref())
                .await
            {
                Ok(id) => {
                    println!("{id}");
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e.to_string()),
            }
        }
        CliCommand::Checkpoint {
            sandbox_id,
            base_url,
        } => {
            let client = match ChronoVmClient::new(resolve_base_url(base_url), api_key, 60) {
                Ok(c) => c,
                Err(e) => return fail(e.to_string()),
            };
            match client.checkpoint(&sandbox_id).await {
                Ok(ckpt) => {
                    println!("{ckpt}");
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e.to_string()),
            }
        }
        CliCommand::Fork {
            checkpoint_id,
            vcpus,
            memory_mb,
            base_url,
        } => {
            let client = match ChronoVmClient::new(resolve_base_url(base_url), api_key, 60) {
                Ok(c) => c,
                Err(e) => return fail(e.to_string()),
            };
            match client
                .create_sandbox(vcpus, memory_mb, Some(&checkpoint_id))
                .await
            {
                Ok(id) => {
                    println!("{id}");
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e.to_string()),
            }
        }
        CliCommand::Delete {
            sandbox_id,
            base_url,
        } => {
            let client = match ChronoVmClient::new(resolve_base_url(base_url), api_key, 60) {
                Ok(c) => c,
                Err(e) => return fail(e.to_string()),
            };
            match client.delete_sandbox(&sandbox_id).await {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => fail(e.to_string()),
            }
        }
    }
}
