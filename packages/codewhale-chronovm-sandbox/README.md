# `codewhale-chronovm-sandbox`

Pure-Rust remote KVM microVM sandbox backend crate for **[`codewhale-hq/Codewhale`](https://github.com/codewhale-hq/Codewhale)** (`crates/sandbox/src/backend.rs`) backed by **[ChronoVM](https://chronovm.com)** bare-metal AMD EPYC Zen 5 Linux 6.12 KVM microVMs.

- **Pure Rust, zero OpenSSL, zero `unsafe`** (`reqwest` + `rustls-tls`, `tokio`, `async-trait`, `serde`, `thiserror`)
- **Mirrors Codewhale's `SandboxBackend` trait** — `SandboxOutput`, `SandboxKind` (with `SandboxKind::parse`), and `kind()` / `exec()` — a drop-in companion to `crates/sandbox/src/opensandbox.rs`
- **Hardware KVM isolation + superpowers:** Merkle CoW `checkpoint()` & `fork_from_checkpoint()`, persistent VM reuse (`tokio::sync::RwLock`), ephemeral auto-destroy per `exec()`, `$0/hr` `sleep()` & `wake()`, idempotent `destroy()` (404 OK)

## Drop-in usage

Alongside `crates/sandbox/src/opensandbox.rs` in `codewhale-hq/Codewhale`, wire the ChronoVM backend wherever a `SandboxBackend` is selected:

```rust
use codewhale_chronovm_sandbox::{
    ChronoVMBackend, SandboxBackend, SandboxKind, SessionMode,
};
use std::collections::HashMap;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Drop-in: same trait Codewhale's opensandbox backend implements.
    let backend = ChronoVMBackend::from_env()?; // CHRONOVM_API_KEY required
    assert_eq!(backend.kind(), SandboxKind::ChronoVM);

    let mut env = HashMap::new();
    env.insert("CI".to_string(), "1".to_string());
    let out = backend.exec("cargo test", &env).await?;
    println!("exit={} stdout={}", out.exit_code, out.stdout.trim());

    // ChronoVM superpowers (persistent mode):
    let ckpt = backend.checkpoint().await?;          // Merkle CoW snapshot
    let forked = backend.fork_from_checkpoint(&ckpt).await?; // CoW clone
    backend.sleep().await?;                           // $0/hr idle
    backend.wake().await?;                            // resume
    backend.destroy().await?;                         // 404-safe teardown
    let _ = forked;
    Ok(())
}
```

Session modes:

```rust
use codewhale_chronovm_sandbox::{ChronoVMBackend, ChronoVMConfig, SessionMode};

// Persistent (default): one lazily provisioned microVM reused across exec() calls.
let persistent = ChronoVMBackend::new(ChronoVMConfig::new(
    "https://chronovm.com/edge/v1",
    std::env::var("CHRONOVM_API_KEY")?,
))?;

// Ephemeral: fresh microVM per exec(), destroyed automatically after.
let ephemeral = ChronoVMBackend::with_mode(
    ChronoVMConfig::from_env()?,
    SessionMode::Ephemeral,
)?;
```

## Environment variables

| Variable | Purpose | Default |
|---|---|---|
| `CHRONOVM_API_KEY` | Bearer API key (required) | — |
| `CHRONOVM_BASE_URL` | Edge REST base URL | `https://chronovm.com/edge/v1` |
| `CHRONOVM_TEMPLATE` | Sandbox template | `coding-agent` |

## Wire contract

- `POST /sandboxes` — create (`{"template","vcpus","mem_mib"}`; fork passes the checkpoint id as `template`)
- `POST /sandboxes/{id}/exec` — run (`{"command": "..."}`, env rendered as sorted, injection-safe `export KEY='val';` prefixes; `__CW_EXIT__` sentinel wins over `__CMD_DONE__` and `daemon.exit_code`)
- `POST /sandboxes/{id}/checkpoint` — Merkle CoW checkpoint (singular path, body `{}`)
- `POST /sandboxes/{id}/sleep` / `.../wake` — `$0/hr` hibernate/resume (body `{}`)
- `DELETE /sandboxes/{id}` — destroy (404 is idempotent success)

## Verification

```bash
cargo test                                  # 25 tests, TcpListener mock harness, no live API
cargo clippy --all-targets -- -D warnings   # clean
```