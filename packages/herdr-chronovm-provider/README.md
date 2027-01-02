# herdr-chronovm-provider

Pure-Rust community provider for [Herdr](https://github.com/herdrdev/herdr) that backs remote workspaces, panes, and session handoffs with hardware-isolated [ChronoVM](https://chronovm.com) Linux 6.12 KVM microVMs.

Herdr’s core limitation is that original processes do not survive restart. This provider replaces volatile pane-local state with durable ChronoVM primitives:

- persistent KVM-backed panes
- Merkle CoW RAM+disk checkpoints
- sub-10 ms pane fork/handoff
- `$0/hr` idle sleep and wake
- base64 file transfer for workspace handoff
- sentinel-framed command exit codes
- idempotent close/destroy

## Install

```toml
[dependencies]
herdr-chronovm-provider = "0.1"
```

## Zero-signup trial key

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"herdr-agent","purpose":"runtime"}'
```

## MCP endpoint

Connect an agent runtime or control plane to:

```text
https://chronovm.com/mcp
```

Use zero-signup planning/demo tools there, including `mint_agent_trial_key`, `playground_swarm_merge`, `playground_wasm_erp`, `agent_swarm_cost_calculator`, and `get_pricing_and_pro_upgrade`.

## Usage

```rust
use herdr_chronovm_provider::{
    ChronoVmHerdrProvider, HerdrRemoteProvider, RemoteMachineSpec,
};

# async fn run() -> Result<(), herdr_chronovm_provider::Error> {
let provider = ChronoVmHerdrProvider::from_api_key(std::env::var("CHRONOVM_API_KEY")?)?;
let spec = RemoteMachineSpec::new("backend-agent");
provider.spawn_pane(&spec).await?;

provider
    .write_pane_file("backend-agent", "/workspace/notes.md", b"resume me")
    .await?;
let out = provider
    .run_in_pane("backend-agent", "cat notes.md", Some("/workspace"), Some(30))
    .await?;
assert!(out.is_success());

let snap = provider.snapshot_pane("backend-agent").await?;
provider
    .fork_pane(&snap.ckpt_id, "backend-agent-fork", spec.vcpus, spec.mem_mib)
    .await?;

provider.hibernate_idle_pane("backend-agent").await?;
provider.resume_pane("backend-agent").await?;
provider.close_pane("backend-agent").await?;
provider.close_pane("backend-agent-fork").await?;
provider.engine().destroy_all_sandboxes().await?;
# Ok(())
# }
```

## Herdr integration model

The provider implements `HerdrRemoteProvider`:

- `spawn_pane`: create a registered ChronoVM microVM and provision its workspace
- `pane_status`: map local pane lifecycle to Herdr statuses
- `run_in_pane`: run commands with optional cwd and timeout using the `__HERDR_CVM_EXIT__:<code>` sentinel
- `write_pane_file` / `read_pane_file`: base64 round-trip file transfer
- `snapshot_pane`: Merkle CoW checkpoint of RAM+disk state
- `fork_pane`: fork from a checkpoint and register the new logical pane name in the engine
- `hibernate_idle_pane`: `$0/hr` sleep, marking the pane `Hibernated`
- `resume_pane`: wake from sleep, marking the pane `Idle`
- `close_pane`: idempotent close, including unknown/404 panes

## Design notes

- `reqwest` uses `rustls-tls`; no OpenSSL.
- `#![forbid(unsafe_code)]`.
- `pool_max_idle_per_host(0)` avoids sticky idle connections for short-lived pane RPCs.
- Both created and forked logical pane names are registered so cleanup can destroy every tracked microVM.
- Live tests are `#[tokio::test] #[ignore]`; run them with `CHRONOVM_API_KEY` set and `cargo test -- --ignored`.