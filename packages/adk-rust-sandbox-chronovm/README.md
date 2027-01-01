# `adk-rust-sandbox-chronovm`

Pure-Rust [`zavora-ai/adk-rust`](https://github.com/zavora-ai/adk-rust) (`adk-sandbox`) `SandboxBackend` adapter backed by **[ChronoVM](https://chronovm.com)** bare-metal AMD EPYC Zen 5 Linux 6.12 KVM microVMs.

- **Pure Rust, zero OpenSSL, zero `unsafe`** (`reqwest` + `rustls-tls`, `tokio`, `async-trait`, `serde`, `thiserror`)
- **Matches `adk-sandbox` idioms:** `SandboxBackend`, `BackendCapabilities`, `EnforcedLimits`, `ExecRequest`, `ExecResult`, `Language` (`Command`, `Python`, `JavaScript`, `Rust`), `SandboxError`
- **Persistent or Ephemeral VM modes** (`VmMode::Persistent` reuses a single KVM microVM across `execute(&self, ...)` calls; `VmMode::Ephemeral` creates & destroys per call)
- **Merkle CoW `checkpoint()` & `fork()`** plus **`$0/hr` idle `sleep()` & `wake()`**

## Quickstart

Get a free API key ($5 starter credit) via 1-click GitHub OAuth at **[chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register)** or mint a zero-browser agent trial key:

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"adk-rust-agent"}'
```

```rust
use adk_rust_sandbox_chronovm::{
    ChronoVMSandboxBackend, ExecRequest, Language, SandboxBackend,
};
use std::collections::HashMap;
use std::time::Duration;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut backend = ChronoVMSandboxBackend::from_env()?;

    let res = backend
        .execute(ExecRequest {
            language: Language::Python,
            code: "print('hello from Zen 5 KVM')".to_string(),
            stdin: None,
            timeout: Duration::from_secs(30),
            memory_limit_mb: None,
            env: HashMap::new(),
        })
        .await?;
    println!("exit={} stdout={}", res.exit_code, res.stdout.trim());

    // Instant Merkle CoW checkpoint + branch fork
    let ckpt = backend.checkpoint(Some("ready")).await?;
    let mut branch = backend.fork(&ckpt).await?;
    branch.destroy().await?;
    backend.destroy().await?;
    Ok(())
}
```

## Verification

```bash
cargo clippy --all-targets -- -D warnings
cargo test
```
