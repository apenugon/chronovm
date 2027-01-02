# smolvm-chronovm-backend

Pure-Rust ChronoVM backend for
[smol-machines/smolvm](https://github.com/smol-machines/smolvm), implementing
the `PodBackend` trait on top of **ChronoVM** bare-metal AMD Zen 5 / Linux 6.12
KVM microVMs with full checkpoint/fork/sleep/wake lifecycle support.

This is the 26th pure-Rust crate in the ChronoVM adapter ecosystem
(Adapter #76).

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
use smolvm_chronovm_backend::{
    ChronoVmConfig, ChronoVmPodBackend, PodBackend, ProcessSpec, Stdio,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = ChronoVmConfig::new("https://chronovm.com", std::env::var("CHRONOVM_API_KEY")?);
    let backend = ChronoVmPodBackend::new(cfg)?;

    // Create a sandbox.
    let sandbox_id = backend.create_sandbox_raw("base", 2, 2048).await?;

    // Create a container with an OCI exec spec.
    let spec = ProcessSpec {
        bundle: "/tmp/bundle".to_string(),
        rootfs: "/tmp/rootfs".to_string(),
        stdio: Stdio::default(),
        exec_spec: Some(
            serde_json::to_vec(&serde_json::json!({
                "args": ["echo", "hello from smolvm"]
            }))?,
        ),
    };
    backend.create_container("my-pod", spec).await?;
    backend.start("my-pod", None).await?;

    // Exec a command.
    let (stdout, stderr, code) = backend.exec_command(&sandbox_id, "echo test").await?;
    println!("exit: {code}");

    // Cleanup.
    backend.delete("my-pod", None).await?;
    backend.destroy(&sandbox_id).await?;
    Ok(())
}
```

## PodBackend trait

This crate re-declares `smol-machines/smolvm`'s `PodBackend` trait inline
(from `crates/smolvm-shim/src/backend.rs`), so downstream code can depend on
this single crate without pulling in the whole smolvm workspace:

```rust
#[async_trait]
pub trait PodBackend: Send + Sync + 'static {
    async fn create_sandbox(&self, id: &str, bundle: &str, netns: Option<&str>) -> Result<u32, String>;
    async fn create_container(&self, id: &str, spec: ProcessSpec) -> Result<u32, String>;
    async fn start(&self, id: &str, exec_id: Option<&str>) -> Result<u32, String>;
    async fn create_exec(&self, id: &str, exec_id: &str, spec: ProcessSpec) -> Result<(), String>;
    async fn kill(&self, id: &str, exec_id: Option<&str>, signal: u32, all: bool) -> Result<(), String>;
    async fn wait_channel(&self, id: &str, exec_id: Option<&str>) -> Result<ExitWatch, String>;
    async fn resize_pty(&self, id: &str, exec_id: Option<&str>, w: u32, h: u32) -> Result<(), String>;
    async fn close_io(&self, id: &str, exec_id: Option<&str>) -> Result<(), String>;
    async fn delete(&self, id: &str, exec_id: Option<&str>) -> Result<(), String>;
    async fn pids(&self, id: &str) -> Result<Vec<u32>, String>;
    async fn stats(&self, id: &str) -> Result<Option<Vec<u8>>, String>;
}
```

## ChronoVM superpowers

The `ChronoVmPodBackend` struct exposes ChronoVM-specific lifecycle methods
beyond the `PodBackend` trait:

| Method              | Description                                          |
|---------------------|------------------------------------------------------|
| `checkpoint_pod()`  | Take a Merkle CoW checkpoint (7.44 ms)              |
| `fork_pod()`        | Fork a microVM from a checkpoint (11.45 ms CoW fork) |
| `sleep_pod()`       | Hibernate at `$0/hr` idle billing                    |
| `wake_pod()`        | Resume a hibernated sandbox                          |
| `exec_command()`    | Run a shell command and return `(stdout, stderr, code)` |

## ChronoVM Edge REST

| Method | Path                                       | Body                                          |
|--------|--------------------------------------------|-----------------------------------------------|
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
- **Exec framing**: commands are wrapped with the `__SMOLVM_CVM_EXIT__:<code>`
  sentinel footer. Both the adapter sentinel and ChronoVM's guest daemon
  `__CMD_DONE__:<code>` marker are stripped from clean stdout. Precedence:
  `__SMOLVM_CVM_EXIT__` > `__CMD_DONE__` > daemon `exit_code` > 0.
- **Stdout preference**: `daemon.clean_stdout` → `daemon.stdout` → top-level
  `stdout`.
- **OCI exec specs**: when `ProcessSpec::exec_spec` contains valid JSON
  (`{"args": [...], "cwd": "...", "env": [...]}`), it is parsed and rendered
  into a shell-quoted command. Falls back to `/bin/sh -c 'echo default'` when
  absent.
- **Purity**: zero OpenSSL (`rustls-tls`), zero `unsafe`
  (`#![forbid(unsafe_code)]`).

## Testing

```bash
# Unit + integration tests (mock HTTP server, no network):
cargo test

# Live E2E (requires CHRONOVM_API_KEY):
CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored

# Clippy:
cargo clippy --all-targets -- -D warnings
```

## License

Apache-2.0