# agent-desktop-chronovm-backend

Pure-Rust ChronoVM backend for
[vercel-labs/agent-desktop](https://github.com/vercel-labs/agent-desktop) (`★29,826`),
implementing the remote Linux desktop **action & screenshot/snapshot** surface
on top of **ChronoVM** bare-metal AMD Zen 5 / Linux 6.12 KVM `desktop-agent`
microVMs (pre-warmed Chromium/X11 desktop, 25 ms Merkle CoW checkpoints &
forks, `$0/hr` sleep/wake).

This is the 25th pure-Rust crate in the ChronoVM adapter ecosystem
(Adapter #75).

> [!IMPORTANT]
> ## Hosted Service Notice
>
> This backend talks to the **hosted ChronoVM Edge REST service** at
> `https://chronovm.com`. A free Starter tier (no credit card) is available
> at <https://chronovm.com/studio?tab=billing>.
>
> Self-hosted Edge is also supported: set `CHRONOVM_BASE_URL` to your own
> Edge endpoint. The wire contract is identical.

## Quick start

```rust
use agent_desktop_chronovm_backend::{
    ChronoVmConfig, ChronoVmDesktopBackend, DesktopAction,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = ChronoVmConfig::new("https://chronovm.com", std::env::var("CHRONOVM_API_KEY")?);
    let backend = ChronoVmDesktopBackend::new(cfg)?;

    // Boot a desktop-agent KVM microVM.
    let sandbox_id = backend.create_desktop().await?;

    // Open a URL in Chromium.
    let result = backend
        .perform(&sandbox_id, &DesktopAction::OpenUrl("https://chronovm.com".to_string()))
        .await?;
    println!("exit: {}", result.exit_code);

    // Capture a screenshot.
    backend
        .perform(&sandbox_id, &DesktopAction::CaptureScreen("/tmp/screenshot.png".to_string()))
        .await?;

    backend.destroy(&sandbox_id).await?;
    Ok(())
}
```

## Desktop actions

The `DesktopAction` enum mirrors `vercel-labs/agent-desktop`'s core surface:

| Action              | Description                                |
|---------------------|---------------------------------------------|
| `OpenUrl(String)`   | Open a URL in the default browser           |
| `LaunchApp { ... }` | Launch a program with arguments             |
| `RunCommand { ... }`| Run a shell command with optional cwd       |
| `CaptureScreen { ... }` | Capture a screenshot to file           |
| `ReadFile(String)`  | Read a file from the desktop VM             |
| `WriteFile { ... }` | Write a file to the desktop VM              |

Every argument, URL, path, and command is safely shell-quoted before reaching
the microVM.

## ChronoVM Edge REST

| Method | Path                                       | Body                                          |
|--------|--------------------------------------------|------------------------------------------------|
| POST   | `/edge/v1/sandboxes`                       | `{"template","vcpus","mem_mib"}`              |
| POST   | `/edge/v1/sandboxes/{id}/exec`             | `{"command": "..."}`                          |
| POST   | `/edge/v1/sandboxes/{id}/checkpoint`       | `{}` (SINGULAR path)                          |
| POST   | `/edge/v1/sandboxes/{id}/sleep`            | `{}`                                          |
| POST   | `/edge/v1/sandboxes/{id}/wake`             | `{}`                                          |
| DELETE | `/edge/v1/sandboxes/{id}`                  | — (404 is idempotent OK)                      |

## Wire conventions

- **Sandbox ID resolution**: top-level `vm_id` → `sandbox_id` → `id` →
  `daemon.vm_id` → `daemon.sandbox_id`. The live Edge puts the public id at
  top-level `vm_id`; `daemon.vm_id` is internally tenant-prefixed.
- **Exec framing**: commands are wrapped with the `__AD_CVM_EXIT__:<code>`
  sentinel footer. Both the adapter sentinel and ChronoVM's guest daemon
  `__CMD_DONE__:<code>` marker are stripped from clean stdout. Precedence:
  `__AD_CVM_EXIT__` > `__CMD_DONE__` > daemon `exit_code` > 0.
- **Stdout preference**: `daemon.clean_stdout` → `daemon.stdout` → top-level
  `stdout`.
- **File transfer**: base64 round-trip on the wire (lossless for tabs, NULs
  and non-ASCII bytes); writes create parent dirs with `mkdir -p`.
- **Purity**: zero OpenSSL (`rustls-tls`), zero `unsafe`
  (`#![forbid(unsafe_code)]`).

## Testing

```bash
# Unit + integration tests (mock HTTP server, no network):
cargo test

# Live E2E (requires CHRONOVM_API_KEY):
CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored
```

## License

Apache-2.0