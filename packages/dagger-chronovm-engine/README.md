# dagger-chronovm-engine

**Pure-Rust community adapter crate for [dagger/dagger](https://github.com/dagger/dagger)**: execute Dagger pipeline steps and parallel agent container-use environments inside isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVMs on ChronoVM — hardware-isolated CI/CD execution, Merkle CoW layer checkpoints with parallel N-way step/agent fanout (up to 32 vCPU), and `$0/hr` idle freeze.

## Overview

Dagger pipelines mutate your real working tree and run steps on your real shell. This crate gives you:

- **Hardware isolation**: every environment is a real KVM microVM — pipeline steps, untrusted container-use code, and native toolchains can never touch your host.
- **Merkle CoW layer checkpoints**: snapshot an environment in ~7 ms (no data copied) and fan out N parallel branches in ~11 ms each to run candidate steps/agents concurrently, then keep the winner.
- **`$0/hr` freezing**: idle environments sleep at zero cost and resume in milliseconds — cancel a long build, keep the session.
- **`DaggerKvmEngine` trait / `ChronoVmDaggerEngine`**: `create_env`, `import_file`, `export_file`, `run_step` (POSIX `export` env + cwd), `checkpoint_layer`, `fanout_steps_cow` (N parallel CoW branches from isolated engine clones, each registered on **both** the parent engine and the parent domain tracker map), `pause_env`, `resume_env`, `destroy_env`, `destroy_all`.
- **`ChronoVmEngine` + `ChronoVmClient` helpers**: the Edge REST machinery — sentinel-framed exit codes, base64 file transport, idempotent destroy (404 = success), `rustls-tls` (zero OpenSSL).

## Quickstart

### Zero-Signup Trial Key (~7 ms)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"dagger-engine","purpose":"ci-cd"}'
```

Returns a `cvm_trk_*` key good for ~30+ real KVM microVM runs (24h TTL, `$0.25` credit, 1 concurrent 2-vCPU/2-GiB VM).

### Installation

```toml
[dependencies]
dagger-chronovm-engine = { git = "https://github.com/apenugon/chronovm", package = "dagger-chronovm-engine" }
tokio = { version = "1", features = ["full"] }
```

### Run a Pipeline in a Remote Environment

```rust,no_run
use dagger_chronovm_engine::{
    ChronoVmDaggerEngine, DaggerKvmEngine, DaggerEnvSpec, DaggerEnvReason, PipelineStep,
};

#[tokio::main]
async fn main() -> Result<(), dagger_chronovm_engine::Error> {
    let engine = ChronoVmDaggerEngine::from_api_key("cvm_trk_your_key")?;

    // Create a hardware-isolated pipeline environment.
    let env = engine
        .create_env(
            &DaggerEnvSpec::new("dagger-ci-1", "/workspace")
                .with_reason(DaggerEnvReason::ParallelCoWFanout)
                .with_env("CI", "true"),
        )
        .await?;

    // Import a file, run a step, export a file.
    engine.import_file("dagger-ci-1", "/workspace/Dagger.json", b"{}").await?;
    let result = engine
        .run_step(
            "dagger-ci-1",
            &PipelineStep::new("build", "cargo build --release")
                .with_cwd("/workspace")
                .with_env("CARGO_TERM_COLOR", "never")
                .with_timeout(300),
        )
        .await?;
    assert!(result.is_success());
    let _bytes = engine.export_file("dagger-ci-1", "/workspace/Dagger.json").await?;

    // Freeze idle environments at $0/hr.
    engine.pause_env("dagger-ci-1").await?;
    engine.resume_env("dagger-ci-1").await?;

    engine.destroy_all().await?;
    Ok(())
}
```

## Merkle CoW Layer Checkpointing Flow

Evaluate N candidate pipeline steps or agent environments in parallel without N copies of the workspace:

```mermaid
flowchart LR
    A["create_env"] --> B["import_file / run_step"]
    B --> C["checkpoint_layer (Merkle CoW, ~7 ms)"]
    C --> D["fanout_steps_cow (N x ~11 ms forks)"]
    D --> E1["branch 0: step A"]
    D --> E2["branch 1: step B"]
    D --> E3["branch N: step ..."]
    E1 --> F["PipelineFanoutReport"]
    E2 --> F
    E3 --> F
    F --> G["keep winner, destroy rest"]
```

1. **Seed the baseline**: push files in with `import_file` and run setup steps with `run_step`.
2. **Layer checkpoint**: `checkpoint_layer` produces a Merkle CoW checkpoint id in ~7 ms — no data is copied — and records a `LayerCheckpoint` with a dedup `cache_key` in the domain tracker.
3. **Fan out**: `fanout_steps_cow` forks N microVMs from that checkpoint in ~11 ms each (up to `MAX_FANOUT_WIDTH` = 32). Each fork runs on an isolated engine clone (shared HTTP pool, per-branch registry), and every branch is registered on the **parent engine** (`register_sandbox`) **and** the **parent domain tracker map** so later `export_file` / `run_step` / `destroy_env` calls on forked branches resolve branch ids cleanly.
4. **Diverge**: each branch runs its `PipelineStep` concurrently; results are tallied into a `PipelineFanoutReport` (`passed` / `failed`).
5. **Keep the winner**: exec/read the surviving branch, then `destroy_all` the rest.

```rust,no_run
use dagger_chronovm_engine::{ChronoVmDaggerEngine, DaggerKvmEngine, PipelineStep};

# async fn fanout() -> Result<(), dagger_chronovm_engine::Error> {
# let engine = ChronoVmDaggerEngine::from_api_key("cvm_trk_demo_key")?;
let ckpt = engine.checkpoint_layer("dagger-ci-1", "after-build").await?;
let report = engine
    .fanout_steps_cow(
        "dagger-ci-1",
        &ckpt,
        &[
            PipelineStep::new("test-a", "cargo test"),
            PipelineStep::new("test-b", "cargo clippy"),
        ],
    )
    .await?;
for r in &report.results {
    // Each branch is resolvable via the parent engine:
    if r.is_success() {
        let _ = engine.export_file(&format!("{}-fanout", "dagger-ci-1"), "/workspace/out").await?;
    }
}
# Ok(())
# }
```

## API

### `DaggerKvmEngine` Trait

```rust
#[async_trait]
pub trait DaggerKvmEngine: Send + Sync {
    fn engine_name(&self) -> &'static str;
    async fn create_env(&self, spec: &DaggerEnvSpec) -> Result<DaggerEnv, Error>;
    async fn import_file(&self, env_id: &str, guest_path: &str, bytes: &[u8]) -> Result<(), Error>;
    async fn export_file(&self, env_id: &str, guest_path: &str) -> Result<Vec<u8>, Error>;
    async fn run_step(&self, env_id: &str, step: &PipelineStep) -> Result<StepResult, Error>;
    async fn checkpoint_layer(&self, env_id: &str, cache_key: &str) -> Result<LayerCheckpoint, Error>;
    async fn fanout_steps_cow(&self, env_id: &str, ckpt: &LayerCheckpoint, steps: &[PipelineStep]) -> Result<PipelineFanoutReport, Error>;
    async fn pause_env(&self, env_id: &str) -> Result<(), Error>;
    async fn resume_env(&self, env_id: &str) -> Result<(), Error>;
    async fn destroy_env(&self, env_id: &str) -> Result<(), Error>;
    async fn destroy_all(&self) -> Result<(), Error>;
}
```

`run_step` wraps the command in POSIX `export 'KEY'='value'` statements joined with `&&` (environment-level `env_vars` first, step-level `env` wins), honors `cwd` via `cd '<dir>' && ...` (defaulting to the environment `workdir`), and applies `timeout <secs> sh -c ...` when a timeout is set. Exit codes are recovered from the `__DAGGER_CVM_EXIT__:` sentinel appended to every exec.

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
1. **`live_dagger_full_lifecycle`**: `create_env` → `import_file` → `run_step` (env + cwd, standard POSIX shell commands) → `export_file` → `checkpoint_layer` → 2x parallel CoW `fanout_steps_cow` (+ CoW inheritance + exec on forked branch) → `pause_env`/`resume_env` → `destroy_env` × 3 + `destroy_all`.
2. **`live_dagger_idempotent_destroy_unknown_env`**: destroying an environment that was never created succeeds.

## Constraints

- **Pure Rust** (edition 2021, `#![forbid(unsafe_code)]`)
- **Apache-2.0 license**
- **Zero OpenSSL** (`reqwest` with `rustls-tls`)
- **Zero `.unwrap()` / `.expect()`** in `src/`
- **134 unit tests**: spec/step/checkpoint validation, cache-keyed `LayerCheckpoint`, POSIX shell quoting & `export` env wrapping, sentinel extraction, base64 I/O, error mapping, config builders, serde roundtrips, fanout report tallies, offline registry/engine/client behavior
- **1 `no_run` doc test** in `src/lib.rs`
- **2 live E2E tests** (`cargo test --test live_e2e -- --ignored`)

## Development

```bash
cd packages/dagger-chronovm-engine
cargo clippy --all-targets -- -D warnings
cargo test
```

## Links

- [ChronoVM Homepage](https://chronovm.com)
- [Dagger](https://github.com/dagger/dagger)
- [GitHub Repository](https://github.com/apenugon/chronovm)