# sandstorm-chronovm-provider

Pure-Rust community adapter crate for [deeplethe/sandstorm](https://github.com/deeplethe/sandstorm) — a high-density Rust AI agent sandbox orchestrator.

Plug ChronoVM bare-metal AMD Zen 5 Linux 6.12 KVM microVMs with Merkle CoW swarm cloning and `$0/hr` idle freeze into Sandstorm fleets as a burst/cloud provider.

## Quickstart

### Zero-Signup Trial Key (Instant, ~7ms)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"sandstorm-agent","purpose":"fleet-burst"}'
```

Returns a `cvm_trk_*` API key good for ~30+ real KVM microVM runs (24h TTL, `$0.25` credit).

### Installation

```toml
[dependencies]
sandstorm-chronovm-provider = { git = "https://github.com/apenugon/chronovm", package = "sandstorm-chronovm-provider" }
tokio = { version = "1", features = ["full"] }
```

### Example: Provision and Run a Fleet Instance

```rust,no_run
use sandstorm_chronovm_provider::{
    ChronoVmSandstormProvider, SandstormProvider, SandboxQuota,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Build from API key (or use ChronoVmEngine::from_env() with CHRONOVM_API_KEY)
    let provider = ChronoVmSandstormProvider::from_api_key("cvm_trk_your_key")?;

    let quota = SandboxQuota::default();

    // Provision a KVM microVM instance
    let sandbox_id = provider.provision("agent-1", &quota).await?;
    println!("provisioned sandbox: {sandbox_id}");

    // Upload and run
    provider
        .put_artifact("agent-1", "/workspace/task.py", b"print('sandstorm')")
        .await?;
    
    let stdout = provider
        .exec("agent-1", "python3 /workspace/task.py")
        .await?;
    println!("output: {stdout}");

    // Tear down
    provider.terminate_all().await?;
    Ok(())
}
```

## Fleet Placement

The `PlacementRouter` deterministically decides whether an instance runs locally or offloads to ChronoVM based on trust tier, workload type, and resource requirements:

| Instance Trait | Offload Reason | Rationale |
|---|---|---|
| `requires_isolation = true` | `untrusted_workload` | Needs KVM hardware isolation |
| `trust_tier >= 50` | `untrusted_workload` | Community/untrusted agent |
| `is_burst_build = true` | `burst_workload` | Parallel compile/test fanout |
| `is_browser_task = true` | `browser_automation` | Headless browser automation |
| `min_vcpus > 2` | `vcpu_ceiling_exceeded` | Exceeds local vCPU ceiling |
| `min_mem_mib > 4096` | `memory_ceiling_exceeded` | Exceeds local memory ceiling |
| All local (default) | `stays_local` | Lightweight, trusted workload |

**Default Router Policy:**
- Offload at trust tier 50+
- Offload isolation-required workloads
- Offload burst builds
- Offload browser tasks
- Offload > 2 vCPUs or > 4 GiB memory

Customize via `PlacementRouter` fields.

## Live Tests

The crate includes 2 E2E tests covering the full lifecycle. Run them with a live ChronoVM API key:

```bash
export CHRONOVM_API_KEY="cvm_trk_your_key"
cargo test --test live_e2e -- --ignored
```

**Test Coverage:**
1. **`full_fleet_lifecycle`**: provision → put_artifact → exec → get_artifact → snapshot_instance → 2x parallel clone_fleet_cow → hibernate/resume → terminate_all
2. **`idempotent_terminate_unknown`**: terminate an instance that was never provisioned (should succeed)

## Architecture

```
┌─────────────────────────────────────────────────────────────────┐
│  deeplethe/sandstorm                                            │
│  (AI agent fleet orchestrator)                                  │
└──────────────────────────────┬──────────────────────────────────┘
                               │
                               ▼
                    ┌──────────────────────────────┐
                    │ ChronoVmSandstormProvider    │
                    │ (SandstormProvider trait)    │
                    └──────────────┬───────────────┘
                                   │
                    ┌──────────────┴───────────────┐
                    │ ChronoVmEngine               │
                    │ (Edge REST client)           │
                    └──────────────┬───────────────┘
                                   │
                    ┌──────────────┴───────────────┐
                    │ ChronoVM Edge REST API       │
                    │ (bare-metal KVM microVMs)    │
                    └──────────────────────────────┘
```

**Key Components:**
- **`ChronoVmEngine`**: Raw REST client for ChronoVM Edge API (create, exec, checkpoint, fork, sleep, wake, destroy)
- **`SandstormProvider` trait**: Fleet lifecycle (provision, exec, artifact I/O, snapshot, CoW clone, hibernate, resume, terminate)
- **`PlacementRouter`**: Deterministic offload policy (trust tier, workload type, resource ceilings)
- **`SandboxQuota`**: Per-instance resource budget (vCPUs, memory, timeout, max forks)

## ChronoVM Edge API

This crate wraps the [ChronoVM Edge REST API](https://chronovm.com/docs/api) with sentinel-framed exit codes, base64 file transport, and Merkle CoW checkpoints.

**Zero-Auth Endpoints:**
- `POST /edge/v1/agent/trial` — instant `$0.25` trial key (24h TTL)
- `GET /edge/v1/sandboxes` — create sandbox
- `POST /edge/v1/sandboxes/{id}/exec` — exec with sentinel exit codes
- `POST /edge/v1/sandboxes/{id}/checkpoint` — Merkle CoW snapshot
- `POST /edge/v1/sandboxes/{id}/sleep` — hibernate at `$0/hr`
- `POST /edge/v1/sandboxes/{id}/wake` — resume from sleep
- `DELETE /edge/v1/sandboxes/{id}` — idempotent destroy (404 treated as success)

## Constraints

- **Pure Rust** (edition 2021, `#![forbid(unsafe_code)]`)
- **Apache-2.0 license**
- **Zero OpenSSL** (uses `rustls-tls`)
- **Zero `.unwrap()` or `.expect()`** in `src/`
- **50+ unit tests** covering quota validation, placement routing, serde roundtrips, sentinel extraction, shell quoting, base64 I/O, error mapping
- **2 live E2E tests** (run with `cargo test --test live_e2e -- --ignored`)
- **1 `no_run` doc test** in `src/lib.rs`

## Development

```bash
cd packages/sandstorm-chronovm-provider
cargo clippy --all-targets -- -D warnings
cargo test
```

## Links

- [ChronoVM Homepage](https://chronovm.com)
- [ChronoVM Edge API Docs](https://chronovm.com/docs/api)
- [deeplethe/sandstorm](https://github.com/deeplethe/sandstorm)
- [GitHub Repository](https://github.com/apenugon/chronovm)