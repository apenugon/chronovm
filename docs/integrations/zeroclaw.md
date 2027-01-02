# ZeroClaw (`zeroclaw-labs/zeroclaw`) + ChronoVM Pure-Rust KVM MicroVMs


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_zeroclaw) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_zeroclaw) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_zeroclaw) · [Cost Calculator](https://chronovm.com/?view=calculator)

Run [ZeroClaw (`zeroclaw-labs/zeroclaw`)](https://github.com/zeroclaw-labs/zeroclaw) `CodingCliExecutor` commands inside hardware-isolated **bare-metal AMD Zen 5 Linux 6.12 KVM microVMs** (`113 ms` create, `25 ms` checkpoint, `67 ms` live fork, `$0/hr` auto-sleep) using the pure-Rust, zero-OpenSSL (`reqwest` + `rustls-tls`) crate [packages/zeroclaw-chronovm](https://github.com/apenugon/chronovm/tree/main/packages/zeroclaw-chronovm).

## Quick Start

1. Claim a free Starter API key (**$5 credit (~330 active VM hours), no card required**, `$0/hr` auto-sleep) at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=zeroclaw).
2. Add `zeroclaw-chronovm` to your Rust workspace and execute commands inside an isolated KVM microVM:

```rust
use std::path::PathBuf;
use zeroclaw_chronovm::{ChronoVmCodingCliExecutor, ChronoVmConfig, CodingCliCommand};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = ChronoVmConfig::from_env()?;
    let exec = ChronoVmCodingCliExecutor::create(cfg).await?;

    let mut cmd = CodingCliCommand::new("sh", PathBuf::from("/workspace"), 30);
    cmd.arg("-c").arg("uname -sr && nproc");
    let out = exec.output(&cmd).await?;
    println!("rc={} stdout={}", out.exit_code, String::from_utf8_lossy(&out.stdout));

    let ckpt = exec.checkpoint(Some("base")).await?;
    let branch = exec.fork(&ckpt).await?;
    branch.delete().await?;
    exec.delete().await?;
    Ok(())
}
```

## Capabilities & Live E2E Proof

- **Byte-exact `stdout`, `stderr`, and exit status** via nonce-framed base64 transport (`rc`, `stdout`, `stderr` separated faithfully).
- **Strict environment allowlist & POSIX shell quoting** + wall-clock `timeout_secs` enforcement.
- **Measured live E2E against `https://chronovm.com`:** `113 ms` create, `25 ms` Merkle CoW checkpoint, `67 ms` live fork, `cargo clippy --all-targets -- -D warnings` (0 warnings) & `4/4` unit/mock tests PASS.

## Links

- **Pure-Rust crate source:** [packages/zeroclaw-chronovm](https://github.com/apenugon/chronovm/tree/main/packages/zeroclaw-chronovm)
- **ZeroClaw Feature Proposal:** [zeroclaw-labs/zeroclaw#13942](https://github.com/zeroclaw-labs/zeroclaw/issues/13942)
- **Free Starter ($5 credit, no card):** [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=zeroclaw)
- **Remote MCP Docs:** [chronovm.com/docs/mcp](https://chronovm.com/docs/mcp)
