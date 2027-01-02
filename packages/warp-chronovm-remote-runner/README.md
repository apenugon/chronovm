# warp-chronovm-remote-runner

Pure-Rust ChronoVM remote runner for [Warp](https://github.com/warpdotdev/warp) `OrchestrationConfig` / `OrchestrationExecutionMode::Remote { environment_id, worker_host, runner_id }` remote agent runner contract, backed by ChronoVM bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs (Adapter #74).

## Hosted Service Notice

This runner talks to the hosted ChronoVM Edge REST service at `https://chronovm.com`. A free Starter tier (no credit card) is available at <https://chronovm.com/studio?tab=billing>. Self-hosted Edge is also supported via the `CHRONOVM_BASE_URL` environment variable.

## Features

- **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only.
- **Zero `unsafe`** (not even in tests): `#![forbid(unsafe_code)]`.
- **Pure Rust**: no external C dependencies.
- **Full ChronoVM Edge lifecycle**: provision, exec, file I/O, checkpoint, fork, sleep, wake, destroy.
- **Warp orchestration types**: `OrchestrationConfig`, `OrchestrationExecutionMode`, `OrchestrationConfigStatus`, `RunAgentTask` mirrors Warp's `crates/ai/src/agent/orchestration_config.rs` exactly.
- **Base64 file transfer**: lossless round-trip for tabs, NULs, non-ASCII.
- **Mock-server testing**: no hanging tests, precise request/response matching.

## Installation

```toml
[dependencies]
warp-chronovm-remote-runner = "0.1"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

## Quick Start

```rust
use warp_chronovm_remote_runner::{
    ChronoVmConfig, OrchestrationConfig, OrchestrationExecutionMode, RunAgentTask,
    ChronoVmWarpRunner,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Configure the runner.
    let cfg = ChronoVmConfig::from_env()?;
    let runner = ChronoVmWarpRunner::new(cfg)?;

    // Create an orchestration config.
    let orchestration = OrchestrationConfig::new_local("claude-3-5-sonnet", "warp-agent");

    // Provision a remote environment (ChronoVM microVM).
    let provisioned = runner.provision_remote_env(&orchestration).await?;

    match provisioned.execution_mode {
        OrchestrationExecutionMode::Remote { environment_id, worker_host, .. } => {
            println!("Provisioned: {environment_id} @ {worker_host}");
        }
        _ => unreachable!(),
    }

    // Run a task.
    let task = RunAgentTask::new("analyze code")
        .with_command("ls -la")
        .with_timeout_ms(10_000);
    let output = runner.run_task(&provisioned, &task).await?;
    println!("Exit: {}, stdout: {}", output.exit_code, output.stdout);

    // Destroy when done.
    if let OrchestrationExecutionMode::Remote { environment_id, .. } = provisioned.execution_mode {
        runner.destroy(&environment_id).await?;
    }

    Ok(())
}
```

## API

### `ChronoVmWarpRunner`

- `provision_remote_env(&self, cfg: &OrchestrationConfig) -> Result<OrchestrationConfig>`  
  Provision a ChronoVM microVM and return an updated config with `Remote` execution mode. Rejects `Disapproved` configs before any network call.

- `run_task(&self, cfg: &OrchestrationConfig, task: &RunAgentTask) -> Result<TaskOutput>`  
  Run a command/prompt inside the provisioned VM with optional cwd, env, timeout.

- `write_file(&self, sandbox_id: &str, path: &str, bytes: &[u8]) -> Result<()>`  
  Write a file (base64 wire with `mkdir -p "$(dirname ...)"`).

- `read_file(&self, sandbox_id: &str, path: &str) -> Result<Vec<u8>>`  
  Read a file (base64 round-trip).

- `checkpoint(&self, sandbox_id: &str) -> Result<String>`  
  Take a Merkle CoW checkpoint (SINGULAR `/checkpoint` path, body `{}`).

- `fork_env(&self, ckpt_id: &str, vcpus: u32, mem_mib: u32) -> Result<String>`  
  Fork from a checkpoint id (Merkle CoW clone).

- `sleep(&self, sandbox_id: &str) -> Result<()>`  
  Hibernate at `$0/hr` idle billing.

- `wake(&self, sandbox_id: &str) -> Result<()>`  
  Resume from hibernation.

- `destroy(&self, sandbox_id: &str) -> Result<()>`  
  Destroy (404 is idempotent OK).

### Configuration

```rust
use warp_chronovm_remote_runner::ChronoVmConfig;

// From environment (CHRONOVM_API_KEY required, CHRONOVM_BASE_URL optional).
let cfg = ChronoVmConfig::from_env()?;

// Explicit config.
let cfg = ChronoVmConfig::new("https://chronovm.com", "cvm_...")
    .with_template("coding-agent")
    .with_vcpus(2)
    .with_mem_mib(2048);
```

### Orchestration Types

```rust
use warp_chronovm_remote_runner::{
    OrchestrationConfig, OrchestrationConfigStatus, OrchestrationExecutionMode, RunAgentTask,
};

// Local mode (default).
let cfg = OrchestrationConfig::new_local("claude-3-5-sonnet", "warp-agent");

// Remote mode.
let cfg = OrchestrationConfig::new_remote(
    "claude-3-5-sonnet",
    "warp-agent",
    "sbx-123",
    "https://chronovm.com",
    "runner-1",
);

// Approval workflow.
let approved = cfg.with_status(OrchestrationConfigStatus::Approved);

// Run a task.
let task = RunAgentTask::new("analyze code")
    .with_command("echo hello")
    .with_cwd("/work")
    .with_env(HashMap::from([("KEY".into(), "value".into())]))
    .with_timeout_ms(5000);
```

## Testing

```bash
# Unit + integration tests (mock HTTP server, no network).
cargo test

# Lint check (0 warnings).
cargo clippy --all-targets -- -D warnings

# Live E2E tests (requires CHRONOVM_API_KEY).
CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored --nocapture
```

## ChronoVM Edge Wire Contract

This runner implements the exact ChronoVM Edge REST API:

- `POST /edge/v1/sandboxes` — create (`{"template","vcpus","mem_mib"}`; forking passes the checkpoint id as `template`)
- `POST /edge/v1/sandboxes/{id}/exec` — run a shell command (field `command`, **never** `cmd`)
- `POST /edge/v1/sandboxes/{id}/checkpoint` — Merkle CoW checkpoint (SINGULAR path, body `{}`)
- `POST /edge/v1/sandboxes/{id}/sleep` — hibernate, `$0/hr` (body `{}`)
- `POST /edge/v1/sandboxes/{id}/wake` — resume (body `{}`)
- `DELETE /edge/v1/sandboxes/{id}` — destroy (404 is idempotent OK)

### Exec Framing

Commands are wrapped with the `__WARP_CVM_EXIT__:<code>` sentinel footer:

```sh
(export KEY='value'; command)
__rc=$?; printf '\n__WARP_CVM_EXIT__:%s\n' "$__rc"
```

Both the adapter sentinel and ChronoVM's guest daemon `__CMD_DONE__:<code>` marker are stripped from the clean stdout.

Precedence: `__WARP_CVM_EXIT__` wins over `__CMD_DONE__` and over the daemon's `exit_code` JSON field.

### Sandbox ID Resolution

Public sandbox id: **always** prefer top-level `vm_id` → `sandbox_id` → `id` **first** (never `daemon.vm_id` first!). The live Edge puts the public sandbox id at top-level `vm_id` (e.g. `sbx-...`); `daemon.vm_id` is internally tenant-prefixed.

## Resources

- **ChronoVM**: <https://chronovm.com>
- **Warp**: <https://github.com/warpdotdev/warp>
- **Free tier**: <https://chronovm.com/studio?tab=billing> (no credit card, $5 credit)
- **Builder plan**: <https://chronovm.com/builder> ($29/mo, $30 credit, 8 concurrent VMs)
- **Pro plan**: <https://chronovm.com/pro> ($149/mo, $150 credit, 32 concurrent VMs, GPU teleport)

## License

MIT

## Adapter Info

- **Adapter number**: #74
- **Pure-Rust crate**: #24
- **Framework**: Warpdotdev/warp orchestration
- **Backend**: ChronoVM Edge REST (KVM microVMs)
- **Purity**: zero OpenSSL, zero unsafe, zero warnings