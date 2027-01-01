# `astrid-chronovm-engine`

Pure-Rust remote Linux 6.12 KVM microVM `ExecutionEngine` & capability-gated capsule sandbox crate for **[`astrid-runtime/astrid`](https://github.com/astrid-runtime/astrid)** (`crates/astrid-capsule/src/engine/mod.rs` + `crates/astrid-mcp`), backed by **[ChronoVM](https://chronovm.com)** bare-metal AMD Zen 5 KVM microVMs.

- **Pure Rust, zero OpenSSL, zero `unsafe`** (`reqwest` + `rustls-tls`, `tokio`, `async-trait`, `serde`, `thiserror`)
- **Mirrors Astrid's `ExecutionEngine` trait** — `CapsuleContext` (capsule id, workspace path, `allow_network` / `allow_fs_write` / `max_vcpus` / `max_mem_mib` capability clamps, env map), `load()` / `start()` / `unload()` — a drop-in remote engine for `astrid-runtime`
- **Hardware KVM isolation + superpowers:** Merkle CoW `checkpoint()` & `fork_from_checkpoint()`, `$0/hr` `sleep()` & `wake()`, idempotent `destroy_vm()` (404 OK), plus `mcp_server_toml_snippet()` for wiring `astrid-mcp` to `https://chronovm.com/mcp` over Streamable HTTP

## Usage

```rust
use astrid_chronovm_engine::{CapsuleContext, ChronoVMCapsuleEngine, ExecutionEngine};
use std::collections::HashMap;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // CHRONOVM_API_KEY required (or pass a ChronoVMEngineConfig explicitly).
    let mut engine = ChronoVMCapsuleEngine::from_env()?;

    let mut ctx = CapsuleContext::new("my-capsule", "/workspace");
    ctx.capabilities.allow_network = true;
    ctx.capabilities.max_vcpus = 2;
    ctx.capabilities.max_mem_mib = 2048;
    ctx.env.insert("CI".to_string(), "1".to_string());

    // Provision a capability-clamped KVM microVM, probe readiness, run.
    engine.load(&ctx).await?;
    engine.start().await?;

    let mut env = HashMap::new();
    env.insert("LANG".to_string(), "C.UTF-8".to_string());
    let out = engine.exec("cargo test", &env).await?;
    println!("exit={} stdout={}", out.exit_code, out.stdout.trim());

    // ChronoVM superpowers:
    let ckpt = engine.checkpoint().await?;                  // Merkle CoW snapshot
    let forked = engine.fork_from_checkpoint(&ckpt).await?; // CoW clone
    let forked_out = engine.exec_in_vm(&forked, "echo hi", &HashMap::new()).await?;
    engine.sleep().await?;                                  // $0/hr idle
    engine.wake().await?;                                   // resume
    engine.unload().await?;                                 // 404-safe teardown
    engine.destroy_vm(&forked).await?;
    let _ = forked_out;

    // Generate the Astrid TOML snippet for astrid-mcp:
    println!("{}", ChronoVMCapsuleEngine::mcp_server_toml_snippet(None));
    Ok(())
}
```

## `astrid-mcp` connection snippet

`ChronoVMCapsuleEngine::mcp_server_toml_snippet(None)` emits the exact TOML
for connecting `astrid-mcp` to the ChronoVM Streamable-HTTP MCP endpoint:

```toml
[[mcp.servers]]
name = "chronovm"
transport = "streamable-http"
url = "https://chronovm.com/mcp"
```

## Environment variables

| Variable | Purpose | Default |
| --- | --- | --- |
| `CHRONOVM_API_KEY` | Bearer API key (required) | — |
| `CHRONOVM_BASE_URL` | ChronoVM Edge REST base URL | `https://chronovm.com/edge/v1` |
| `CHRONOVM_TEMPLATE` | Sandbox template | `coding-agent` |

## ChronoVM Edge wire protocol

- `POST /sandboxes` — create (`{"template","vcpus","mem_mib"}`, capability-clamped; fork passes the checkpoint id as `template`). Resolves `vm_id` / `id` / `daemon.vm_id`.
- `POST /sandboxes/{id}/exec` — field **`command`** (never `cmd`); wrapped with sorted POSIX `export KEY='val';` prefix (keys validated against `[A-Za-z_][A-Za-z0-9_]*`) and `__AST_EXIT__` sentinel. Live Edge nests results inside `daemon` (`daemon.stdout` -> `daemon.clean_stdout` -> top-level `stdout`, same for `stderr`); both `__AST_EXIT__` and `__CMD_DONE__` markers are stripped with `__AST_EXIT__` taking precedence.
- `POST /sandboxes/{id}/checkpoint` — SINGULAR path, body `{}`; reads `daemon.ckpt_id` / `checkpoint_id` / `ckpt_id` / `id`.
- `POST /sandboxes/{id}/sleep` · `/wake` — body `{}`.
- `DELETE /sandboxes/{id}` — 404 is idempotent OK.

## Tests

`cargo test` runs 35 offline tests over a local `TcpListener` mock HTTP server
(no live API, no external deps), including the exact live nested
`{"ok":true,"daemon":{"stdout":"hello\n__AST_EXIT__:7\n__CMD_DONE__:0\n",...}}`
deserialization shape.