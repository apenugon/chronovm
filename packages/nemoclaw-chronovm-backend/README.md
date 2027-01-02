# nemoclaw-chronovm-backend

Pure-Rust [NVIDIA/NemoClaw](https://github.com/NVIDIA/NemoClaw) Backend adapter (Adapter #70, 21st pure-Rust crate) backed by **ChronoVM** bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

## Overview

This crate implements the NemoClaw `Backend` reconciliation contract (`Row`, `Mutation`, `#[async_trait] trait Backend`) backed by ChronoVM's Edge REST API for sandbox and checkpoint lifecycle management.

## Features

- **Zero OpenSSL**: built with `rustls-tls` only
- **Zero `unsafe`**: enforced via `#![forbid(unsafe_code)]`
- **Zero warnings**: passes `cargo clippy --all-targets -- -D warnings`
- **Async trait-based**: implements the exact `NVIDIA/NemoClaw` Backend contract
- **Two resource kinds**:
  - `"sandbox"`: KVM microVM with configurable template, vcpus, mem_mib, state
  - `"checkpoint"`: Merkle CoW checkpoint

## Installation

```bash
cargo add nemoclaw-chronovm-backend
```

## Quick Start

```rust
use nemoclaw_chronovm_backend::{ChronoVmNemoClawBackend, ChronoVmConfig, Backend};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = ChronoVmConfig::new("https://chronovm.com", "cvm_your_api_key");
    let backend = ChronoVmNemoClawBackend::new(cfg)?;

    // Plan a sandbox
    let mut desired = std::collections::BTreeMap::new();
    desired.insert("template".to_string(), "coding-agent".to_string());
    desired.insert("vcpus".to_string(), "4".to_string());
    desired.insert("mem_mib".to_string(), "4096".to_string());
    desired.insert("state".to_string(), "running".to_string());

    let plan = backend.plan("sandbox", &desired).await?;

    // Create the sandbox
    let mutation = backend.ensure("sandbox", &desired, None).await?;
    if let Some(state) = mutation.state() {
        let vm_id = state.get("vm_id").unwrap();
        println!("Sandbox created: {vm_id}");
    }

    Ok(())
}
```

## Supported Operations

### Sandbox Lifecycle

- **Create**: `POST /edge/v1/sandboxes` with `{template, vcpus, mem_mib}`
- **Exec**: `POST /edge/v1/sandboxes/{id}/exec` with `{command}`
- **Checkpoint**: `POST /edge/v1/sandboxes/{id}/checkpoint` with `{}`
- **Sleep**: `POST /edge/v1/sandboxes/{id}/sleep`
- **Wake**: `POST /edge/v1/sandboxes/{id}/wake`
- **Destroy**: `DELETE /edge/v1/sandboxes/{id}` (404 is idempotent)

### File I/O

- **Write**: `write_file(sandbox_id, path, &[u8])` — base64 round-trip
- **Read**: `read_file(sandbox_id, path) -> &[u8]` — base64 decoded

## Backend Contract

```rust
#[async_trait]
pub trait Backend: Send + Sync {
    async fn plan(
        &self,
        kind: &str,
        desired: &Row,
    ) -> Result<Row, ChronoVmError>;

    async fn read(
        &self,
        kind: &str,
        prior: &Row,
    ) -> Result<Option<Row>, ChronoVmError>;

    async fn ensure(
        &self,
        kind: &str,
        desired: &Row,
        prior: Option<&Row>,
    ) -> Result<Mutation, ChronoVmError>;

    async fn update(
        &self,
        kind: &str,
        desired: &Row,
        prior: &Row,
    ) -> Result<Mutation, ChronoVmError>;

    async fn remove(
        &self,
        kind: &str,
        current: &Row,
    ) -> Result<Mutation, ChronoVmError>;
}
```

## License

Apache-2.0

## ChronoVM Setup

1. Get a free API key: https://chronovm.com/studio?tab=billing
2. Set `CHRONOVM_API_KEY` environment variable, or pass it explicitly to `ChronoVmConfig`

## Testing

```bash
# Unit + integration tests (mock server)
cargo test

# Live end-to-end tests (requires CHRONOVM_API_KEY)
CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored

# Linting
cargo clippy --all-targets -- -D warnings
```

## Part of the ChronoVM Ecosystem

This is the 70th adapter and 21st pure-Rust crate in the ChronoVM framework adapter library. See [AGENTS.md](../../AGENTS.md) for the full list.