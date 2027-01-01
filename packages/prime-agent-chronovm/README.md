# `prime-agent-chronovm`

Pure-Rust `AgentTool` + `SandboxBackend` adapter crate for **[`PrimeIntellect-ai/prime-agent`](https://github.com/PrimeIntellect-ai/prime-agent)** backed by **[ChronoVM](https://chronovm.com)** bare-metal AMD EPYC Zen 5 Linux 6.12 KVM microVMs.

- **Pure Rust, zero OpenSSL, zero `unsafe`** (`reqwest` + `rustls-tls`, `tokio`, `async-trait`, `serde`, `thiserror`)
- **Mirrors `pa-agent` idioms:** `AgentTool` (`Arc<Self>` receiver, `ToolExecutionMode::Sequential`/`Parallel`, `AgentToolResult`), `ChronoVMExecTool`, `ChronoVMCheckpointForkTool`, and `ChronoVMSandboxBackend`
- **Built for RLM parallel rollouts:** sub-35 ms Merkle CoW `checkpoint()` & `fork()`, persistent VM reuse via `RwLock`, `$0/hr` `sleep()` & `wake()`, idempotent `destroy()` (`404` OK)

## Quickstart

```rust
use prime_agent_chronovm::{ChronoVMSandboxBackend, SandboxBackend, SandboxRequest};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut backend = ChronoVMSandboxBackend::from_env()?;
    let res = backend.execute(SandboxRequest::new("echo hello from Zen 5 KVM")).await?;
    println!("exit={} stdout={}", res.exit_code, res.stdout.trim());

    let ckpt = backend.checkpoint(Some("rollout-base")).await?;
    let mut branch = backend.fork(&ckpt).await?;
    branch.destroy().await?;
    backend.destroy().await?;
    Ok(())
}
```
