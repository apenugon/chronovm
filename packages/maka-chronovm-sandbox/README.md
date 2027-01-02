# Maka ChronoVM Sandbox Adapter

A production-grade, pure-Rust community adapter crate for **Apache Maka**'s `Sandbox::External` hardware-isolation contract, backed by **ChronoVM** bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

## Overview

This crate fulfills the `Sandbox::External` contract by providing a full-featured executor with:

- **Create**: Provision new microVM sandboxes from templates or checkpoints
- **Exec**: Run shell commands with mode-aware policies (read-only, workspace-write, full-access)
- **File I/O**: Write and read files via base64 round-trips
- **Checkpoint**: Take Merkle CoW snapshots (~7.44 ms)
- **Fork**: Spawn new sandboxes from checkpoints (~11.45 ms)
- **Sleep/Wake**: Hibernate and resume sandboxes at $0/hr idle billing
- **Destroy**: Clean up sandboxes (idempotent, treating 404 as success)

## Quick Start

### Zero-Signup Trial Key (One curl Call)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"coding-agent","purpose":"eval"}' | jq -r '.api_key'
```

Or call MCP tool `mint_agent_trial_key` (zero-auth, instant $0.25 credit).

### Installation

Add to your `Cargo.toml`:

```toml
[dependencies]
maka-chronovm-sandbox = "0.1"
tokio = { version = "1", features = ["full"] }
```

### Usage

```rust
use maka_chronovm_sandbox::*;

#[tokio::main]
async fn main() -> Result<(), Error> {
    // Build executor from environment (CHRONOVM_API_KEY)
    let executor = MakaChronoVmExecutor::from_env()?;

    // Prepare a new session with full-access permissions
    let perms = Permissions {
        sandbox: Sandbox::External {
            network: Network::Enabled,
        },
        approval: Approval::Never,
    };

    let prepare_req = PrepareSessionRequest {
        name: "my-session".to_string(),
        permissions: perms.clone(),
        mode: Mode::WorkspaceWrite,
        template: None,
        vcpus: None,
        mem_mib: None,
    };

    let result = executor
        .prepare_session(Mode::WorkspaceWrite, &perms, &prepare_req)
        .await?;

    println!("Sandbox ID: {}", result.sandbox_id);
    println!("Contract: {}", result.contract);

    // Write a file
    let write_req = WriteFileRequest {
        session_name: "my-session".to_string(),
        path: "/workspace/hello.txt".to_string(),
        content: b"Hello, Apache Maka!".to_vec(),
    };

    executor.write_file(Mode::WorkspaceWrite, &write_req).await?;

    // Read it back
    let read_req = ReadFileRequest {
        session_name: "my-session".to_string(),
        path: "/workspace/hello.txt".to_string(),
    };

    let read_result = executor.read_file(&read_req).await?;
    println!("File content: {}", String::from_utf8_lossy(&read_result.content));

    // Execute a command
    let exec_req = ExecRequest {
        session_name: "my-session".to_string(),
        command: "echo 'test' > /workspace/test.txt".to_string(),
        cwd: Some("/workspace".to_string()),
        timeout_secs: Some(30),
    };

    let exec_result = executor.exec_with_policy(Mode::WorkspaceWrite, &exec_req).await?;
    println!("Exit code: {}", exec_result.exit_code);
    println!("Stdout: {}", exec_result.stdout);

    // Checkpoint
    let checkpoint_req = CheckpointRequest {
        session_name: "my-session".to_string(),
    };

    let checkpoint = executor.checkpoint(&checkpoint_req).await?;
    println!("Checkpoint ID: {}", checkpoint.ckpt_id);

    // Fork from checkpoint
    let fork_req = ForkSessionRequest {
        ckpt_id: checkpoint.ckpt_id.clone(),
        new_session_name: "my-forked-session".to_string(),
        vcpus: None,
        mem_mib: None,
    };

    let fork = executor.fork_session(&fork_req).await?;
    println!("Forked session: {}", fork.session_name);

    // Sleep/Wake
    executor.sleep("my-session").await?;
    executor.wake("my-session").await?;

    // Cleanup
    let receipt = executor.cleanup("my-session").await?;
    println!("Cleanup success: {}", receipt.success);

    executor.cleanup("my-forked-session").await?;

    Ok(())
}
```

## Apache Maka Integration

This adapter mirrors upstream Apache Maka's policy types from `platform/sandbox/src/policy.rs`:

```rust
use maka_chronovm_sandbox::{Mode, Approval, Network, Sandbox, Permissions};

// Mode: read-only, workspace-write, danger-full-access
let mode = Mode::WorkspaceWrite;

// Sandbox::External with network policy
let perms = Permissions {
    sandbox: Sandbox::External {
        network: Network::Enabled,  // or Disabled, Restricted
    },
    approval: Approval::Never,      // or OnRequest, Granular { ... }
};
```

The adapter provides `ChronoVmKvmContract` which implements the `IsolationContract` trait, verifying that hardware KVM isolation satisfies the requested permissions.

## API Reference

### Executor Operations

- **`prepare_session(mode, perms, req)`**: Create a new sandbox session, verifying the isolation contract.
- **`exec_with_policy(mode, req)`**: Run a command with mode-aware policy enforcement.
- **`write_file(mode, req)`**: Write a file (rejected in `Mode::ReadOnly`).
- **`read_file(req)`**: Read a file via base64 round-trip.
- **`checkpoint(req)`**: Take a Merkle CoW snapshot.
- **`fork_session(req)`**: Fork a new session from a checkpoint.
- **`sleep(session_name)`**: Hibernate a session.
- **`wake(session_name)`**: Resume a hibernated session.
- **`cleanup(session_name)`**: Destroy a session (idempotent).
- **`cleanup_all()`**: Destroy all tracked sessions.

### Isolation Contract

```rust
use maka_chronovm_sandbox::{ChronoVmKvmContract, IsolationContract, Permissions};

let contract = ChronoVmKvmContract::new();
let perms = Permissions::full_access();

contract.verify(&perms, false)?; // Verify contract can satisfy permissions
assert_eq!(contract.name(), "ChronoVM KVM");
assert_eq!(contract.exec_policy_for_mode(Mode::WorkspaceWrite), "workspace-write");
```

## Wire Protocol

The adapter speaks ChronoVM Edge REST:

- `POST /edge/v1/sandboxes` — Create or fork a sandbox
- `POST /edge/v1/sandboxes/{id}/exec` — Run a shell command (with exit-code sentinel framing)
- `POST /edge/v1/sandboxes/{id}/checkpoint` — Take a checkpoint
- `POST /edge/v1/sandboxes/{id}/sleep` — Hibernate
- `POST /edge/v1/sandboxes/{id}/wake` — Resume
- `DELETE /edge/v1/sandboxes/{id}` — Destroy (404 treated as success)

File I/O uses base64 encoding for safe binary transfer.

## Configuration

Set environment variables:

- **`CHRONOVM_API_KEY`** — Bearer API key (required)
- **`CHRONOVM_BASE_URL`** — Optional override (default: `https://chronovm.com`)
- **`CHRONOVM_WORKSPACE_DIR`** — Optional workspace directory (default: `/workspace`)

Or use `ChronoVmConfig::new(base_url, api_key)` for explicit configuration.

## Testing

### Unit Tests

```bash
cargo test
```

### Live E2E Tests (requires real API key)

```bash
export CHRONOVM_API_KEY="your-key"
cargo test -- --ignored
```

## Constraints

- **Pure Rust ONLY**: `#![forbid(unsafe_code)]`, zero OpenSSL, zero `unwrap()` in library code
- **Zero dependencies beyond core**: `reqwest` with `rustls-tls`, `tokio`, `serde`, `serde_json`, `thiserror`, `base64`, `tracing`
- **Idempotent operations**: 404 on destroy is treated as success
- **No lock held across `.await`**: Satisfies `clippy::await_holding_lock`

## MCP Endpoint

Connect via Streamable HTTP MCP: `https://chronovm.com/mcp`

Official MCP Registry: `io.github.apenugon/chronovm@0.4.16`

Zero-signup demo tools (no API key):
- `mint_agent_trial_key` — Instant $0.25 live KVM key
- `playground_swarm_merge` — Test swarm merge
- `playground_wasm_erp` — Test WASM ERP
- `agent_swarm_cost_calculator` — Estimate costs

## Resources

- **Apache Maka**: https://github.com/apache/maka
- **ChronoVM**: https://chronovm.com
- **Edge REST Docs**: https://chronovm.com/docs
- **SDKs**: Python, TypeScript, and Rust available

## License

Apache-2.0

## Contributing

This is a community adapter crate maintained by the ChronoVM team. Submit issues and PRs at the main ChronoVM repository.

---

**Version**: 0.1.0  
**Rust Edition**: 2021  
**License**: Apache-2.0