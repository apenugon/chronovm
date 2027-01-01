# `codex-chronovm-exec-provider`

Pure-Rust remote Linux 6.12 KVM microVM `EnvironmentProvider` & execution backend adapter (Adapter #67, Pure-Rust Crate #18) for **[openai/codex](https://github.com/openai/codex)** (`codex-rs/exec-server/src/environment_provider.rs`), backed by **[ChronoVM](https://chronovm.com)** bare-metal AMD Zen 5 KVM microVMs.

- **Pure Rust, zero OpenSSL, zero `unsafe`** (`#![forbid(unsafe_code)]`, `reqwest` + `rustls-tls`, `tokio`, `serde`, `thiserror`)
- **Mirrors Codex's `EnvironmentProvider` trait** — `EnvironmentProviderSnapshot { environments, default_env, include_local }`, `EnvironmentProviderEntry { id, base_url, template, vcpus, mem_mib }`, `EnvironmentProviderFuture<'a>` boxed Send future — a drop-in remote provider for `codex-rs/exec-server`
- **Hardware KVM isolation + superpowers:** Merkle CoW `checkpoint()` & `fork_from_checkpoint()` for parallel Codex thread branches, `$0/hr` `sleep()` & `wake()`, idempotent `destroy()` / `destroy_vm()` (404 OK)
- **`codex_mcp_toml_snippet()`** emits the exact `~/.codex/config.toml` snippet for connecting Codex to the ChronoVM MCP endpoint

## Usage

```rust
use codex_chronovm_exec_provider::{
    ChronoVMEnvironmentProvider, EnvironmentProvider,
};
use std::collections::HashMap;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // CHRONOVM_API_KEY required (or pass a ChronoVMExecConfig explicitly).
    let provider = ChronoVMEnvironmentProvider::from_env()?;

    // Advertise ChronoVM microVM environments to Codex.
    let snapshot = provider.snapshot().await?;
    for env in &snapshot.environments {
        println!("{} (template={})", env.id, env.template);
    }

    // Hand out a client bound to the same Edge config and run Codex exec
    // sessions inside dedicated KVM microVMs.
    let client = provider.connect_client()?;
    let out = client.exec("cargo test", &HashMap::new()).await?;
    println!("exit={} stdout={}", out.exit_code, out.stdout.trim());

    // ChronoVM superpowers:
    let ckpt = client.checkpoint().await?;                   // Merkle CoW snapshot
    let branch = client.fork_from_checkpoint(&ckpt).await?;  // parallel branch!
    let branch_out = client.exec_in_vm(&branch, "echo hi", &HashMap::new()).await?;
    client.sleep().await?;                                   // $0/hr idle
    client.wake().await?;                                    // resume
    client.destroy_vm(&branch).await?;                       // 404-safe teardown
    client.destroy().await?;
    let _ = branch_out;

    // Generate the ~/.codex/config.toml snippet:
    print!("{}", codex_chronovm_exec_provider::ChronoVMExecClient::codex_mcp_toml_snippet(None));
    Ok(())
}
```

## Codex MCP connection snippet

`ChronoVMExecClient::codex_mcp_toml_snippet(None)` emits the exact TOML for
`~/.codex/config.toml`:

```toml
[mcp_servers.chronovm]
url = "https://chronovm.com/mcp"
bearer_token_env_var = "CHRONOVM_API_KEY"
```

## Environment

| Variable | Purpose | Default |
| --- | --- | --- |
| `CHRONOVM_API_KEY` | Bearer API key (required) | — |
| `CHRONOVM_BASE_URL` | ChronoVM Edge REST base URL | `https://chronovm.com/edge/v1` |
| `CHRONOVM_TEMPLATE` | Default sandbox template | `coding-agent` |

## Wire contract (LIVE-VERIFIED)

- `POST /sandboxes` `{"template","vcpus","mem_mib"}` → reads `vm_id` / `id` / `daemon.vm_id`
- `POST /sandboxes/{id}/exec` `{"command": ...}` (MUST be `command`!) wrapped with the `__CDX_EXIT__` sentinel; strip both `__CDX_EXIT__` and `__CMD_DONE__`, `__CDX_EXIT__` wins over `daemon.exit_code`
- `POST /sandboxes/{id}/checkpoint` (SINGULAR) `{}` → reads `daemon.ckpt_id` / `checkpoint_id` / `ckpt_id` / `id`
- Fork = `POST /sandboxes` with the checkpoint id as `template`
- `POST /sandboxes/{id}/sleep` / `/wake` `{}`; `DELETE /sandboxes/{id}` (404 = idempotent OK)