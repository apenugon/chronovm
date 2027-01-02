//! `chronovm-jcode-worker` — a real NDJSON worker binary implementing
//! `1jehuang/jcode`'s `JCODE_EXEC_WORKER` remote execution seam on top of
//! ChronoVM bare-metal AMD Zen 5 Linux microVMs.
//!
//! Reads newline-delimited [`WorkerRequest`] lines from stdin, dispatches
//! them through [`ChronoVmJcodeWorker::handle_ndjson_line`], and writes
//! newline-delimited [`WorkerResponse`] lines to stdout. Exits cleanly on
//! stdin EOF or a `Shutdown` request (which also destroys the sandbox).
//!
//! ```bash
//! export JCODE_EXEC_WORKER=chronovm-jcode-worker
//! ```

use std::io::{self, Write};
use std::process::ExitCode;

use jcode_chronovm_worker::{ChronoVmConfig, ChronoVmJcodeWorker};
use tokio::io::{AsyncBufReadExt, BufReader};

#[tokio::main]
async fn main() -> ExitCode {
    // Build the worker config from the environment. A missing API key is
    // tolerated for `ProbeEnv`-only sessions, but we require it up front so
    // failures are loud rather than per-request.
    let cfg = match ChronoVmConfig::from_env() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("chronovm-jcode-worker: {e}");
            return ExitCode::FAILURE;
        }
    };
    let worker = match ChronoVmJcodeWorker::new(cfg) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("chronovm-jcode-worker: failed to init: {e}");
            return ExitCode::FAILURE;
        }
    };

    let stdin = tokio::io::stdin();
    let mut reader = BufReader::new(stdin);
    let mut line = String::new();
    let stdout = io::stdout();
    let mut out = stdout.lock();

    loop {
        line.clear();
        match reader.read_line(&mut line).await {
            Ok(0) => break, // EOF
            Ok(_) => {}
            Err(e) => {
                eprintln!("chronovm-jcode-worker: stdin read error: {e}");
                break;
            }
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let response = worker.handle_ndjson_line(trimmed).await;
        // Detect a Shutdown request so we can exit the loop cleanly after
        // responding (the sandbox is already destroyed by dispatch).
        let was_shutdown = serde_json::from_str::<serde_json::Value>(trimmed)
            .ok()
            .and_then(|v| v.get("action").and_then(|a| a.as_str()).map(str::to_string))
            .is_some_and(|a| a == "shutdown");

        match response.to_ndjson_line() {
            Ok(line) => {
                if writeln!(out, "{line}").is_err() {
                    break;
                }
                let _ = out.flush();
            }
            Err(e) => {
                eprintln!("chronovm-jcode-worker: response serialize error: {e}");
                break;
            }
        }

        if was_shutdown {
            break;
        }
    }

    // Best-effort cleanup: destroy any sandbox still alive.
    let _ = worker.destroy().await;

    ExitCode::SUCCESS
}