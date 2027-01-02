# wasmtime-chronovm-escalation

**Pure-Rust community escalation crate for [bytecodealliance/wasmtime](https://github.com/bytecodealliance/wasmtime)**: run fast WASI Preview 2 components locally inside Wasmtime and deterministically escalate capability-exceeding steps — native C/Python/Rust toolchains, nested builds, full Linux syscalls, headless Chromium — into isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVMs on ChronoVM with Merkle CoW fork and `$0/hr` idle sleep.

## Overview

WASI Preview 2 components are fast, but some real steps exceed what the local sandbox can serve: a `cargo build` needs a native toolchain, a Playwright step needs headless Chromium, a syscall-heavy step needs the full Linux kernel. This crate gives you:

- **Deterministic router**: `WasiEscalationPolicy::decide(&WasiCapabilityRequest)` returns a `WasiRouteDecision` — `RunInWasmtimeWasi` or `EscalateToChronoVmKvm` with an explicit `WasiEscalationReason`.
- **`WasmtimeBridge` trait / `ChronoVmWasmtimeBridge`**: provision, run (POSIX `export` env + cwd), preopen file sync/read (base64), snapshot (Merkle CoW), parallel fork (isolated engine clones), sleep/wake (`$0/hr`), destroy.
- **`ChronoVmEngine` + `ChronoVmClient`**: the Edge REST machinery — sentinel-framed exit codes, base64 file transport, idempotent destroy (404 = success).

## Quickstart

### Zero-Signup Trial Key (~7ms)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"wasmtime-agent","purpose":"escalation"}'
```

Returns a `cvm_trk_*` key good for ~30+ real KVM microVM runs (24h TTL, `$0.25` credit, 1 concurrent 2-vCPU/2-GiB VM).

### Installation

```toml
[dependencies]
wasmtime-chronovm-escalation = { git = "https://github.com/apenugon/chronovm", package = "wasmtime-chronovm-escalation" }
tokio = { version = "1", features = ["full"] }
```

### Route + Escalate a WASI Step

```rust,no_run
use wasmtime_chronovm_escalation::{
    ChronoVmWasmtimeBridge, WasmtimeBridge, WasiCapabilityRequest,
    WasiEscalationPolicy, WasiEscalationReason, ProvisionRequest,
    WasmtimeStepRequest, EscalationSizing,
};

#[tokio::main]
async fn main() -> Result<(), wasmtime_chronovm_escalation::Error> {
    let bridge = ChronoVmWasmtimeBridge::from_api_key("cvm_trk_your_key")?;

    // Route: does this step fit inside Wasmtime WASI Preview 2?
    let policy = WasiEscalationPolicy::default();
    let request = WasiCapabilityRequest {
        needs_full_syscalls: false,
        needs_native_toolchain: true, // cargo build!
        needs_outbound_network: false,
        needs_browser: false,
        requested_vcpus: 4,
        requested_mem_mib: 2048,
    };
    let decision = policy.decide(&request);
    assert!(decision.should_escalate());

    // Provision an isolated KVM microVM escalation session.
    let session = bridge
        .provision_session(&ProvisionRequest {
            session_id: "wasmtime-step-1".to_string(),
            template: "coding-agent".to_string(),
            sizing: EscalationSizing {
                vcpus: decision.vcpus,
                mem_mib: decision.mem_mib,
            },
            escalation_reason: decision.reason
                .unwrap_or(WasiEscalationReason::ExplicitPolicyOverride),
        })
        .await?;

    // Sync a WASI preopen file into the microVM.
    bridge
        .sync_preopen_file("wasmtime-step-1", "/workspace/build.rs", b"fn main() {}")
        .await?;

    // Run an escalated step with POSIX env + cwd support.
    let result = bridge
        .run_step(
            &WasmtimeStepRequest::new("wasmtime-step-1", "cargo build --release")
                .with_cwd("/workspace")
                .with_env("RUSTFLAGS", "-C target-cpu=native")
                .with_timeout(300),
        )
        .await?;
    assert!(result.is_success());

    // Snapshot (Merkle CoW) + parallel fork for fanout.
    let ckpt_id = bridge.snapshot_session("wasmtime-step-1").await?;
    // bridge.fork_parallel_sessions(...) — see tests/live_e2e.rs

    // Park idle sessions at $0/hr.
    bridge.sleep_session("wasmtime-step-1").await?;
    bridge.wake_session("wasmtime-step-1").await?;

    // Tear down idempotently.
    bridge.destroy_all().await?;
    Ok(())
}
```

## WASI-to-KVM Routing Matrix

The `WasiEscalationPolicy` router is pure and deterministic. Priority (first match wins):

| Step Demand | Route | `WasiEscalationReason` |
|---|---|---|
| `always_escalate = true` | `EscalateToChronoVmKvm` | `explicit_policy_override` |
| `needs_native_toolchain` (C/Python/Rust toolchain) | `EscalateToChronoVmKvm` | `native_toolchain_required` |
| `needs_browser` (headless Chromium) | `EscalateToChronoVmKvm` | `browser_automation_required` |
| `needs_full_syscalls` (full Linux kernel) | `EscalateToChronoVmKvm` | `full_syscalls_required` |
| `needs_outbound_network` | `EscalateToChronoVmKvm` | `outbound_network_required` |
| `requested_vcpus > max_local_vcpus` (default 2) | `EscalateToChronoVmKvm` | `vcpu_budget_exceeded` |
| `requested_mem_mib > max_local_mem_mib` (default 4096) | `EscalateToChronoVmKvm` | `memory_budget_exceeded` |
| None of the above | `RunInWasmtimeWasi` | — (stays local) |

Escalated sessions are sized from `decision.vcpus` / `decision.mem_mib` (clamped to ≥1 vCPU / ≥512 MiB). Each demand flag can be individually disabled via `WasiEscalationPolicy` fields; `WasiEscalationPolicy::never_escalate()` / `always_escalate()` give the extremes.

## API

### `WasmtimeBridge` Trait

```rust
#[async_trait]
pub trait WasmtimeBridge: Send + Sync {
    async fn provision_session(&self, req: &ProvisionRequest) -> Result<WasmtimeSession, Error>;
    async fn run_step(&self, req: &WasmtimeStepRequest) -> Result<WasmtimeStepResult, Error>;
    async fn sync_preopen_file(&self, session_id: &str, guest_path: &str, bytes: &[u8]) -> Result<(), Error>;
    async fn read_preopen_file(&self, session_id: &str, guest_path: &str) -> Result<Vec<u8>, Error>;
    async fn snapshot_session(&self, session_id: &str) -> Result<String, Error>;
    async fn fork_parallel_sessions(&self, req: &ForkRequest) -> Result<Vec<WasmtimeSession>, Error>;
    async fn sleep_session(&self, session_id: &str) -> Result<(), Error>;
    async fn wake_session(&self, session_id: &str) -> Result<(), Error>;
    async fn destroy_session(&self, session_id: &str) -> Result<(), Error>;
    async fn destroy_all(&self) -> Result<(), Error>;
}
```

`run_step` wraps the command in POSIX `export 'KEY'='value'` statements joined with `&&`, honors `cwd` via `cd '<dir>' && ...`, and applies `timeout <secs> sh -c ...` when a timeout is set. `fork_parallel_sessions` uses isolated engine clones (shared HTTP pool, per-branch sandbox registries) so parallel fanouts never fight over registry locks.

### Configuration

Environment variables:

- `CHRONOVM_API_KEY` — Bearer API key (required).
- `CHRONOVM_BASE_URL` — Override base URL (default: `https://chronovm.com`).
- `CHRONOVM_WORKSPACE_DIR` — Default workspace directory (default: `/workspace`).

## Live Tests

Two E2E tests cover the full lifecycle. Run them with a live ChronoVM API key:

```bash
export CHRONOVM_API_KEY="cvm_trk_your_key"
cargo test --test live_e2e -- --ignored
```

**Coverage:**
1. **`live_wasmtime_full_lifecycle`**: route capability request → provision → `sync_preopen_file` → `run_step` (env + cwd, `.trim()` stdout check) → `read_preopen_file` → snapshot → 2x parallel CoW fork (+ CoW inheritance check) → sleep/wake → destroy.
2. **`live_wasmtime_idempotent_destroy_unknown_session`**: destroying a session that was never provisioned succeeds.

## Constraints

- **Pure Rust** (edition 2021, `#![forbid(unsafe_code)]`)
- **Apache-2.0 license**
- **Zero OpenSSL** (`reqwest` with `rustls-tls`)
- **Zero `.unwrap()` / `.expect()`** in `src/`
- **55+ unit tests**: policy routing, serde roundtrips, POSIX shell quoting & env wrapping, sentinel extraction, base64 I/O, error mapping, config builders, offline registry/engine/bridge behavior
- **1 `no_run` doc test** in `src/lib.rs`
- **2 live E2E tests** (`cargo test --test live_e2e -- --ignored`)

## Development

```bash
cd packages/wasmtime-chronovm-escalation
cargo clippy --all-targets -- -D warnings
cargo test
```

## Links

- [ChronoVM Homepage](https://chronovm.com)
- [Wasmtime](https://github.com/bytecodealliance/wasmtime)
- [GitHub Repository](https://github.com/apenugon/chronovm)