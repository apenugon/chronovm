# mistralrs-chronovm-tool

Pure-Rust ChronoVM agent toolkit for [EricLBuehler/mistral.rs](https://github.com/EricLBuehler/mistral.rs), implementing the exact `Agent` async tool-calling contract (`mistralrs/src/agent.rs`: `CalledFunction`, `ToolSpec`, `AsyncToolCallback`, `ToolRegistration`) on top of **ChronoVM** bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs.

This is **Pure-Rust crate #38** in the ChronoVM adapter family.

## Hosted Service Notice

This toolkit talks to the hosted ChronoVM Edge REST service at **<https://chronovm.com>**.

- **Free Starter tier** (no credit card): <https://chronovm.com/studio?tab=billing>
- **Autonomous agent trial** ($0.25 credit, 24h): `POST https://chronovm.com/edge/v1/agent/trial`
- **Self-hosted Edge**: set `CHRONOVM_BASE_URL` environment variable

## Installation

```toml
[dependencies]
mistralrs-chronovm-tool = { path = "../packages/mistralrs-chronovm-tool" }
```

Or from crates.io (when published):

```toml
[dependencies]
mistralrs-chronovm-tool = "0.1"
```

## Usage

```rust
use mistralrs_chronovm_tool::{
    contract::{AgentToolkit, CalledFunction},
    toolkit::ChronoVmAgentToolkit,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Build toolkit from environment (CHRONOVM_API_KEY required)
    let toolkit = ChronoVmAgentToolkit::from_env()?;

    // Register all 9 tools with mistralrs::AgentBuilder
    let registrations = toolkit.register_all();
    // ... pass to AgentBuilder ...

    // Or dispatch directly
    let call = CalledFunction::new(
        "chronovm_create_sandbox",
        r#"{"name":"my-sandbox","template":"coding-agent"}"#,
    );
    let result = toolkit.dispatch(call)?;
    println!("{result}");

    Ok(())
}
```

## Agent Contract

Implements the `EricLBuehler/mistral.rs` Agent async tool-calling contract from `mistralrs/src/agent.rs`:

| Type | Fields |
|------|--------|
| `CalledFunction` | `name`, `arguments` |
| `ToolSpec` | `name`, `description`, `parameters` |
| `AsyncToolCallback` | `dyn Fn(CalledFunction) -> Pin<Box<dyn Future<Output = Result<String, Error>> + Send>> + Send + Sync` |
| `ToolRegistration` | `spec`, `callback` |

### 9 Native Tools

| Tool | Description |
|------|-------------|
| `chronovm_create_sandbox` | Create a new microVM sandbox |
| `chronovm_exec` | Execute a shell command in a sandbox |
| `chronovm_write_file` | Write a file into a sandbox (base64 round-trip) |
| `chronovm_read_file` | Read a file from a sandbox (base64 round-trip) |
| `chronovm_checkpoint` | Take a Merkle CoW checkpoint |
| `chronovm_fork` | Fork a new sandbox from a checkpoint |
| `chronovm_sleep` | Hibernate a sandbox at $0/hr |
| `chronovm_wake` | Wake a hibernated sandbox |
| `chronovm_destroy` | Destroy a sandbox (404-idempotent) |

### Trait

```rust
pub trait AgentToolkit: Send + Sync {
    fn register_all(&self) -> Vec<ToolRegistration>;
    fn dispatch(&self, call: CalledFunction) -> Result<String, Error>;
}
```

## ChronoVM Edge REST

| Method | Path | Purpose |
|--------|------|---------|
| `POST` | `/edge/v1/sandboxes` | Create sandbox (`{"template","vcpus","mem_mib"}`) |
| `POST` | `/edge/v1/sandboxes/{id}/exec` | Run command (`{"command": "..."}`) |
| `POST` | `/edge/v1/sandboxes/{id}/checkpoint` | Merkle CoW checkpoint (body `{}`) |
| `POST` | `/edge/v1/sandboxes/{id}/sleep` | Hibernate at $0/hr (body `{}`) |
| `POST` | `/edge/v1/sandboxes/{id}/wake` | Resume (body `{}`) |
| `DELETE` | `/edge/v1/sandboxes/{id}` | Destroy (404 is idempotent OK) |

## Wire Conventions

1. **Sandbox ID resolution**: top-level `vm_id` → `sandbox_id` → `id` FIRST; `daemon.*` is last-resort fallback.
2. **Exec framing**: `__MRS_CVM_EXIT__:%s` sentinel footer with `%s` and `"$__rc"` as separate argv.
3. **Timeout wrapping**: `timeout <secs> sh -c '<cd && cmd>'` so POSIX `timeout` never execs the `cd` builtin.
4. **File I/O**: base64 round-trip with `mkdir -p "$(dirname ...)"`, all ASCII whitespace stripped before decode.
5. **No lock across `.await`**: state snapshotted and guard dropped before every remote call.

## Purity Guarantees

- **Zero OpenSSL**: `reqwest` built with `rustls-tls` only.
- **Zero `unsafe`**: `#![forbid(unsafe_code)]` (not even in tests).
- **Zero warnings**: `cargo clippy --all-targets -- -D warnings` passes clean.

## Testing

```bash
# Unit tests (45+ tests, no API key needed)
cargo test

# Live E2E (requires CHRONOVM_API_KEY)
CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored --nocapture

# Lint
cargo clippy --all-targets -- -D warnings
```

## License

MIT

## Repository

<https://github.com/apenugon/chronovm>