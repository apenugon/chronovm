# screenpipe-chronovm-pipe

**Pure-Rust community adapter crate for [screenpipe/screenpipe](https://github.com/screenpipe/screenpipe)**: offload untrusted Screenpipe community pipes, browser actions, and parallel agent verification workflows into isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVMs on ChronoVM — hardware-isolated pipe execution, JSON context sync, Merkle CoW pipe-state checkpoints with parallel CoW variant fanout, and `$0/hr` sleep between pipe triggers.

## Overview

Screenpipe pipes run locally on the user's laptop. This crate gives you:

- **Hardware isolation**: every pipe VM is a real KVM microVM — untrusted community pipes, browser actions, and parallel agent workflows can never touch your host.
- **JSON context sync**: push OCR frames, transcript chunks, app name, and window title into the microVM as a JSON payload the pipe can read.
- **Merkle CoW pipe-state checkpoints**: snapshot a pipe VM in ~7 ms (no data copied) and fan out N parallel CoW variants in ~11 ms each to run candidate pipe implementations concurrently, then keep the winner.
- **`$0/hr` sleep between triggers**: idle pipe VMs sleep at zero cost and wake in milliseconds — pause indefinitely without burning credits.
- **`PipeTrustPolicy` / `PipeOffloadDecision`**: decide whether a pipe runs locally or offloads to ChronoVM based on trust level, network/browser actions, and burst compute.
- **`ScreenpipeKvmBackend` trait / `ChronoVmScreenpipeBackend`**: `provision_pipe_vm`, `sync_context_json`, `read_pipe_output`, `execute_pipe` (POSIX `export` env + cwd), `snapshot_pipe_state`, `fanout_pipe_variants_cow` (N parallel CoW forks from isolated engine clones, each registered on **both** the parent engine and the parent domain tracker map), `sleep_between_triggers`, `wake_for_trigger`, `destroy_pipe_vm`, `destroy_all`.
- **`ChronoVmEngine` + `ChronoVmClient` helpers**: the Edge REST machinery — sentinel-framed exit codes, base64 file transport, idempotent destroy (404 = success), `rustls-tls` (zero OpenSSL).

## Quickstart

### Zero-Signup Trial Key (~7 ms)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"screenpipe-pipe","purpose":"pipes"}'
```

Returns a `cvm_trk_*` key good for ~30+ real KVM microVM runs (24h TTL, `$0.25` credit, 1 concurrent 2-vCPU/2-GiB VM).

### Installation

```toml
[dependencies]
screenpipe-chronovm-pipe = { git = "https://github.com/apenugon/chronovm", package = "screenpipe-chronovm-pipe" }
tokio = { version = "1", features = ["full"] }
```

### Run a Pipe in a Remote VM

```rust,no_run
use screenpipe_chronovm_pipe::{
    ChronoVmScreenpipeBackend, ScreenpipeKvmBackend, PipeTrustPolicy,
    PipeContextPayload, PipeRunSpec,
};

#[tokio::main]
async fn main() -> Result<(), screenpipe_chronovm_pipe::Error> {
    let backend = ChronoVmScreenpipeBackend::from_api_key("cvm_trk_your_key")?;

    // Provision a hardware-isolated pipe VM.
    let vm = backend
        .provision_pipe_vm("community-pipe-1", "/workspace", &PipeTrustPolicy::default_for_community_pipes())
        .await?;

    // Sync context JSON (OCR frames, transcripts, app info).
    backend
        .sync_context_json(
            "community-pipe-1",
            &PipeContextPayload::new()
                .with_ocr_frames(vec!["Hello world".to_string()])
                .with_app_name("Firefox"),
        )
        .await?;

    // Execute a pipe command (env + cwd honored).
    let outcome = backend
        .execute_pipe(
            "community-pipe-1",
            &PipeRunSpec::new("extract-text", "echo hello-from-pipe")
                .with_timeout(60),
        )
        .await?;
    assert_eq!(outcome.exit_code, 0);

    // Sleep between triggers at $0/hr, then wake for the next trigger.
    backend.sleep_between_triggers("community-pipe-1").await?;
    backend.wake_for_trigger("community-pipe-1").await?;

    backend.destroy_all().await?;
    Ok(())
}
```

## Merkle CoW Pipe-Variant Fanout

Evaluate N candidate pipe implementations in parallel without N copies of the workspace:

```mermaid
flowchart LR
    A["provision_pipe_vm"] --> B["sync_context_json / execute_pipe"]
    B --> C["snapshot_pipe_state (Merkle CoW, ~7 ms)"]
    C --> D["fanout_pipe_variants_cow (N x ~11 ms forks)"]
    D --> E1["variant 0: pipe A"]
    D --> E2["variant 1: pipe B"]
    D --> E3["variant N: pipe ..."]
    E1 --> F["PipeSwarmReport"]
    E2 --> F
    E3 --> F
    F --> G["keep winner, destroy rest"]
```

1. **Seed the baseline**: push context in with `sync_context_json` and warm up with `execute_pipe`.
2. **Pipe-state snapshot**: `snapshot_pipe_state` produces a Merkle CoW checkpoint id in ~7 ms — no data is copied — and records a `PipeCheckpoint` with a dedup `cache_key` in the domain tracker.
3. **Fan out**: `fanout_pipe_variants_cow` forks N microVMs from that checkpoint in ~11 ms each (up to `MAX_FANOUT_WIDTH` = 32). Each fork runs on an isolated engine clone (shared HTTP pool, per-variant registry), and every variant is registered on the **parent engine** (`register_sandbox`) **and** the **parent domain tracker map** so later `read_pipe_output` / `execute_pipe` / `destroy_pipe_vm` calls on forked variants resolve variant ids cleanly.
4. **Diverge**: each variant runs its `PipeRunSpec` concurrently; results are tallied into a `PipeSwarmReport` (`passed` / `failed`).
5. **Keep the winner**: exec/read the surviving variant, then `destroy_all` the rest.

## API

### `ScreenpipeKvmBackend` Trait

```rust
#[async_trait]
pub trait ScreenpipeKvmBackend: Send + Sync {
    fn backend_name(&self) -> &'static str;
    async fn provision_pipe_vm(&self, pipe_id: &str, workdir: &str, policy: &PipeTrustPolicy) -> Result<ScreenpipePipeVm, Error>;
    async fn sync_context_json(&self, pipe_id: &str, context: &PipeContextPayload) -> Result<(), Error>;
    async fn read_pipe_output(&self, pipe_id: &str, guest_path: &str) -> Result<Vec<u8>, Error>;
    async fn execute_pipe(&self, pipe_id: &str, spec: &PipeRunSpec) -> Result<PipeRunOutcome, Error>;
    async fn snapshot_pipe_state(&self, pipe_id: &str, cache_key: &str) -> Result<PipeCheckpoint, Error>;
    async fn fanout_pipe_variants_cow(&self, pipe_id: &str, ckpt: &PipeCheckpoint, variants: &[PipeRunSpec]) -> Result<PipeSwarmReport, Error>;
    async fn sleep_between_triggers(&self, pipe_id: &str) -> Result<(), Error>;
    async fn wake_for_trigger(&self, pipe_id: &str) -> Result<(), Error>;
    async fn destroy_pipe_vm(&self, pipe_id: &str) -> Result<(), Error>;
    async fn destroy_all(&self) -> Result<(), Error>;
}
```

`execute_pipe` wraps the command in POSIX `export 'KEY'='value'` statements joined with `&&`, honors `cwd` via `cd '<dir>' && ...` (defaulting to the pipe VM `workdir`), applies `timeout <secs> sh -c ...` from `spec.timeout_secs`. Exit codes are recovered from the `__SCREENPIPE_CVM_EXIT__:` sentinel appended to every exec.

### Configuration

Environment variables:

- `CHRONOVM_API_KEY` — Bearer API key (required).
- `CHRONOVM_BASE_URL` — Override base URL (default: `https://chronovm.com`).
- `CHRONOVM_WORKDIR` — Default workdir (default: `/workspace`).

## Live Tests

Two E2E tests cover the full lifecycle. Run them with a live ChronoVM API key:

```bash
export CHRONOVM_API_KEY="cvm_trk_your_key"
cargo test --test live_e2e -- --ignored
```

**Coverage:**
1. **`live_screenpipe_full_lifecycle`**: `provision_pipe_vm` → `sync_context_json` → `execute_pipe` (env + cwd, standard POSIX shell commands in `coding-agent`) → `read_pipe_output` → `snapshot_pipe_state` → 2x parallel CoW `fanout_pipe_variants_cow` (+ CoW inheritance) → `sleep_between_triggers`/`wake_for_trigger` → `destroy_pipe_vm` × 3 + `destroy_all`.
2. **`live_screenpipe_idempotent_destroy_unknown_pipe`**: destroying a pipe that was never provisioned succeeds.

## Constraints

- **Pure Rust** (edition 2021, `#![forbid(unsafe_code)]`)
- **Apache-2.0 license**
- **Zero OpenSSL** (`reqwest` with `rustls-tls`)
- **Zero `.unwrap()` / `.expect()`** in `src/`
- **96 unit tests**: trust policy/decision validation, context JSON roundtrip, run spec validation, checkpoint validation, swarm report tallies, POSIX shell quoting & `export` env wrapping, sentinel extraction, base64 I/O, error mapping, config builders, serde roundtrips, offline registry/engine/backend behavior
- **5 lib-internal unit tests** in `src/lib.rs`
- **1 `no_run` doc test** in `src/lib.rs`
- **2 live E2E tests** (`cargo test --test live_e2e -- --ignored`)

## Development

```bash
cd packages/screenpipe-chronovm-pipe
cargo clippy --all-targets -- -D warnings
cargo test
```

## Links

- [ChronoVM Homepage](https://chronovm.com)
- [Screenpipe](https://github.com/screenpipe/screenpipe)
- [GitHub Repository](https://github.com/apenugon/chronovm)