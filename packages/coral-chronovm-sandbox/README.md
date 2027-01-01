# `coral-chronovm-sandbox`

Pure-Rust `SubAgentTools` + KVM microVM sandbox adapter crate for **[`withcoral/coral`](https://github.com/withcoral/coral)** backed by **[ChronoVM](https://chronovm.com)** bare-metal AMD EPYC Zen 5 Linux 6.12 KVM microVMs.

- **Pure Rust, zero OpenSSL, zero `unsafe`** (`reqwest` + `rustls-tls`, `tokio`, `async-trait`, `serde`, `thiserror`)
- **Mirrors `coral-run` / `coral-tools` idioms:** `SubAgentTools`, `ToolDeclarationReader`, `AgentArguments`, `CancelAgentArguments`, `AgentResult`, and `ChronoVMSandboxBackend`
- **Isolated sub-agent execution rails:** sub-35 ms Merkle CoW `checkpoint()` & `fork()`, persistent VM reuse via `RwLock`, `$0/hr` `sleep()` & `wake()`, idempotent `destroy()` (`404` OK)

## Quickstart

```rust
use coral_chronovm_sandbox::ChronoVMSandboxBackend;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut backend = ChronoVMSandboxBackend::from_env()?;
    let ckpt = backend.checkpoint(Some("rail-base")).await?;
    let mut sub = backend.fork(&ckpt).await?;
    sub.destroy().await?;
    backend.destroy().await?;
    Ok(())
}
```
