# nushell-chronovm-plugin

**Pure-Rust community adapter crate for [nushell/nushell](https://github.com/nushell/nushell)** (MIT): the structured data shell. This plugin lets Nushell pipelines spawn, execute, checkpoint, Merkle CoW fork, freeze at `$0/hr`, and orchestrate parallel Linux 6.12 KVM microVM swarms on ChronoVM — returning structured JSON/record rows ready for Nushell pipelines.

## Overview

Nushell excels at structured data transformation. This plugin bridges that with ChronoVM's bare-metal AMD EPYC Turin (Zen 5, 96 physical cores) microVM cloud for:

1. **Execute** commands in hardware-isolated Linux 6.12 KVM microVMs on bare-metal infrastructure.
2. **Checkpoint** sandboxes via Merkle CoW (sub-10 ms snapshot, ~11 ms fork).
3. **Fan out** parallel swarm branches from one checkpoint for evaluation, testing, or multi-agent workloads.
4. **Park** idle sandboxes at `$0/hr` and wake them in milliseconds.

### Key Features

- **Structured records**: `NuSandboxRow`, `NuExecRow`, `NuSwarmReport` — serializable to JSON for Nushell `from json | where ... | select ...` pipelines.
- **Cwd/env/timeout honoring**: `NuCommandSpec` wraps commands deterministically at execution time.
- **Sentinel exit codes**: `__NU_CVM_EXIT__:<code>` for reliable process lifecycle tracking.
- **Merkle CoW swarm fanout**: `swarm_fanout()` runs N branches per fork; branch failures never abort the whole swarm.
- **Zero OpenSSL**: `rustls-tls` only. **Zero unsafe**: `#![forbid(unsafe_code)]`. **Zero `unwrap()`/`expect()`** in `src/`.

## Installation

```bash
cargo add nushell-chronovm-plugin
```

Or in `Cargo.toml`:

```toml
[dependencies]
nushell-chronovm-plugin = "0.1"
```

## Quick Start

### Zero-Signup Trial API Key

Provision a live 24h scoped trial key with ~30+ real KVM microVM runs (1 concurrent 2-vCPU / 2-GiB VM):

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"nushell-pipeline","purpose":"structured-data-swarm"}'
```

### Nushell Pipeline Example

```rust
use nushell_chronovm_plugin::{ChronoVmNu, ChronoVmNuPlugin, NuCommandSpec};

#[tokio::main]
async fn main() -> Result<(), nushell_chronovm_plugin::Error> {
    let plugin = ChronoVmNuPlugin::from_api_key("cvm_trk_your_key")?;

    // 1. Create a microVM sandbox.
    let row = plugin.create("pipeline-1", "coding-agent", 2, 2048).await?;
    println!("{}", row.to_json()?); // Nushell: from json | select sandbox_name state

    // 2. Upload a script and execute with cwd + env honored.
    plugin
        .upload("pipeline-1", "/workspace/task.py", b"import os; print(os.environ.get('TASK'))")
        .await?;
    let spec = NuCommandSpec::new("python3 task.py")
        .with_cwd("/workspace")
        .with_env_var("TASK", "demo")
        .with_timeout(30);
    let exec_row = plugin.exec("pipeline-1", &spec).await?;
    println!("{}", exec_row.to_json()?); // Nushell: from json | where ok == true | select sandbox_name stdout

    // 3. Checkpoint and fan out a parallel swarm.
    let ckpt_id = plugin.snapshot("pipeline-1").await?;
    let names = vec!["branch-1".to_string(), "branch-2".to_string()];
    let report = plugin
        .swarm_fanout(&ckpt_id, &names, &spec, 2, 2048)
        .await?;
    println!("{}", report.to_json()?); // Nushell: from json | select checkpoint_id passed failed

    // 4. Park at $0/hr, wake, then tear down everything idempotently.
    plugin.sleep("pipeline-1").await?;
    plugin.wake("pipeline-1").await?;
    plugin.destroy("pipeline-1").await?;
    plugin.destroy("branch-1").await?;
    plugin.destroy("branch-2").await?;
    Ok(())
}
```

### Nushell Pipeline Usage

Once serialized to JSON, pipe through Nushell structured queries:

```nu
# List sandboxes
$env.CHRONOVM_API_KEY | ^cargo run -- create | from json | select sandbox_name state

# Execute and filter successful rows
cat exec_results.json | from json | where ok == true | select sandbox_name stdout

# Swarm report: count passed/failed
cat swarm_report.json | from json | select passed failed | to md
```

## API

### `ChronoVmNu` Trait

```rust
#[async_trait]
pub trait ChronoVmNu: Send + Sync {
    async fn create(&self, name: &str, template: &str, vcpus: u32, mem_mib: u32) -> Result<NuSandboxRow, Error>;
    async fn exec(&self, name: &str, spec: &NuCommandSpec) -> Result<NuExecRow, Error>;
    async fn upload(&self, name: &str, path: &str, bytes: &[u8]) -> Result<(), Error>;
    async fn download(&self, name: &str, path: &str) -> Result<Vec<u8>, Error>;
    async fn snapshot(&self, name: &str) -> Result<String, Error>;
    async fn fork(&self, ckpt_id: &str, new_name: &str, vcpus: u32, mem_mib: u32) -> Result<NuSandboxRow, Error>;
    async fn swarm_fanout(&self, ckpt_id: &str, names: &[String], spec: &NuCommandSpec, vcpus: u32, mem_mib: u32) -> Result<NuSwarmReport, Error>;
    async fn sleep(&self, name: &str) -> Result<(), Error>;
    async fn wake(&self, name: &str) -> Result<(), Error>;
    async fn destroy(&self, name: &str) -> Result<(), Error>;
    async fn teardown_all(&self) -> Result<(), Error>;
}
```

`ChronoVmNuPlugin` is the concrete implementation. `ChronoVmEngine` (exposed via `plugin.engine()`) provides the raw REST surface.

### `NuCommandSpec`

```rust
let spec = NuCommandSpec::new("python3 task.py")
    .with_cwd("/workspace")        // honors cd
    .with_env_var("KEY", "value")  // honors env
    .with_timeout(30);             // honors timeout
```

All fields are honored at execution time via deterministic shell wrapping: `timeout N sh -c 'env KEY=value && cd /workspace && python3 task.py'`.

### `NuPluginCommand`

Ten plugin commands exposed to Nushell structured pipelines:

- `create`, `exec`, `upload`, `download`
- `snapshot`, `fork`, `swarm_fanout`
- `sleep`, `wake`, `destroy`

Each has a `parse()`, `as_str()`, `requires_sandbox()`, and `validate(args)` method.

## Configuration

Environment variables:

- `CHRONOVM_API_KEY` — Bearer API key (required).
- `CHRONOVM_BASE_URL` — Override base URL (default: `https://chronovm.com`).
- `CHRONOVM_WORKSPACE_DIR` — Default workspace directory (default: `/workspace`).

```rust
let plugin = ChronoVmNuPlugin::new(ChronoVmEngine::from_env()?);
```

## Architecture

```mermaid
flowchart LR
    nushell["Nushell pipeline"] --> plugin["ChronoVmNuPlugin"]
    plugin --> create["create (NuSandboxRow)"]
    create --> upload["upload/download (base64)"]
    upload --> exec["exec (NuCommandSpec -> NuExecRow)"]
    exec --> snapshot["snapshot (Merkle CoW)"]
    snapshot --> swarm["swarm_fanout (NuSwarmReport)"]
    exec --> sleep["sleep $0/hr / wake"]
    swarm --> destroy["destroy (idempotent)"]
```

- **Edge REST API**: `POST /edge/v1/sandboxes`, `POST /edge/v1/sandboxes/{id}/exec`, `/checkpoint`, `/sleep`, `/wake`, `DELETE /edge/v1/sandboxes/{id}`.
- **Sentinel exit-code framing**: `__NU_CVM_EXIT__:<code>` for reliable process lifecycle tracking.
- **Base64 file R/W**: binary-safe artifact sync via the guest `base64` tool.
- **Merkle CoW checkpoints**: sub-10 ms snapshot and ~11 ms fork for parallel swarm fanout.
- **`pool_max_idle_per_host(0)`**: connection behavior tuned for burst parallelism.

## Performance

- **12.47 ms** single microVM TTI (Time to Instance)
- **29.98 ms** 10× burst (parallel microVMs)
- **7.44 ms** Merkle CoW checkpoint
- **11.45 ms** CoW fork
- **1.23 ms** SQLite fsync

## Live Tests

The crate ships two `#[ignore]`d live E2E tests exercising the real ChronoVM Edge API (full lifecycle incl. parallel 2× CoW swarm fanout + idempotent destroy of an unknown sandbox). Run them with a real API key:

```bash
export CHRONOVM_API_KEY=cvm_trk_your_key
cargo test --test live_e2e -- --ignored
```

Unit tests (offline, no network) run with:

```bash
cargo test
```

## Pricing & Plans

- **Autonomous Agent Trial**: `$0`, `$0.25` credit, 24h scope, zero browser signup.
- **Free Starter**: `$0/mo`, `$5` credit, no card.
- **Builder**: `$29/mo`, `$30` credit, 8 concurrent VMs.
- **Pro**: `$149/mo`, `$150` credit, 32 concurrent VMs, 32-vCPU burst.

Details: [chronovm.com/builder](https://chronovm.com/builder) | [chronovm.com/pro](https://chronovm.com/pro)

## License

MIT

## Repository

[https://github.com/apenugon/chronovm](https://github.com/apenugon/chronovm)