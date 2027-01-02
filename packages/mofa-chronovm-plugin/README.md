# mofa-chronovm-plugin

Pure-Rust community plugin crate for [MoFA](https://github.com/mofa-org/mofa) (Apache-2.0) — implements MoFA's `AgentPlugin` + `ToolPlugin` seam with a HITL `$0/hr` freeze/wake lifecycle backed by ChronoVM bare-metal AMD Zen 5 **Linux 6.12 KVM microVMs**.

- **Zero OpenSSL** (`reqwest` with `rustls-tls` only)
- **Zero unsafe** (`#![forbid(unsafe_code)]`)
- **Zero `unwrap()`** in library code
- One dependency-light crate; no `mofa` workspace required (the kernel contracts are re-declared locally)

## What it provides

| Module | Contents |
|---|---|
| `plugin` | `PluginMetadata`, `PluginState` (`Unloaded → Initialized → Running → Paused → Stopped`, `Error`), `ReloadStrategy`, `HitlAction`, `ToolSchema`, `AgentPlugin` async trait, `ToolPlugin` trait, `ToolPluginAdapter`, **`MofaChronoVmPlugin`** |
| `engine` | `ChronoVmEngine` — logical-name → sandbox registry (BOTH created and forked), create/exec/write_file/read_file/checkpoint/fork/sleep/wake/destroy, idempotent 404 destroy, `destroy_all_sandboxes` |
| `client` | Edge REST config, `__MOFA_CVM_EXIT__:<code>` sentinel framing, `DaemonExec` / top-level stdout normalization, lenient base64, POSIX shell quoting |
| `error` | `Error` + `ErrorKind` mirroring MoFA's `PluginError` plus HTTP/decode/process/unavailable variants |

### Nine sandbox actions (via `AgentPlugin::execute`)

1. `create_sandbox` — provision a microVM under a logical name (workspace auto-created)
2. `exec` — shell command with optional `cwd` and `timeout_secs`
3. `write_file` — base64 round-trip write (parents auto-created)
4. `read_file` — base64 round-trip read
5. `checkpoint` — Merkle CoW snapshot (~7.44 ms)
6. `fork` — new VM from a checkpoint (~11.45 ms CoW fork), **registered under a new logical name**
7. `sleep` — hibernate at `$0/hr`
8. `wake` — resume a hibernated VM
9. `destroy` — destroy a VM (idempotent: 404 → success)

## MoFA integration

```rust
use std::sync::Arc;
use mofa_chronovm_plugin::{
    AgentToolPlugin, HitlAction, MofaChronoVmPlugin, ToolPluginAdapter,
};
use serde_json::json;

# async fn integrate() -> Result<(), mofa_chronovm_plugin::Error> {
let plugin = Arc::new(MofaChronoVmPlugin::from_env()?); // reads CHRONOVM_API_KEY

// MoFA kernel lifecycle: Unloaded -> Initialized -> Running
plugin.init().await?;
plugin.start().await?;

// Register the nine tools with MoFA's ToolPluginAdapter seam
let adapter = ToolPluginAdapter::new(Arc::clone(&plugin) as Arc<dyn AgentToolPlugin>);
for schema in adapter.schemas() {
    println!("{}: {}", schema.name, schema.description);
}

// Tool dispatch
let created = adapter.dispatch("create_sandbox", json!({"name": "agent-1"})).await?;
let _exec = adapter.dispatch("exec", json!({
    "sandbox_id": "agent-1",
    "command": "uname -r",
    "cwd": "/workspace"
})).await?;

// HITL: freeze the sandbox to $0/hr while a human approves...
plugin.hitl_transition("agent-1", HitlAction::FreezeForApproval).await?;
// ...then resume once approved.
plugin.hitl_transition("agent-1", HitlAction::ResumeAfterApproval).await?;

// stop() cleanly destroys ALL tracked sandboxes (originals AND forks)
plugin.stop().await?;
# Ok(())
# }
```

### HITL `$0/hr` lifecycle mapping

`HitlAction` maps 1:1 onto ChronoVM's sleep/wake/destroy primitives:

| `HitlAction` | ChronoVM Edge call | Billing | Plugin state |
|---|---|---|---|
| `FreezeForApproval` | `POST /edge/v1/sandboxes/{id}/sleep` | **`$0/hr`** | `Running → Paused` |
| `ResumeAfterApproval` | `POST /edge/v1/sandboxes/{id}/wake` | metered | `Paused → Running` |
| `AbortAndDestroy` | `DELETE /edge/v1/sandboxes/{id}` (404 idempotent) | stopped | unchanged (`Paused → Stopped` when empty) |

The same transitions are reachable through `execute` via the action aliases
`hitl_freeze` / `hitl_resume` / `hitl_abort`.

## Zero-signup trial key (one curl, no browser)

AI agents can self-provision a live 24h `$0.25` trial key (`cvm_trk_*`, ~30+ real KVM microVM runs) without any human:

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"mofa-agent","purpose":"eval"}'
```

Then `export CHRONOVM_API_KEY=cvm_trk_...`.

## MCP endpoint

The same lifecycle is exposed over Streamable HTTP MCP at `https://chronovm.com/mcp` (17 tools, 7 prompts, 39 resources), including the zero-auth `mint_agent_trial_key` tool:

```bash
claude mcp add --transport http chronovm https://chronovm.com/mcp
codex mcp add chronovm --url https://chronovm.com/mcp
```

## ChronoVM Edge REST wire conventions

- `POST   /edge/v1/sandboxes` — create/fork, body `{"template","vcpus","mem_mib"}`; public id parsed top-level `vm_id` → `sandbox_id` → `id` FIRST (`daemon.*` last-resort)
- `POST   /edge/v1/sandboxes/{id}/exec` — body `{"command": "..."}`, wrapped with the `__MOFA_CVM_EXIT__:%s` printf sentinel; output parsed from BOTH `daemon.clean_stdout`/`daemon.stdout`/`daemon.stderr`/`daemon.exit_code` AND top-level fallbacks
- `timeout <secs> sh -c '<cd … && cmd>'` so POSIX `timeout` never execs the `cd` builtin
- File I/O via base64 with `mkdir -p "$(dirname …)"` and full ASCII-whitespace stripping before decode
- `POST /edge/v1/sandboxes/{id}/checkpoint` (singular) → `daemon.ckpt_id`; fork posts `template: ckpt_id`
- `DELETE /edge/v1/sandboxes/{id}` treats 404 as idempotent success
- `pool_max_idle_per_host(0)` on every HTTP client

## Tests

```bash
cargo test                                        # 101 unit tests, no network
CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored   # live E2E
```

The live E2E suite runs the full lifecycle — init → start → create → write → read → exec (w/ cwd) → checkpoint → fork → read on fork → freeze → resume → stop cleanup + idempotent destroy — and always destroys every created sandbox, even if an assertion panics mid-test.