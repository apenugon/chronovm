# `autoagents-chronovm-tool`

Pure-Rust [`liquidos-ai/AutoAgents`](https://github.com/liquidos-ai/AutoAgents) (`ToolT` + `ToolRuntime`) adapter crate backed by **[ChronoVM](https://chronovm.com)** bare-metal AMD EPYC Zen 5 Linux 6.12 KVM microVMs.

- **Pure Rust, zero OpenSSL, zero `unsafe`** (`reqwest` + `rustls-tls`, `tokio`, `async-trait`, `serde`, `thiserror`)
- **Three drop-in AutoAgents tools:**
  - `ChronoVMExecTool` (`chronovm_exec`) — shell commands with exact exit-code extraction
  - `ChronoVMRunCodeTool` (`chronovm_run_code`) — Python, JavaScript/TypeScript, and Rust execution
  - `ChronoVMCheckpointForkTool` (`chronovm_checkpoint_fork`) — Merkle CoW checkpoints and branch forks
- **Persistent VM reuse** via interior-mutable `RwLock`, plus `$0/hr` `sleep()`/`wake()` and idempotent `destroy()` (`404` OK)

## Quickstart

Get a free API key ($5 starter credit) via 1-click GitHub OAuth at **[chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register)** or mint a zero-browser agent trial key:

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"autoagents-worker"}'
```

```rust
use autoagents_chronovm_tool::{ChronoVMRunCodeTool, ToolRuntime};
use serde_json::json;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let tool = ChronoVMRunCodeTool::from_env()?;
    let res = tool.execute(json!({
        "language": "python",
        "code": "print('hello from Zen 5 KVM')"
    })).await?;
    println!("{res}");
    tool.client().destroy().await?;
    Ok(())
}
```

## Verification

```bash
cargo clippy --all-targets -- -D warnings
cargo test
```
