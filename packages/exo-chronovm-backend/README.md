# exo-chronovm-backend

Pure-Rust ChronoVM sandbox seam for [exoharness/exo](https://github.com/exoharness/exo)'s `AgentBackend` contract, implemented on top of [ChronoVM](https://chronovm.com) bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs.

## Hosted Service Notice

This backend talks to the **hosted ChronoVM Edge REST service** at [https://chronovm.com](https://chronovm.com). 

- **Free tier**: 1-click GitHub OAuth at [chronovm.com/studio](https://chronovm.com/studio?tab=billing) gives you $5 credit, no credit card required.
- **Self-hosted**: also supported via the `CHRONOVM_BASE_URL` environment variable.

## Quick Start

```toml
[dependencies]
exo-chronovm-backend = "0.1"
tokio = { version = "1", features = ["full"] }
```

```rust
use exo_chronovm_backend::{
    backend::ChronoVmAgentBackend,
    contract::{AgentBackend, AgentDefinition, ThreadOptions},
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Build from environment (requires CHRONOVM_API_KEY)
    let backend = ChronoVmAgentBackend::from_env()?;

    let definition = AgentDefinition::new("my-agent")
        .with_template("coding-agent")
        .with_vcpus(2)
        .with_mem_mib(2048)
        .with_workspace_dir("/workspace");

    let handle = backend
        .create_managed_agent(&definition, "my-agent", "my-agent")
        .await?;

    let opts = ThreadOptions::from_harness("claude-code").with_timeout(300);
    let outcome = backend.exec_in_agent(&handle, "echo 'hello'", &opts).await?;

    println!("exit: {}", outcome.exit_code);
    println!("stdout: {}", outcome.stdout);

    Ok(())
}
```

## Features

This backend implements exo's `AgentBackend` contract and adds ChronoVM superpowers:

- **Managed agents**: one KVM microVM per agent, provisioned from a template
- **File I/O**: base64 round-trip artifact transfer with automatic parent-dir creation
- **Threads**: bookkeeping-tracked work threads with cwd isolation
- **Timeouts**: POSIX `timeout(1)` wrapping with `cd && cmd` pipeline support
- **Sentinel framing**: in-VM `__EXO_CVM_EXIT__` wrapper captures exit codes across the daemon boundary
- **Checkpoint/fork**: Merkle CoW snapshots and ~11 ms fork clones
- **Sleep/wake**: park at $0/hr idle billing and resume
- **Cleanup**: failed provisioning auto-destroys the VM; `delete_agent` tears down forks

## Wire Conventions

### Sandbox ID Resolution

The public sandbox id is **always** parsed from:

1. Top-level `vm_id` (primary)
2. Top-level `sandbox_id`
3. Top-level `id`
4. `daemon.vm_id` (last resort — internally tenant-prefixed)

**Never** prefers `daemon.*` over top-level fields.

### Create Payload

`POST /edge/v1/sandboxes` with:

```json
{
  "template": "coding-agent",
  "vcpus": 2,
  "mem_mib": 2048
}
```

**Never** `vcpu` or `memory_mb`.

### Exec Command

`POST /edge/v1/sandboxes/{id}/exec` with:

```json
{
  "command": "(echo hello)\n__rc=$?; printf '\n__EXO_CVM_EXIT__:%s\n' \"$__rc\""
}
```

Field is `command`, never `cmd`.

### Timeout Wrapping

When `timeout_secs` is set, the entire `cd <cwd> && <cmd>` pipeline is wrapped:

```bash
timeout 300 sh -c 'cd /workspace && echo hello'
```

POSIX `timeout` **never** tries to exec the shell builtin `cd` directly.

### Checkpoint

`POST /edge/v1/sandboxes/{id}/checkpoint` (SINGULAR path) with body `{}`.

Response parser prefers `daemon.ckpt_id`, falls back to top-level `ckpt_id` / `checkpoint_id` / `id`.

### File Transfer

`write_artifact` / `read_artifact` base64 round-trip payloads:

- **Writes** use `mkdir -p "$(dirname ...)"` to create parent dirs
- **Decodes** strip ALL ASCII whitespace (Linux `base64` wraps at 76 columns)

## Configuration

```rust
use exo_chronovm_backend::client::ChronoVmConfig;

let cfg = ChronoVmConfig::new("https://chronovm.com", "cvm_trk_...")
    .with_template("coding-agent")
    .with_vcpus(4)
    .with_mem_mib(4096)
    .with_workspace_dir("/workspace");

let backend = ChronoVmAgentBackend::new(cfg)?;
```

Or from environment:

- `CHRONOVM_API_KEY` (required)
- `CHRONOVM_BASE_URL` (optional, defaults to `https://chronovm.com`)
- `CHRONOVM_WORKSPACE_DIR` (optional, defaults to `/workspace`)

## Purity

- **Zero OpenSSL**: `reqwest` uses `rustls-tls` only
- **Zero `unsafe`** (not even in tests): `#![forbid(unsafe_code)]`
- **Zero warnings** under `cargo clippy --all-targets -- -D warnings`

## ChronoVM Superpowers

```rust
use exo_chronovm_backend::contract::AgentBackend;

// Take a Merkle CoW checkpoint
let ckpt_id = backend.checkpoint_agent(&handle).await?;

// Fork a new VM from checkpoint (~11 ms)
let child_handle = backend.fork_agent(&handle, "my-fork").await?;

// Hibernate at $0/hr
backend.sleep_agent(&handle).await?;

// Resume
backend.wake_agent(&handle).await?;

// Destroy (plus all forks)
backend.delete_agent(&handle).await?;
```

## Architecture

This crate re-declares a minimal, self-contained mirror of the upstream exo contract:

- `AgentBackend` — the managed-agent trait
- `AgentDefinition` — declarative sizing + env + artifacts
- `AgentHandle` — opaque handle to a provisioned agent
- `ThreadOptions` / `ThreadInfo` — per-thread runtime config and status
- `SessionId` / `ExecOutcome` — session and exec lifecycle types
- `BackendError` — error taxonomy

This lets downstream code depend on this single crate without pulling in the whole exo workspace.

## Testing

### Unit Tests (No HTTP)

```bash
cargo test
```

Covers:

- Serde contracts and wire field names
- Sandbox/checkpoint ID precedence
- Timeout + cd wrapping
- Sentinel parsing
- Base64 round-trip
- Validation without HTTP
- Error mapping

### Live E2E Tests (Real ChronoVM)

```bash
CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored --nocapture
```

Tests the full lifecycle:

1. `create_managed_agent` → provision a microVM
2. `write_artifact` / `read_artifact` → file I/O
3. `configure_thread` → materialize a thread
4. `exec_in_agent` → run a command
5. `checkpoint_agent` → take a snapshot
6. `fork_agent` → create a child VM
7. `sleep_agent` / `wake_agent` → hibernate and resume
8. **ALWAYS** destroy all created VMs, even on failure

## License

MIT — see [LICENSE](LICENSE).

## Links

- **Repository**: [github.com/apenugon/chronovm](https://github.com/apenugon/chronovm)
- **Homepage**: [chronovm.com](https://chronovm.com)
- **exo contract**: [crates/managed-agents/src/lib.rs](https://github.com/exoharness/exo)
- **ChronoVM skill**: `npx skills add apenugon/chronovm`