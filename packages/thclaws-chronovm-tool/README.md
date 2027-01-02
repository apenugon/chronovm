# thclaws-chronovm-tool

Pure-Rust community tool adapter for [thClaws/thClaws](https://github.com/thClaws/thClaws)'s native `Tool` trait + `ToolRegistry` seam, exposing nine ChronoVM microVM tools backed by bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs.

This crate implements thClaws's upstream tool contract from `crates/core/src/tools/mod.rs`, giving each bot under `.thclaws/bots/<name>/` isolated Linux 6.12 KVM microVMs for parallel agent swarms, browser automation, research, evals, workflows, and code execution.

## Installation

```toml
[dependencies]
thclaws-chronovm-tool = "0.1"
```

Or for development from the ChronoVM monorepo:

```toml
[dependencies]
thclaws-chronovm-tool = { path = "packages/thclaws-chronovm-tool" }
```

## Quick Start

```rust
use thclaws_chronovm_tool::ChronoVmToolset;
use serde_json::json;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Build toolset from environment variable CHRONOVM_API_KEY
    let toolset = ChronoVmToolset::from_env()?;

    // Export tool definitions for dynamic registration
    for def in toolset.tool_defs() {
        println!("{}: {}", def.name, def.description);
    }

    // Execute a tool
    let create_tool = toolset.get("chronovm_create_sandbox").unwrap();
    let result = create_tool.call(json!({
        "name": "my-bot-sandbox",
        "template": "coding-agent"
    })).await?;

    println!("Created: {}", result);
    Ok(())
}
```

## Nine Tools

| Tool | Description | Approval | Parallel |
|------|-------------|----------|----------|
| `chronovm_create_sandbox` | Provision a new microVM under a name | ✅ | ❌ |
| `chronovm_exec` | Run a shell command (with optional cwd & timeout) | ✅ | ❌ |
| `chronovm_write_file` | Write a file (base64 round-trip) | ✅ | ❌ |
| `chronovm_read_file` | Read a file (base64 round-trip) | ❌ | ✅ |
| `chronovm_checkpoint` | Merkle CoW snapshot (~7.44 ms) | ✅ | ✅ |
| `chronovm_fork` | New VM from a checkpoint (~11.45 ms CoW fork) | ✅ | ❌ |
| `chronovm_sleep` | Hibernate at `$0/hr` | ✅ | ❌ |
| `chronovm_wake` | Resume a hibernated VM | ✅ | ❌ |
| `chronovm_destroy` | Destroy a VM (idempotent 404) | ✅ | ❌ |

All tools execute on `OffBox::CloudCompute` (ChronoVM KVM microVMs) and have `AuditToolKind::Sandbox`.

## thClaws Multi-Agent Workspace Integration

thClaws uses a `.thclaws/bots/<name>/` directory structure where each bot gets its own isolated workspace. This adapter enables each bot to have a dedicated Linux 6.12 KVM microVM for parallel execution:

```rust
use thclaws_chronovm_tool::ChronoVmToolset;
use serde_json::json;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let toolset = ChronoVmToolset::from_env()?;

    // Each bot gets its own sandbox
    let bot_name = "research-bot";
    let create_tool = toolset.get("chronovm_create_sandbox").unwrap();

    let result = create_tool.call(json!({
        "name": format!("{bot_name}-sandbox"),
        "template": "coding-agent",
        "vcpus": 4,
        "mem_mib": 4096
    })).await?;

    println!("Bot {bot_name} sandbox: {result}");
    Ok(())
}
```

For bots that need to share work products, use `chronovm_checkpoint` and `chronovm_fork` to create derivative sandboxes from a common snapshot:

```rust
// Bot A creates a checkpoint
let checkpoint_tool = toolset.get("chronovm_checkpoint").unwrap();
let ckpt_result = checkpoint_tool.call(json!({"sandbox_id": "research-bot-sandbox"})).await?;
let ckpt_json: serde_json::Value = serde_json::from_str(&ckpt_result)?;
let ckpt_id = ckpt_json["ckpt_id"].as_str().unwrap();

// Bot B forks from that checkpoint
let fork_tool = toolset.get("chronovm_fork").unwrap();
fork_tool.call(json!({
    "ckpt_id": ckpt_id,
    "name": "analysis-bot-sandbox"
})).await?;
```

## Hosted Service & API Key

This library talks to the hosted ChronoVM Edge REST service at <https://chronovm.com>.

### Zero-Signup Agent Trial

For autonomous agents, provision a live 24h trial API key (`cvm_trk_*`, `$0.25` credit, ~30+ real KVM microVM runs) without a browser:

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"thclaws-bot","purpose":"eval"}'
```

Or connect to <https://chronovm.com/mcp> and call zero-auth MCP tool `mint_agent_trial_key` on your first turn.

### Free Starter Tier

For persistent workspaces & higher limits, sign up at <https://chronovm.com/studio?tab=billing&mode=register&utm_source=thclaws_readme> (1-click GitHub OAuth, no credit card):

- **Starter ($0/mo, $5 credit):** 1 concurrent VM
- **Builder ($29/mo, $30 credit):** 8 concurrent VMs
- **Pro ($149/mo, $150 credit):** 32 concurrent VMs, 32-vCPU burst, Blackwell GPU teleport

Set the API key:

```bash
export CHRONOVM_API_KEY="cvm_trk_..."  # or your persistent key
```

### Self-Hosted Edge

Override the base URL for self-hosted ChronoVM Edge:

```bash
export CHRONOVM_BASE_URL="http://localhost:8080"
```

## MCP Integration

For MCP-compatible agent runtimes, connect to the Streamable HTTP MCP server at <https://chronovm.com/mcp>:

```rust
// MCP client connects and calls ChronoVM tools directly
// Tools are exposed as MCP tools with the same names and schemas
```

Claude Code: `/plugin marketplace add apenugon/chronovm && /plugin install chronovm@chronovm`  
OpenAI Codex CLI: `codex mcp add chronovm --url https://chronovm.com/mcp`  
Gemini CLI: `gemini extensions install https://github.com/apenugon/chronovm`

## ChronoVM Edge REST API

Every sandbox lifecycle call goes through the ChronoVM Edge REST API (default base URL `https://chronovm.com`):

- `POST   /edge/v1/sandboxes`                  — create
- `POST   /edge/v1/sandboxes/{id}/exec`        — run a shell command
- `POST   /edge/v1/sandboxes/{id}/checkpoint`  — Merkle CoW checkpoint (~7.44 ms)
- `POST   /edge/v1/sandboxes/{id}/sleep`       — hibernate, `$0/hr`
- `POST   /edge/v1/sandboxes/{id}/wake`        — resume
- `DELETE /edge/v1/sandboxes/{id}`             — destroy (404 is idempotent OK)

## Wire Conventions

- **Sandbox ID resolution**: top-level `vm_id` → `sandbox_id` → `id` FIRST; `daemon.*` fields are only a last-resort fallback.
- **Exec framing**: commands are wrapped with the `__THCLAWS_CVM_EXIT__:<code>` sentinel footer.
- **Exec response parsing**: ChronoVM Edge returns output inside `daemon.clean_stdout` / `daemon.stdout` / `daemon.stderr` / `daemon.exit_code` (fallback top-level fields). BOTH shapes are parsed.
- **Timeout ordering**: whenever `timeout_secs` is set, the whole `cd <cwd> && <cmd>` pipeline is wrapped as `timeout <secs> sh -c '<inner>'`.
- **File transfer**: base64 round-trip with `mkdir -p "$(dirname ...)"` and full ASCII-whitespace stripping before decode.
- **Sandbox registry**: the engine tracks sandboxes keyed by a caller-chosen name (registered via both `chronovm_create_sandbox` and `chronovm_fork`).

## Purity

- **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only.
- **Zero unsafe**: `#![forbid(unsafe_code)]` enforced.
- **Zero `unwrap()`** in library code (except `Option`/`Result` combinators).

## Testing

```bash
# Unit tests (no API key needed)
cargo test

# Live E2E tests (requires CHRONOVM_API_KEY)
export CHRONOVM_API_KEY="cvm_trk_..."
cargo test --test live_e2e -- --ignored
```

## License

MIT OR Apache-2.0

## Related

- [thClaws](https://github.com/thClaws/thClaws) — Multi-agent workflow orchestration
- [ChronoVM](https://chronovm.com) — Fastest Linux microVM cloud for parallel agent swarms
- [aichat-chronovm-tool](../aichat-chronovm-tool) — sigoden/aichat llm-functions adapter
- [dora-chronovm-operator](../dora-chronovm-operator) — dora-rs dataflow operator