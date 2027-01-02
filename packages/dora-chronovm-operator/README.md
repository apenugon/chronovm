# dora-chronovm-operator

Pure-Rust ChronoVM dataflow operator for [dora-rs/dora]'s `DoraOperator` seam,
implementing the `AsyncDoraOperator` trait with support for nine microVM operations
backed by **ChronoVM** bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

This is Pure-Rust crate **#39** in the ChronoVM adapter family.

## Hosted Service

Talks to the hosted ChronoVM Edge REST service at <https://chronovm.com>.

- **Zero-Signup Instant Start**: `curl -X POST https://chronovm.com/edge/v1/agent/trial`
- **Free Starter**: $5 credit, no card required at <https://chronovm.com/studio?tab=billing>
- **MCP Registry**: `io.github.apenugon/chronovm@0.4.16` (connect at `https://chronovm.com/mcp`)

Self-hosted Edge is also supported via `CHRONOVM_BASE_URL` environment variable.

## Quick Start

```bash
cargo add dora-chronovm-operator
```

```rust
use dora_chronovm_operator::{ChronoVmDoraOperator, DoraEvent, AsyncDoraOperator};
use serde_json::json;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let operator = ChronoVmDoraOperator::from_env()?;

    // Create a sandbox
    let event = DoraEvent::Input {
        id: "create_sandbox".to_string(),
        payload: json!({ "name": "my-vm" }),
    };
    let (status, outputs) = operator.on_event(event).await?;

    // Handle outputs...

    Ok(())
}
```

## Input Ports

| Port | Purpose | Key Payload Fields | Output ID |
|------|---------|-------------------|-----------|
| `create_sandbox` | Provision a microVM | `name`, `template?`, `vcpus?`, `mem_mib?` | `sandbox_created` |
| `exec` | Run a shell command | `sandbox`, `command`, `cwd?`, `timeout_secs?` | `exec_result` |
| `write_file` | Write a file (base64 round-trip) | `sandbox`, `path`, `content` | `file_written` |
| `read_file` | Read a file (base64 round-trip) | `sandbox`, `path` | `file_content` |
| `checkpoint` | Merkle CoW snapshot | `sandbox` | `checkpoint_created` |
| `fork` | Create VM from checkpoint | `name`, `checkpoint_id` | `sandbox_forked` |
| `sleep` | Hibernate at `$0/hr` | `sandbox` | `sandbox_slept` |
| `wake` | Resume a hibernated VM | `sandbox` | `sandbox_woken` |
| `destroy` | Destroy a VM (idempotent 404) | `sandbox` | `sandbox_destroyed` |

On `DoraEvent::Stop`, all tracked active sandboxes are automatically destroyed.

## Wire Rules

This crate enforces strict adherence to the ChronoVM Edge wire contract:

1. **Sandbox ID resolution**: top-level `vm_id` → `sandbox_id` → `id` first (never prefer `daemon.vm_id`)
2. **Create**: `POST /edge/v1/sandboxes` with `{"template", "vcpus", "mem_mib"}`
3. **Exec**: `POST /edge/v1/sandboxes/{id}/exec` with `{"command": "..."}`, wrapped in `__DORA_CVM_EXIT__` sentinel
4. **Exec response parsing**: both `daemon.*` and top-level fields
5. **POSIX timeout + cd rule**: `timeout <secs> sh -c '<cd && cmd>'`
6. **File I/O**: base64 round-trip with `mkdir -p "$(dirname ...)"`
7. **No lock across `.await`**: registry state snapshotted before remote calls
8. **Checkpoint/Fork/Sleep/Wake**: singular `POST .../checkpoint`, fork via `template: ckpt_id`
9. **Destroy**: `DELETE /edge/v1/sandboxes/{id}` (404 is idempotent Ok)

## Purity Guarantees

- **Zero OpenSSL**: `reqwest` built with `rustls-tls` only
- **Zero `unsafe`**: `#![forbid(unsafe_code)]` enforced crate-wide
- **Zero warnings**: clean under `cargo clippy --all-targets -- -D warnings`
- **Apache-2.0 license**: matching `dora-rs/dora`

## Testing

### Unit Tests (53 tests, no network required)

```bash
cargo test --test unit_test
```

### Live E2E Tests (ignored by default)

```bash
CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored --nocapture
```

The live E2E suite exercises the full lifecycle:
1. `create_sandbox` — provision a microVM
2. `write_file` / `read_file` — file I/O round-trip
3. `exec` with cwd+timeout — run a command
4. `checkpoint` — Merkle CoW snapshot
5. `fork` — child VM from checkpoint
6. `sleep` / `wake` — hibernate and resume
7. `DoraEvent::Stop` — auto-cleanup all sandboxes

## Architecture

```
DoraEvent
    ↓
ChronoVmDoraOperator::on_event()
    ↓
┌─────────────────────────────────────────┐
│ Input port dispatch                     │
│ (create_sandbox, exec, write_file, ...) │
└─────────────────────────────────────────┘
    ↓
ChronoVmEngine
    ├─ Sandbox registry (Arc<RwLock<HashMap>>)
    ├─ Config (base URL, API key, template)
    └─ HTTP client (reqwest + rustls)
    ↓
ChronoVM Edge REST API
    ├─ POST /edge/v1/sandboxes
    ├─ POST /edge/v1/sandboxes/{id}/exec
    ├─ POST /edge/v1/sandboxes/{id}/checkpoint
    ├─ POST /edge/v1/sandboxes/{id}/sleep
    ├─ POST /edge/v1/sandboxes/{id}/wake
    └─ DELETE /edge/v1/sandboxes/{id}
```

## Key Modules

- **`contract.rs`**: `DoraEvent`, `DoraStatus`, `DoraOutput`, `AsyncDoraOperator` trait
- **`client.rs`**: Wire payloads, POSIX shell helpers, base64 encoding, checkpoint ID extraction
- **`engine.rs`**: `ChronoVmEngine` — sandbox registry + Edge REST machinery
- **`operator.rs`**: `ChronoVmDoraOperator` — input port handlers + `on_event` dispatch
- **`error.rs`**: Error taxonomy with coarse `ErrorKind` classification

## Related Crates

- [spiceai-chronovm-tool](../spiceai-chronovm-tool) — Spice.ai tool seam (#37)
- [openbitfun-chronovm-runtime](../openbitfun-chronovm-runtime) — Openbitfun runtime (#38)
- [dora-node-api](https://docs.rs/dora-node-api) — Upstream Dora operator API (v0.4+)

## References

- **Dora-rs**: https://github.com/dora-rs/dora (Rust & Python dataflow middleware)
- **ChronoVM**: https://chronovm.com (Bare-metal Linux KVM microVM cloud)
- **Operator API**: `apis/rust/operator/src/lib.rs` (upstream trait definition)

## License

Apache-2.0