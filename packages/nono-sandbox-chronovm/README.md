# `nono-sandbox-chronovm`

Pure-Rust remote KVM microVM sandbox backend crate for **[`nolabs-ai/nono`](https://github.com/nolabs-ai/nono)** backed by **[ChronoVM](https://chronovm.com)** bare-metal AMD EPYC Zen 5 Linux 6.12 KVM microVMs.

- **Pure Rust, zero OpenSSL, zero `unsafe`** (`reqwest` + `rustls-tls`, `tokio`, `async-trait`, `serde`, `thiserror`)
- **Mirrors `nono` capability & policy idioms:** `AccessMode`, `NetworkMode`, `CapabilitySet`, `FsCapability`, `PolicyGate` (zero-VM-cost pre-exec denial), and `SandboxBackend`
- **Hardware KVM isolation + fast CoW branching:** Merkle CoW `checkpoint()` & `fork()`, persistent VM reuse via `RwLock`, `$0/hr` `sleep()` & `wake()`, idempotent `destroy()` (`404` OK)

## Quickstart

```rust
use nono_sandbox_chronovm::{
    AccessMode, CapabilitySet, ChronoVMNonoBackend, SandboxBackend, SandboxRequest,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let caps = CapabilitySet::new()
        .allow_path("/workspace", AccessMode::ReadWrite, true)
        .block_network();
    let mut backend = ChronoVMNonoBackend::from_env()?.with_capabilities(caps);
    let res = backend.execute(SandboxRequest::new("echo hello from Zen 5 KVM")).await?;
    println!("exit={} stdout={}", res.exit_code, res.stdout.trim());
    backend.destroy().await?;
    Ok(())
}
```
