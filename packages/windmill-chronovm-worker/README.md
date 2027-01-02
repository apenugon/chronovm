# windmill-chronovm-worker

**Pure-Rust community adapter crate for [windmill-labs/windmill](https://github.com/windmill-labs/windmill)**: run untrusted Windmill scripts and parallel AI-agent flow steps inside isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVMs on ChronoVM — hardware-isolated script execution, Merkle CoW flow-state checkpoints with parallel N-way branch fanout (up to 32 vCPU), and `$0/hr` human-approval suspension.

## Overview

Windmill workers execute scripts on shared runners and flow steps mutate live state. This crate gives you:

- **Hardware isolation**: every worker is a real KVM microVM — untrusted Windmill script code, native toolchains, and AI-agent flow steps can never touch your host.
- **Merkle CoW flow-state checkpoints**: snapshot a worker in ~7 ms (no data copied) and fan out N parallel flow branches in ~11 ms each to run candidate AI-agent steps concurrently, then keep the winner.
- **`$0/hr` human-approval suspension**: idle workers awaiting approval sleep at zero cost and resume in milliseconds — pause a flow indefinitely without burning credits.
- **`WindmillKvmWorker` trait / `ChronoVmWindmillWorker`**: `provision_worker`, `put_script`, `get_artifact`, `execute_job` (POSIX `export` env + cwd, language-aware interpreter invocation for Python/Bash/TypeScript/Rust/Go), `snapshot_flow_state`, `fanout_flow_branches` (N parallel CoW branches from isolated engine clones, each registered on **both** the parent engine and the parent domain tracker map), `suspend_for_approval`, `resume_after_approval`, `teardown_worker`, `teardown_all`.
- **`ChronoVmEngine` + `ChronoVmClient` helpers**: the Edge REST machinery — sentinel-framed exit codes, base64 file transport, idempotent destroy (404 = success), `rustls-tls` (zero OpenSSL).

## Quickstart

### Zero-Signup Trial Key (~7 ms)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"windmill-worker","purpose":"workflows"}'
```

Returns a `cvm_trk_*` key good for ~30+ real KVM microVM runs (24h TTL, `$0.25` credit, 1 concurrent 2-vCPU/2-GiB VM).

### Installation

```toml
[dependencies]
windmill-chronovm-worker = { git = "https://github.com/apenugon/chronovm", package = "windmill-chronovm-worker" }
tokio = { version = "1", features = ["full"] }
```

### Run a Script Job in a Remote Worker

```rust,no_run
use windmill_chronovm_worker::{
    ChronoVmWindmillWorker, WindmillKvmWorker, WindmillWorkerSpec,
    WindmillJobSpec, WindmillScriptLanguage,
};

#[tokio::main]
async fn main() -> Result<(), windmill_chronovm_worker::Error> {
    let worker = ChronoVmWindmillWorker::from_api_key("cvm_trk_your_key")?;

    // Provision a hardware-isolated script worker.
    let w = worker
        .provision_worker(&WindmillWorkerSpec::new("windmill-scripts-1", "/workspace"))
        .await?;

    // Put a script, execute a job (env + cwd honored), fetch an artifact.
    worker.put_script("windmill-scripts-1", Some("/workspace/report.py"), b"print('ok')").await?;
    let result = worker
        .execute_job(
            "windmill-scripts-1",
            &WindmillJobSpec::new("report", WindmillScriptLanguage::Python, "echo windmill-ok")
                .with_cwd("/workspace")
                .with_env("WINDMILL_JOB", "remote-kvm")
                .with_timeout(300),
        )
        .await?;
    assert!(result.is_success());
    worker.put_script("windmill-scripts-1", Some("/workspace/out.txt"), b"done").await?;
    let _bytes = worker.get_artifact("windmill-scripts-1", "/workspace/out.txt").await?;

    // Suspend awaiting human approval at $0/hr, then resume.
    worker.suspend_for_approval("windmill-scripts-1").await?;
    worker.resume_after_approval("windmill-scripts-1").await?;

    worker.teardown_all().await?;
    Ok(())
}
```

## Merkle CoW Flow-Branch Fanout

Evaluate N candidate AI-agent flow steps in parallel without N copies of the workspace:

```mermaid
flowchart LR
    A["provision_worker"] --> B["put_script / execute_job"]
    B --> C["snapshot_flow_state (Merkle CoW, ~7 ms)"]
    C --> D["fanout_flow_branches (N x ~11 ms forks)"]
    D --> E1["branch 0: job A"]
    D --> E2["branch 1: job B"]
    D --> E3["branch N: job ..."]
    E1 --> F["FlowBranchReport"]
    E2 --> F
    E3 --> F
    F --> G["keep winner, destroy rest"]
```

1. **Seed the baseline**: push scripts in with `put_script` and warm up with `execute_job`.
2. **Flow-state snapshot**: `snapshot_flow_state` produces a Merkle CoW checkpoint id in ~7 ms — no data is copied — and records a `FlowCheckpoint` with a dedup `cache_key` in the domain tracker.
3. **Fan out**: `fanout_flow_branches` forks N microVMs from that checkpoint in ~11 ms each (up to `MAX_FANOUT_WIDTH` = 32). Each fork runs on an isolated engine clone (shared HTTP pool, per-branch registry), and every branch is registered on the **parent engine** (`register_sandbox`) **and** the **parent domain tracker map** so later `get_artifact` / `execute_job` / `teardown_worker` calls on forked branches resolve branch ids cleanly.
4. **Diverge**: each branch runs its `WindmillJobSpec` concurrently; results are tallied into a `FlowBranchReport` (`passed` / `failed`).
5. **Keep the winner**: exec/read the surviving branch, then `teardown_all` the rest.

## API

### `WindmillKvmWorker` Trait

```rust
#[async_trait]
pub trait WindmillKvmWorker: Send + Sync {
    fn worker_name(&self) -> &'static str;
    async fn provision_worker(&self, spec: &WindmillWorkerSpec) -> Result<WindmillWorker, Error>;
    async fn put_script(&self, worker_id: &str, script_path: Option<&str>, bytes: &[u8]) -> Result<String, Error>;
    async fn get_artifact(&self, worker_id: &str, guest_path: &str) -> Result<Vec<u8>, Error>;
    async fn execute_job(&self, worker_id: &str, job: &WindmillJobSpec) -> Result<WindmillJobResult, Error>;
    async fn snapshot_flow_state(&self, worker_id: &str, cache_key: &str) -> Result<FlowCheckpoint, Error>;
    async fn fanout_flow_branches(&self, worker_id: &str, ckpt: &FlowCheckpoint, jobs: &[WindmillJobSpec]) -> Result<FlowBranchReport, Error>;
    async fn suspend_for_approval(&self, worker_id: &str) -> Result<(), Error>;
    async fn resume_after_approval(&self, worker_id: &str) -> Result<(), Error>;
    async fn teardown_worker(&self, worker_id: &str) -> Result<(), Error>;
    async fn teardown_all(&self) -> Result<(), Error>;
}
```

`execute_job` wraps the command in POSIX `export 'KEY'='value'` statements joined with `&&` (worker-level `env_vars` first, job-level `env` wins), honors `cwd` via `cd '<dir>' && ...` (defaulting to the worker `workdir`), applies `timeout <secs> sh -c ...` from `job.timeout_secs`, and — when a language interpreter invocation is relevant — invokes the script through the Windmill language prefix (`python3`, `sh`, `deno run`, `rustup script`, `go run`). Exit codes are recovered from the `__WINDMILL_CVM_EXIT__:` sentinel appended to every exec.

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
1. **`live_windmill_full_lifecycle`**: `provision_worker` → `put_script` → `execute_job` (env + cwd, standard POSIX shell + python3 commands in `coding-agent`) → `get_artifact` → `snapshot_flow_state` → 2x parallel CoW `fanout_flow_branches` (+ CoW inheritance + exec on forked branch) → `suspend_for_approval`/`resume_after_approval` → `teardown_worker` × 3 + `teardown_all`.
2. **`live_windmill_idempotent_teardown_unknown_worker`**: tearing down a worker that was never provisioned succeeds.

## Constraints

- **Pure Rust** (edition 2021, `#![forbid(unsafe_code)]`)
- **Apache-2.0 license**
- **Zero OpenSSL** (`reqwest` with `rustls-tls`)
- **Zero `.unwrap()` / `.expect()`** in `src/`
- **133 unit tests**: language/worker-spec/job-spec/checkpoint/report validation, cache-keyed `FlowCheckpoint`, POSIX shell quoting & `export` env wrapping, sentinel extraction, base64 I/O, error mapping, config builders, serde roundtrips, fanout report tallies, offline registry/engine/client behavior
- **7 lib-internal unit tests** in `src/lib.rs`
- **1 `no_run` doc test** in `src/lib.rs`
- **2 live E2E tests** (`cargo test --test live_e2e -- --ignored`)

## Development

```bash
cd packages/windmill-chronovm-worker
cargo clippy --all-targets -- -D warnings
cargo test
```

## Links

- [ChronoVM Homepage](https://chronovm.com)
- [Windmill](https://github.com/windmill-labs/windmill)
- [GitHub Repository](https://github.com/apenugon/chronovm)