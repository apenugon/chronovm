# spiceai-chronovm-tool

Pure-Rust ChronoVM tool seam for [spiceai/spiceai]'s `SpiceModelTool` + `SpiceToolCatalog` contract (`crates/runtime/src/tools/mod.rs`), backed by **ChronoVM** bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs.

This is Pure-Rust crate #37 in the ChronoVM adapter family. It re-declares a minimal, self-contained mirror of the upstream Spice.ai tool seam — `ToolAccess`, `SpiceModelTool`, and `SpiceToolCatalog` — so downstream code can depend on this single crate without pulling in the whole `spiceai` workspace, and implements a `ChronoVmToolCatalog` exposing **nine** ChronoVM microVM tools.

## Contract

The crate re-declares a minimal, self-contained mirror of the upstream Spice.ai tool seam:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolAccess { ReadOnly, ReadWrite }

#[async_trait]
pub trait SpiceModelTool: Send + Sync {
    fn name(&self) -> Cow<'_, str>;
    fn description(&self) -> Option<Cow<'_, str>>;
    fn parameters(&self) -> Option<serde_json::Value>;
    fn access(&self) -> ToolAccess;
    async fn run(&self, args: &str) -> Result<serde_json::Value, Box<dyn std::error::Error + Send + Sync>>;
}

#[async_trait]
pub trait SpiceToolCatalog: Send + Sync {
    fn name(&self) -> &str;
    fn as_any(&self) -> &dyn std::any::Any;
    async fn all(&self) -> Vec<Arc<dyn SpiceModelTool>>;
}
```

`ChronoVmToolCatalog` implements `SpiceToolCatalog`, and the following nine tools implement `SpiceModelTool`:

| Tool | Access | Purpose |
|------|--------|---------|
| `chronovm_create_sandbox` | ReadWrite | Provision a microVM under a caller-chosen name |
| `chronovm_exec` | ReadWrite | Run a POSIX shell command |
| `chronovm_write_file` | ReadWrite | Write a file (base64 round-trip) |
| `chronovm_read_file` | ReadOnly | Read a file (base64 round-trip) |
| `chronovm_checkpoint` | ReadOnly | Merkle CoW snapshot |
| `chronovm_fork` | ReadWrite | New VM from a checkpoint |
| `chronovm_sleep` | ReadWrite | Hibernate at `$0/hr` |
| `chronovm_wake` | ReadWrite | Resume a hibernated VM |
| `chronovm_destroy` | ReadWrite | Destroy a VM (idempotent 404) |

All nine tools share a single `ChronoVmEngine` (HTTP client + sandbox registry). Each tool's `run` accepts the model-supplied raw JSON `args` string.

## Installation

```toml
[dependencies]
spiceai-chronovm-tool = "0.1"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
serde_json = "1"
```

## Usage

### Quick Start

```rust
use spiceai_chronovm_tool::{ChronoVmToolCatalog, SpiceModelTool, SpiceToolCatalog};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Build the catalog from environment (CHRONOVM_API_KEY)
    let catalog = ChronoVmToolCatalog::from_env()?;

    // Discover the nine tools
    let tools = catalog.all().await;
    for tool in &tools {
        println!("{}: {:?} ({})", tool.name(), tool.access(), tool.description().unwrap_or_default().as_ref().map(|d| d.chars().take(40).collect::<String>()).unwrap_or_default());
    }

    // Drive the lifecycle by name
    let create = tools.iter().find(|t| t.name() == "chronovm_create_sandbox").unwrap();
    let out = create.run(r#"{"name":"demo"}"#).await?;
    println!("sandbox_id = {}", out["sandbox_id"]);

    let exec = tools.iter().find(|t| t.name() == "chronovm_exec").unwrap();
    let out = exec.run(r#"{"sandbox":"demo","command":"echo hello"}"#).await?;
    println!("stdout = {}", out["stdout"]);

    // Clean up (idempotent)
    let destroy = tools.iter().find(|t| t.name() == "chronovm_destroy").unwrap();
    destroy.run(r#"{"sandbox":"demo"}"#).await?;
    Ok(())
}
```

### Configuration

```rust
use spiceai_chronovm_tool::ChronoVmConfig;

// From environment (CHRONOVM_API_KEY, optional CHRONOVM_BASE_URL)
let cfg = ChronoVmConfig::from_env()?;

// Explicit values with builders
let cfg = ChronoVmConfig::new("https://chronovm.com", "cvm_trk_...")
    .with_template("coding-agent")
    .with_vcpus(2)
    .with_mem_mib(2048)
    .with_workspace_dir("/workspace");
```

## ChronoVM Edge REST

This tool seam talks to the hosted ChronoVM Edge REST service at <https://chronovm.com>. A free Starter tier (no credit card) is available at <https://chronovm.com/studio?tab=billing>. Self-hosted Edge is also supported via `ChronoVmConfig::from_env()` (reading `CHRONOVM_BASE_URL`).

### Wire Conventions

The tool seam follows the exact ChronoVM Edge wire protocol:

- **Sandbox ID resolution**: top-level `vm_id` → `sandbox_id` → `id` FIRST; `daemon.*` fields are last-resort only
- **Create**: `POST /edge/v1/sandboxes` with `{"template", "vcpus", "mem_mib"}`
- **Exec**: `POST /edge/v1/sandboxes/{id}/exec` with `{"command": "..."}`, wrapped in `__SPICE_CVM_EXIT__:%s` printf sentinel
- **Exec response**: output is parsed from `daemon.clean_stdout` / `daemon.stdout` / `daemon.stderr` / `daemon.exit_code` (fallback top-level `stdout` / `stderr` / `exit_code`) — BOTH shapes
- **Timeout**: `timeout <secs> sh -c 'cd <cwd> && cmd'` so POSIX `timeout` never tries to exec the shell builtin `cd` directly
- **File I/O**: base64 round-trip with `mkdir -p "$(dirname <quoted>)"`, all ASCII whitespace stripped before decode, exit sentinel stripped BEFORE base64 decode
- **Checkpoint**: `POST /edge/v1/sandboxes/{id}/checkpoint` with `{}` → `daemon.ckpt_id` (fallback `ckpt_id`)
- **Fork**: `POST /edge/v1/sandboxes` with `template: ckpt_id`
- **Sleep/Wake**: `POST /sleep` & `/wake` with `{}`
- **Destroy**: `DELETE /edge/v1/sandboxes/{id}` (404 is idempotent OK)

### Sandbox Registry

The `ChronoVmEngine` tracks sandboxes keyed by a caller-chosen name. `chronovm_exec` / `chronovm_write_file` / `chronovm_read_file` / `chronovm_checkpoint` / `chronovm_fork` / `chronovm_sleep` / `chronovm_wake` / `chronovm_destroy` accept either a registered name or a raw `sbx-...` sandbox id. No lock is ever held across an `.await` (satisfying `clippy::await_holding_lock`).

## Testing

```bash
# Offline unit tests (no API key required) — 74 tests
cargo test

# Live end-to-end tests (against the real ChronoVM Edge service)
CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored --nocapture
```

The live E2E test exercises the full lifecycle — create → write_file → read_file → exec → checkpoint → fork → sleep/wake → **ALWAYS destroy all created VMs even on failure**.

## Purity

- **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only
- **Zero `unsafe`**: `#![forbid(unsafe_code)]`
- **Zero warnings** under `cargo clippy --all-targets -- -D warnings`

## License

Apache-2.0

## See Also

- [ChronoVM](https://chronovm.com) — Fastest Linux microVM cloud for parallel agent swarms
- [spiceai/spiceai](https://github.com/spiceai/spiceai) — Upstream SpiceModelTool + SpiceToolCatalog contract
- [openbitfun-chronovm-runtime](../openbitfun-chronovm-runtime/) — Reference Pure-Rust crate #35
- [zeroshot-chronovm-worker](../zeroshot-chronovm-worker/) — Reference Pure-Rust crate #36

[spiceai/spiceai]: https://github.com/spiceai/spiceai