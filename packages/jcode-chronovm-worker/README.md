# `jcode-chronovm-worker`

Pure-Rust [ChronoVM](https://chronovm.com) worker implementing [`1jehuang/jcode`](https://github.com/1jehuang/jcode)'s `JCODE_EXEC_WORKER` remote execution seam (`crates/jcode-app-core/src/tool/remote_exec.rs`), backed by ChronoVM bare-metal AMD EPYC Zen 5 / Linux 6.12 KVM microVMs with Merkle CoW `checkpoint`/`fork` and `$0/hr` idle `sleep`/`wake` superpowers.

- **Pure Rust, zero OpenSSL, zero `unsafe`** (`#![forbid(unsafe_code)]`, `reqwest` + `rustls-tls`, `tokio`, `serde`, `thiserror`)
- **Library API** (`ChronoVmJcodeWorker`, `handle_ndjson_line()`) **and** a real **binary** (`chronovm-jcode-worker`) that speaks NDJSON on stdin/stdout
- **Mirrors jcode's contract exactly**: `WORKER_ENV`, `WORKDIR_ENV`, `ENV_NAME_ENV`, `ROUTED_TOOLS` (`bash`, `read`, `write`, `edit`, `apply_patch`, `agentgrep`), `SessionWorkerConfig`, `WorkerEnvInfo`, `RemoteHookOutcome`, and the `ProbeEnv` / `RunHook` / `CallTool` / `Checkpoint` / `Fork` / `Sleep` / `Wake` / `Shutdown` NDJSON protocol
- **MIT license** (matching `1jehuang/jcode`)

## Quickstart

Point jcode at the worker binary via the `JCODE_EXEC_WORKER` environment variable:

```bash
# Build the worker
cargo build --release -p jcode-chronovm-worker

# Provide a ChronoVM API key (free Starter tier, no credit card)
export CHRONOVM_API_KEY=cvm_...

# Tell jcode to route tools through the remote worker
export JCODE_EXEC_WORKER=chronovm-jcode-worker

# Optionally set the working directory and environment name
export JCODE_EXEC_WORKDIR=/work
export JCODE_EXEC_ENV_NAME=chronovm
```

Get a free API key ($5 starter credit) via 1-click GitHub OAuth at **[chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register)** or mint a zero-browser agent trial key:

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"jcode-agent"}'
```

## Library usage

```rust
use jcode_chronovm_worker::{ChronoVmConfig, ChronoVmJcodeWorker};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = ChronoVmConfig::from_env()?;
    let worker = ChronoVmJcodeWorker::new(cfg)?;

    // Speak the NDJSON protocol line by line.
    let resp = worker
        .handle_ndjson_line(r#"{"id":"1","action":"probeEnv"}"#)
        .await;
    println!("{resp:?}");

    // Or call the high-level API directly.
    let out = worker
        .exec("echo hello from Zen 5 KVM", None, Some(30))
        .await?;
    println!("exit={} stdout={}", out.exit_code, out.stdout.trim());

    // Merkle CoW checkpoint + branch fork
    let ckpt = worker.checkpoint().await?;
    let forked = worker.fork().await?;

    // Clean up: destroy both VMs.
    worker.destroy().await?;
    worker.destroy_sandbox_by_id(&forked).await?;
    let _ = ckpt;
    Ok(())
}
```

## NDJSON protocol

The worker reads one JSON request per line on stdin and writes one JSON response per line on stdout:

| Action | Description |
|--------|-------------|
| `probeEnv` | Report `{ os, arch, hostname, working_dir, git_branch }` |
| `runHook` | Run a shell command → `{ exit_code, stdout, stderr, timed_out }` |
| `callTool` | Invoke a routed tool (`bash`, `read`, `write`, `edit`, `apply_patch`, `agentgrep`) |
| `checkpoint` | Merkle CoW checkpoint → `{ ckpt_id }` |
| `fork` | Fork a new VM from the checkpoint → `{ sandbox_id }` |
| `sleep` | Hibernate at `$0/hr` |
| `wake` | Resume a hibernated VM |
| `shutdown` | Destroy the sandbox and exit |

Example request/response:

```json
{"id":"1","action":"callTool","tool":"bash","input":{"command":"ls"}}
{"id":"1","ok":true,"result":{"exit_code":0,"stdout":"...","stderr":"","timed_out":false}}
```

## ChronoVM Edge REST

Every sandbox lifecycle call goes through the ChronoVM Edge REST API (default base URL `https://chronovm.com`, overridable via `CHRONOVM_BASE_URL`):

| Method | Path | Body |
|--------|------|------|
| `POST` | `/edge/v1/sandboxes` | `{"template","vcpus","mem_mib"}` (forking passes `ckpt_id` as `template`) |
| `POST` | `/edge/v1/sandboxes/{id}/exec` | `{"command":"..."}` |
| `POST` | `/edge/v1/sandboxes/{id}/checkpoint` | `{}` → `daemon.ckpt_id` |
| `POST` | `/edge/v1/sandboxes/{id}/sleep` | `{}` |
| `POST` | `/edge/v1/sandboxes/{id}/wake` | `{}` |
| `DELETE` | `/edge/v1/sandboxes/{id}` | — (404 is idempotent OK) |

## Hosted service notice

This worker talks to the hosted ChronoVM Edge REST service at <https://chronovm.com>. A free Starter tier (no credit card) is available at <https://chronovm.com/studio?tab=billing>. Self-hosted Edge is also supported via `CHRONOVM_BASE_URL`.

## Verification

```bash
cargo clippy --all-targets -- -D warnings
cargo test
cargo test --test live_e2e --no-run
```

Live end-to-end test (requires `CHRONOVM_API_KEY`):

```bash
CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored
```