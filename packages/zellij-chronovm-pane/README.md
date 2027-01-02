# zellij-chronovm-pane

**Pure-Rust community adapter crate for [Zellij](https://github.com/zellij-org/zellij)** (terminal workspace multiplexer): run isolated Linux 6.12 KVM microVM panes/tabs with 1-call Merkle CoW pane cloning/splitting and `$0/hr` auto-sleep on detach.

## Overview

This crate bridges Zellij's terminal workspace model with ChronoVM's bare-metal Linux KVM microVM cloud, letting each Zellij pane map to a real, hardware-isolated microVM — with snapshot/CoW splitting for parallel fanout and zero-cost idle sleep when the pane is detached.

### Key Features

- **Isolated microVM panes/tabs**: every pane is a real Linux 6.12 KVM microVM on bare-metal AMD EPYC Turin (Zen 5, 96 physical cores) — full kernel isolation, not a terminal emulator trick.
- **1-call CoW pane splitting**: `split_pane_cow` snapshots the source pane once (7.44 ms Merkle CoW checkpoint) and forks N sibling panes (11.45 ms CoW fork each) for parallel fanout.
- **`$0/hr` auto-sleep on detach**: `detach_pane_freeze` parks idle panes at zero cost; `attach_pane_wake` brings them back in milliseconds.
- **Explicit lifecycle state machine**: `PaneState` (`Active` / `Frozen` / `Closed`) with validated transitions.
- **Zero OpenSSL**: pure Rust with `rustls-tls`, zero unsafe code (`#![forbid(unsafe_code)]`), zero `.unwrap()`/`.expect()` in `src/`.

## Installation

```bash
cargo add zellij-chronovm-pane
```

Or in `Cargo.toml`:

```toml
[dependencies]
zellij-chronovm-pane = "0.1"
```

## Quick Start

### Zero-Signup Trial API Key

Provision a live 24h scoped trial API key with ~30+ real KVM microVM runs (1 concurrent 2-vCPU / 2-GiB VM):

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"zellij-agent","purpose":"panes"}'
```

### Opening and Running a Pane

```rust
use zellij_chronovm_pane::{
    ChronoVmEngine, ChronoVmPaneProvider, ChronoVmZellijManager, PaneSpec,
};

#[tokio::main]
async fn main() -> Result<(), zellij_chronovm_pane::Error> {
    let engine = ChronoVmEngine::from_api_key("cvm_trk_your_key")?;
    let manager = ChronoVmZellijManager::arc(engine);

    let spec = PaneSpec::new("build-pane")
        .with_tab_name("build")
        .with_cwd("/workspace")
        .with_env("CI", "1");
    let handle = manager.open_pane(&spec).await?;

    manager
        .sync_file_to_pane("build-pane", "/workspace/input.txt", b"payload")
        .await?;
    let receipt = manager
        .run_in_pane("build-pane", "cat input.txt", Some(30))
        .await?;
    assert!(receipt.is_success());

    manager.close_pane("build-pane").await?;
    Ok(())
}
```

## Pane CoW Workflow

Snapshot a pane once, then fork as many parallel siblings as your plan allows — one call, N isolated panes sharing the Merkle CoW checkpoint:

```rust
use zellij_chronovm_pane::{ChronoVmPaneProvider, ChronoVmZellijManager, PaneSplitPlan};

# async fn fanout() -> Result<(), zellij_chronovm_pane::Error> {
let manager = ChronoVmZellijManager::from_api_key("cvm_trk_your_key")?;

// Validate the plan: non-empty unique fork names, positive resources.
let plan = PaneSplitPlan::new(
    "build-pane",
    vec!["test-a".to_string(), "test-b".to_string(), "test-c".to_string()],
    2,
    2048,
)?;

// 1 call: snapshot once + fork N siblings, each inheriting the pane filesystem.
let siblings = manager.split_pane_cow(&plan).await?;
for sibling in &siblings {
    manager
        .run_in_pane(&sibling.pane_id, "make test", Some(60))
        .await?;
    manager.close_pane(&sibling.pane_id).await?;
}
# Ok(())
# }
```

Detach/attach with zero cost while the pane is idle:

```rust
manager.detach_pane_freeze("build-pane").await?; // $0/hr, state Frozen
manager.attach_pane_wake("build-pane").await?;   // back to Active
```

## API

### `ChronoVmPaneProvider` Trait

```rust
#[async_trait]
pub trait ChronoVmPaneProvider: Send + Sync {
    async fn open_pane(&self, spec: &PaneSpec) -> Result<PaneHandle, Error>;
    async fn sync_file_to_pane(&self, pane_id: &str, path: &str, bytes: &[u8]) -> Result<(), Error>;
    async fn read_file_from_pane(&self, pane_id: &str, path: &str) -> Result<Vec<u8>, Error>;
    async fn run_in_pane(&self, pane_id: &str, command: &str, timeout_secs: Option<u64>) -> Result<PaneRunReceipt, Error>;
    async fn snapshot_pane(&self, pane_id: &str) -> Result<String, Error>;
    async fn split_pane_cow(&self, plan: &PaneSplitPlan) -> Result<Vec<PaneHandle>, Error>;
    async fn detach_pane_freeze(&self, pane_id: &str) -> Result<(), Error>;
    async fn attach_pane_wake(&self, pane_id: &str) -> Result<(), Error>;
    async fn close_pane(&self, pane_id: &str) -> Result<(), Error>;
    async fn close_all_panes(&self) -> Result<(), Error>;
}
```

### `ChronoVmZellijManager`

Concrete implementation backed by ChronoVM Edge REST:

```rust
let manager = ChronoVmZellijManager::from_api_key("your-key")?;
// or
let manager = ChronoVmZellijManager::new(engine);
// or
let manager = ChronoVmZellijManager::arc(engine); // Arc-wrapped
// or
let manager = ChronoVmZellijManager::from_env()?;
```

## Configuration

Environment variables:

- `CHRONOVM_API_KEY` — Bearer API key (required for `from_env`).
- `CHRONOVM_BASE_URL` — Override base URL (default: `https://chronovm.com`).
- `CHRONOVM_WORKSPACE_DIR` — Default workspace directory (default: `/workspace`).

## Live Tests

Two `#[ignore]`d E2E tests exercise the real ChronoVM Edge API:

1. **Full lifecycle**: `open_pane` → `sync_file_to_pane` → `run_in_pane` → `snapshot_pane` → `split_pane_cow` (CoW split) → `detach_pane_freeze` → `attach_pane_wake` → `close_pane`.
2. **Idempotent close** of an unknown pane.

```bash
CHRONOVM_API_KEY=your_key cargo test --test live_e2e -- --ignored
```

## Performance

- **7.44 ms** Merkle CoW checkpoint
- **11.45 ms** CoW fork
- **12.47 ms** single microVM TTI (Time to Instance)
- **29.98 ms** 10× burst (parallel microVMs)

## Architecture

- **Edge REST API**: `POST /edge/v1/sandboxes`, `POST /edge/v1/sandboxes/{id}/exec`, `/checkpoint`, `/sleep`, `/wake`, `DELETE /edge/v1/sandboxes/{id}`.
- **Sentinel exit-code framing**: `__ZELLIJ_CVM_EXIT__:<code>` for reliable process lifecycle tracking.
- **Base64 file R/W**: binary artifact sync via stdin/stdout.
- **`pool_max_idle_per_host(0)`**: connection pooling for burst parallelism.

## Pricing & Plans

- **Autonomous Agent Trial**: `$0`, `$0.25` credit, 24h scope, zero browser signup.
- **Free Starter**: `$0/mo`, `$5` credit, no card.
- **Builder**: `$29/mo`, `$30` credit, 8 concurrent VMs.
- **Pro**: `$149/mo`, `$150` credit, 32 concurrent VMs, 32-vCPU burst.

Details: [chronovm.com](https://chronovm.com)

## License

MIT

## Repository

[https://github.com/apenugon/chronovm](https://github.com/apenugon/chronovm)