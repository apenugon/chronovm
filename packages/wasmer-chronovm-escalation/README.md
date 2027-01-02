# wasmer-chronovm-escalation

**Pure-Rust community escalation crate for Wasmer**: Tier-0 Wasm workloads seamlessly escalate native-binary, Linux-kernel, Docker, or multi-core SMP tasks to hardware-isolated ChronoVM Linux 6.12 KVM microVMs with Merkle CoW checkpoints and `$0/hr` idle sleep.

## Overview

This crate bridges Wasmer's lightweight WASI/Wasm execution model with ChronoVM's bare-metal Linux KVM microVM cloud, letting Wasm workloads transparently escalate to native-binary and multi-core kernel tasks when needed.

### Key Features

- **Tier-0 Wasm Execution**: Lightweight Wasm workloads run inside Wasmer's runtime with minimal overhead.
- **Tier-1 KVM Escalation**: Native-binary, Linux-kernel, Docker, or multi-core SMP tasks escalate to hardware-isolated Linux 6.12 KVM microVMs on bare-metal AMD EPYC Turin (Zen 5, 96 physical cores).
- **Merkle CoW Checkpoints**: Sub-10 ms checkpoint and fork of KVM microVM state for parallel workload fanout.
- **`$0/hr` Idle Sleep**: Park idle microVMs between escalations at zero cost; wake in milliseconds.
- **Pure Deterministic Router**: `WorkloadCapabilities::decide_tier()` routes Wasm workloads based on native-binary requirements, Linux syscalls, or vCPU demand.
- **Zero OpenSSL**: Pure Rust with `rustls-tls`, zero unsafe code (`#![forbid(unsafe_code)]`), zero `unwrap()` in `src/`.

## Installation

```bash
cargo add wasmer-chronovm-escalation
```

Or in `Cargo.toml`:

```toml
[dependencies]
wasmer-chronovm-escalation = "0.1"
```

## Quick Start

### Zero-Signup Trial API Key

Provision a live 24h scoped trial API key with ~30+ real KVM microVM runs (1 concurrent 2-vCPU / 2-GiB VM):

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"wasmer-agent","purpose":"escalation"}'
```

Or use the zero-auth MCP tool `mint_agent_trial_key` from your agent.

### Escalating a Wasm Workload

```rust
use wasmer_chronovm_escalation::{
    ChronoVmEngine, ChronoVmWasmerEscalator, WasmerKvmEscalator,
    WorkloadCapabilities, ExecutionTier, EscalationReason, EscalationSpec,
};

#[tokio::main]
async fn main() -> Result<(), wasmer_chronovm_escalation::Error> {
    // Build the escalator with your API key.
    let escalator = ChronoVmWasmerEscalator::from_api_key("cvm_trk_your_key")?;

    // Route workload based on capabilities.
    let caps = WorkloadCapabilities {
        needs_native_binary: true,  // Escalate!
        needs_linux_syscalls: false,
        min_vcpus: 4,               // Multi-core SMP burst.
        min_mem_mib: 2048,
    };
    let (tier, reason) = caps.decide_tier();
    assert!(tier.is_kvm());
    assert_eq!(reason, Some(EscalationReason::NativeBinaryRequired));

    // Provision a KVM microVM escalation.
    let spec = EscalationSpec {
        name: "wasmer-workload-1".to_string(),
        template: "coding-agent".to_string(),
        vcpus: 4,
        mem_mib: 2048,
        reason: reason.unwrap_or(EscalationReason::ExplicitKvmPolicy),
    };
    escalator.provision_kvm(&spec).await?;

    // Sync a Wasm artifact into the microVM.
    escalator
        .sync_wasm_artifact(
            "wasmer-workload-1",
            "/workspace/worker.wasm",
            &[0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00], // minimal Wasm header
        )
        .await?;

    // Read the artifact back.
    let bytes = escalator
        .read_artifact("wasmer-workload-1", "/workspace/worker.wasm")
        .await?;

    // Execute an escalated native command.
    let receipt = escalator
        .execute_escalated(
            "wasmer-workload-1",
            "echo 'Native binary execution!' && uname -r && nproc",
            Some("/workspace"),
            Some(30),
        )
        .await?;
    assert_eq!(receipt.exit_code, 0);

    // Checkpoint the KVM microVM (Merkle CoW).
    let ckpt_id = escalator.checkpoint_kvm("wasmer-workload-1").await?;

    // Fork a parallel KVM microVM for workload fanout.
    escalator
        .fork_kvm(&ckpt_id, "wasmer-workload-2", 4, 2048)
        .await?;

    // Park idle microVMs at $0/hr between escalations.
    escalator.sleep_kvm("wasmer-workload-1").await?;
    escalator.wake_kvm("wasmer-workload-1").await?;

    // Tear everything down idempotently.
    escalator.destroy_kvm("wasmer-workload-1").await?;
    escalator.destroy_kvm("wasmer-workload-2").await?;
    escalator.engine().destroy_all_sandboxes().await?;

    Ok(())
}
```

## Workload Routing

The `WorkloadCapabilities` struct provides a pure deterministic router:

```rust
use wasmer_chronovm_escalation::WorkloadCapabilities;

// Stays Tier-0 (Wasm runtime) when lightweight.
let caps = WorkloadCapabilities::lightweight();
let (tier, _) = caps.decide_tier();
assert!(!tier.is_kvm()); // Tier0Wasi

// Escalates to Tier-1 (KVM microVM) when native binary required.
let caps = WorkloadCapabilities {
    needs_native_binary: true,
    needs_linux_syscalls: false,
    min_vcpus: 1,
    min_mem_mib: 512,
};
let (tier, reason) = caps.decide_tier();
assert!(tier.is_kvm()); // Tier1KvmMicroVm
assert_eq!(reason, Some(EscalationReason::NativeBinaryRequired));

// Escalates for Linux kernel syscalls.
let caps = WorkloadCapabilities {
    needs_native_binary: false,
    needs_linux_syscalls: true,
    min_vcpus: 1,
    min_mem_mib: 512,
};
let (tier, reason) = caps.decide_tier();
assert!(tier.is_kvm());
assert_eq!(reason, Some(EscalationReason::KernelSyscallRequired));

// Escalates for multi-core SMP burst (min_vcpus > 1).
let caps = WorkloadCapabilities {
    needs_native_binary: false,
    needs_linux_syscalls: false,
    min_vcpus: 4,
    min_mem_mib: 512,
};
let (tier, reason) = caps.decide_tier();
assert!(tier.is_kvm());
assert_eq!(reason, Some(EscalationReason::MultiCoreSmpBurst));
```

## API

### `WasmerKvmEscalator` Trait

```rust
#[async_trait]
pub trait WasmerKvmEscalator: Send + Sync {
    async fn provision_kvm(&self, spec: &EscalationSpec) -> Result<String, Error>;
    async fn sync_wasm_artifact(&self, workload_name: &str, path: &str, bytes: &[u8]) -> Result<(), Error>;
    async fn read_artifact(&self, workload_name: &str, path: &str) -> Result<Vec<u8>, Error>;
    async fn execute_escalated(&self, workload_name: &str, command: &str, cwd: Option<&str>, timeout_secs: Option<u64>) -> Result<EscalationReceipt, Error>;
    async fn checkpoint_kvm(&self, workload_name: &str) -> Result<String, Error>;
    async fn fork_kvm(&self, ckpt_id: &str, new_workload_name: &str, vcpus: u32, mem_mib: u32) -> Result<String, Error>;
    async fn sleep_kvm(&self, workload_name: &str) -> Result<(), Error>;
    async fn wake_kvm(&self, workload_name: &str) -> Result<(), Error>;
    async fn destroy_kvm(&self, workload_name: &str) -> Result<(), Error>;
}
```

### `ChronoVmWasmerEscalator`

Concrete implementation backed by ChronoVM Edge REST:

```rust
let escalator = ChronoVmWasmerEscalator::from_api_key("your-key")?;
// or
let escalator = ChronoVmWasmerEscalator::new(engine);
// or
let escalator = ChronoVmWasmerEscalator::arc(engine); // Arc-wrapped
```

## Configuration

Environment variables:

- `CHRONOVM_API_KEY` — Bearer API key (required).
- `CHRONOVM_BASE_URL` — Override base URL (default: `https://chronovm.com`).
- `CHRONOVM_WORKSPACE_DIR` — Default workspace directory (default: `/workspace`).

```rust
use wasmer_chronovm_escalation::ChronoVmEngine;

let engine = ChronoVmEngine::from_env()?;
let escalator = ChronoVmWasmerEscalator::new(engine);
```

## Pricing & Plans

- **Autonomous Agent Trial**: `$0`, `$0.25` credit, 24h scope, zero browser signup.
- **Free Starter**: `$0/mo`, `$5` credit, no card. 1-click GitHub OAuth.
- **Builder**: `$29/mo`, `$30` credit, 8 concurrent VMs.
- **Pro**: `$149/mo`, `$150` credit, 32 concurrent VMs, 32-vCPU burst, Blackwell GPU teleport.

For details: [https://chronovm.com/builder](https://chronovm.com/builder) | [https://chronovm.com/pro](https://chronovm.com/pro)

## MCP Endpoint

Connect to the ChronoVM Streamable HTTP MCP server at `https://chronovm.com/mcp` for 16 zero-signup tools and 7 prompts:

```bash
# Claude Code
/plugin marketplace add apenugon/chronovm && /plugin install chronovm@chronovm

# OpenAI Codex CLI
codex mcp add chronovm --url https://chronovm.com/mcp

# Gemini CLI
gemini extensions install https://github.com/apenugon/chronovm
```

## Performance

- **12.47 ms** single microVM TTI (Time to Instance)
- **29.98 ms** 10× burst (parallel microVMs)
- **7.44 ms** Merkle CoW checkpoint
- **11.45 ms** CoW fork
- **1.23 ms** SQLite fsync

## Architecture

Built on ChronoVM's bare-metal Linux 6.12 KVM cloud running on AMD EPYC 9R45 Turin (Zen 5, 96 physical cores):

- **Edge REST API**: `POST /edge/v1/sandboxes`, `POST /edge/v1/sandboxes/{id}/exec`, etc.
- **Sentinel Exit-Code Framing**: `__WASMER_CVM_EXIT__:<code>` for process lifecycle tracking.
- **Base64 File R/W**: Binary artifact sync via stdin/stdout.
- **Merkle CoW Checkpoints**: Sub-10 ms snapshot and fork for parallel workload fanout.
- **`pool_max_idle_per_host(0)`**: Connection pooling for burst parallelism.

## License

MIT

## Repository

[https://github.com/apenugon/chronovm](https://github.com/apenugon/chronovm)

## Wasmer Integration

This crate is designed to integrate seamlessly with Wasmer's WASI/Wasm runtime:

1. **Compile your Wasm workload** with `wasm32-wasi` target.
2. **Describe workload capabilities** using `WorkloadCapabilities`.
3. **Route automatically** with `decide_tier()` — stay Tier-0 when lightweight, escalate to Tier-1 when native binary or kernel syscalls required.
4. **Sync artifacts** into the microVM with `sync_wasm_artifact()`.
5. **Execute escalated commands** with `execute_escalated()` for full Linux kernel access.
6. **Fan out parallel workloads** with Merkle CoW checkpoints and forks.
7. **Park idle microVMs** at `$0/hr` with sleep/wake.

## Examples

See `tests/live_e2e.rs` for full lifecycle examples:

- Provision → sync → read → execute → checkpoint → fork → read from fork → sleep → wake → destroy
- Idempotent destroy on unknown workloads

Run live E2E tests:

```bash
CHRONOVM_API_KEY=your_key cargo test -- --ignored
```

## Support

- **Documentation**: [https://docs.chronovm.com](https://docs.chronovm.com)
- **MCP Tools**: 16 zero-signup tools at `https://chronovm.com/mcp`
- **Feedback**: Attach `"feedback"` to any `/edge/v1/*` request or call MCP `submit_feedback`