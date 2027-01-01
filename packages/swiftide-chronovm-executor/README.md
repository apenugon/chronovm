# `swiftide-chronovm-executor`

Pure-Rust [`swiftide`](https://github.com/bosun-ai/swiftide) `ToolExecutor` adapter backed by **[ChronoVM](https://chronovm.com)** bare-metal AMD EPYC Zen 5 Linux 6.12 KVM microVMs.

- **Pure Rust, zero OpenSSL, zero `unsafe`** (`reqwest` with `rustls-tls`, `tokio`, `serde`, `thiserror`)
- **Byte-exact `stdout`, `stderr`, and exit codes** via nonce-framed base64 transport
- **Instant Merkle copy-on-write `checkpoint()` & `fork()`** for parallel Best-of-N agent rollouts
- **`$0/hr` idle `sleep()` & `wake()`** with reference-counted Drop-safe cleanup

## Quickstart

Get a free API key ($5 starter credit) via 1-click GitHub OAuth at **[chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register)** or mint a zero-browser agent trial key:

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"swiftide-agent"}'
```

```rust
use swiftide_chronovm_executor::{ChronoVMExecutor, ChronoVmConfig, Command, ToolExecutor};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = ChronoVmConfig::from_env()?;
    let mut exec = ChronoVMExecutor::create(cfg).await?;

    exec.exec_cmd(&Command::write_file("/workspace/hello.txt", "hello from Zen 5 KVM\n")).await?;
    let out = exec.exec_cmd(&Command::read_file("/workspace/hello.txt")).await?;
    println!("{}", out);

    // Merkle CoW checkpoint + parallel branch fork
    let ckpt = exec.checkpoint(Some("ready")).await?;
    let mut branch = exec.fork(&ckpt).await?;
    let branch_out = branch.exec_cmd(&Command::shell("cat /workspace/hello.txt")).await?;
    println!("branch: {}", branch_out);

    // $0/hr idle sleep & wake
    exec.sleep().await?;
    exec.wake().await?;

    branch.stop().await?;
    exec.stop().await?;
    Ok(())
}
```

## Verification

```bash
cargo clippy --all-targets -- -D warnings
cargo test
```
