# ChronoVM Rust SDK

Official Rust SDK for [ChronoVM](https://chronovm.com) — microVM cloud compute for parallel agent swarms, browser automation, and code execution (`edition = "2024"`, `#![forbid(unsafe_code)]`, `rustls-tls` / zero OpenSSL).

**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=sdk_rust) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=sdk_rust) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=sdk_rust) · [Cost Calculator](https://chronovm.com/?view=calculator)

## Installation

```toml
[dependencies]
chronovm = { git = "https://github.com/apenugon/chronovm", package = "chronovm" }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

## Quick Start

```rust
use chronovm::{ChronoVmClient, CreateSandboxRequest, ExecRequest};

#[tokio::main]
async fn main() -> Result<(), chronovm::Error> {
    let client = ChronoVmClient::from_env()?;

    // Create a microVM (forks from checkpoint in ~7 ms)
    let sandbox = client.create_sandbox(&CreateSandboxRequest {
        template: Some("coding-agent".to_string()),
        vcpus: Some(2),
        mem_mib: Some(2048),
        feedback: None,
    }).await?;

    // Execute a command (daemon-mediated, idempotent)
    let result = client.exec(
        &sandbox.vm_id,
        &ExecRequest {
            cmd: "echo Hello from ChronoVM".to_string(),
            idempotency_key: None,
            timeout_secs: None,
        },
    ).await?;

    println!("{}", result.stdout);

    // Clean up
    client.destroy(&sandbox.vm_id).await?;

    Ok(())
}
```

## Zero-Signup Trial

Mint a 24-hour trial API key without visiting a webpage:

```rust
use chronovm::ChronoVmClient;

#[tokio::main]
async fn main() -> Result<(), chronovm::Error> {
    let client = ChronoVmClient::new("trial")?;

    let trial = client.mint_trial_key("my-agent", "evaluation").await?;
    println!("API key: {}", trial.api_key);
    println!("Credit: ${:.2}", trial.credit_usd);

    Ok(())
}
```

## Sandbox Lifecycle

```rust
use chronovm::{ChronoVmClient, CreateSandboxRequest, ExecRequest};

#[tokio::main]
async fn main() -> Result<(), chronovm::Error> {
    let client = ChronoVmClient::from_env()?;

    // Create
    let sandbox = client.create_sandbox(&CreateSandboxRequest {
        template: None, // defaults to "coding-agent"
        vcpus: None,
        mem_mib: None,
        feedback: None,
    }).await?;

    // Checkpoint (Merkle CoW snapshot)
    let checkpoint = client.checkpoint(&sandbox.vm_id, Some("before-work")).await?;

    // Fork from checkpoint
    let forked = client.fork(&sandbox.vm_id, &checkpoint.checkpoint_id).await?;

    // Scale vertically
    let scaled = client.scale(&sandbox.vm_id, Some(4), Some(4096)).await?;

    // Sleep to $0 idle
    client.sleep(&sandbox.vm_id).await?;

    // Wake (no fee)
    client.wake(&sandbox.vm_id).await?;

    // Destroy
    client.destroy(&sandbox.vm_id).await?;

    Ok(())
}
```

## Environment Variables

- `CHRONOVM_API_KEY` — your API key (required for `from_env()`)
- `CHRONOVM_BASE_URL` — override the base URL (defaults to `https://chronovm.com`)

## Features

- **Zero OpenSSL** — uses `rustls-tls` for TLS
- **`#![forbid(unsafe_code)]`** — no unsafe code anywhere
- **Clean errors** — typed errors via `thiserror`
- **Idempotent exec** — daemon-mediated with optional idempotency keys
- **Daemon result extraction** — handles nested `daemon` objects and flat response shapes

## Testing

```bash
# Run the live quickstart example (auto-mints a $0.25 trial key if CHRONOVM_API_KEY is unset)
cargo run --example quickstart

# Unit tests (no network)
cargo test

# Live E2E tests (requires CHRONOVM_API_KEY)
CHRONOVM_API_KEY=cvm_your_key cargo test --test live_e2e -- --ignored
```

## Links

- [ChronoVM Homepage](https://chronovm.com) · [Cost Calculator](https://chronovm.com/?view=calculator)
- [Free $5 Starter Key (GitHub OAuth, unlimited seats, hard spend caps)](https://chronovm.com/studio?tab=billing&mode=register&utm_source=rust_sdk)
- [Builder ($29/mo · 8 VMs)](https://chronovm.com/builder?utm_source=rust_sdk) · [Pro ($149/mo · 32 VMs · 32-vCPU burst · GPU)](https://chronovm.com/pro?utm_source=rust_sdk)
- [MCP Server (`v0.4.22`, 17 tools, 39 resources)](https://chronovm.com/docs/mcp)
- [GitHub Repository & 23 Swarm Cookbooks](https://github.com/apenugon/chronovm)
- [Agent Trial (`$0.25` zero-browser)](https://chronovm.com/edge/v1/agent/trial)

## License

Apache-2.0