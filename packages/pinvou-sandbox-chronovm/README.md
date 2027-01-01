# `pinvou-sandbox-chronovm`

Pure-Rust `SandboxBackend` adapter crate for **[`Pinvou/pinvou-agent`](https://github.com/Pinvou/pinvou-agent)** backed by **[ChronoVM](https://chronovm.com)** bare-metal AMD EPYC Zen 5 Linux 6.12 KVM microVMs.

- **Pure Rust, zero OpenSSL, zero `unsafe`** (`reqwest` + `rustls-tls`, `tokio`, `async-trait`, `serde`, `thiserror`)
- **Persistent or Ephemeral KVM microVMs** (`VmMode::Persistent` via interior-mutable `RwLock`, `VmMode::Ephemeral` create/destroy per call)
- **Merkle CoW `checkpoint()` & `fork()`**, **`$0/hr` idle `sleep()` & `wake()`**, and idempotent `destroy()` (`404` OK)

## Quickstart

```rust
use pinvou_sandbox_chronovm::{ChronoVMSandboxBackend, Language, SandboxBackend, SandboxRequest};
use std::collections::HashMap;
use std::time::Duration;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut backend = ChronoVMSandboxBackend::from_env()?;
    let res = backend.execute(SandboxRequest {
        language: Language::Command,
        code: "echo hello from Zen 5 KVM".to_string(),
        stdin: None,
        timeout: Duration::from_secs(30),
        memory_limit_mb: None,
        env: HashMap::new(),
    }).await?;
    println!("exit={} stdout={}", res.exit_code, res.stdout.trim());
    backend.destroy().await?;
    Ok(())
}
```
