# agentos-chronovm-host

Pure-Rust ChronoVM host for [rivet-dev/agentos](https://github.com/rivet-dev/agentos),
implementing the `HostExecution` contract from
`crates/vm-host-interface/src/lib.rs` on top of **ChronoVM** bare-metal AMD
Zen 5 / Linux 6.12 KVM microVMs with full checkpoint/fork/sleep/wake
lifecycle support.

> [!IMPORTANT]
> ## Hosted Service Notice
>
> This host talks to the **hosted ChronoVM Edge REST service** at
> `https://chronovm.com`. A free Starter tier (no credit card) is available
> at <https://chronovm.com/studio?tab=billing>.
>
> Self-hosted Edge is also supported: set `CHRONOVM_BASE_URL` to your own
> Edge endpoint. The wire contract is identical.

## Quick start

```rust
use agentos_chronovm_host::{
    ChronoVmConfig, ChronoVmHostExecution, CreateJavascriptContextRequest,
    ExecutionEvent, HostExecution, StartExecutionRequest,
    PollExecutionEventRequest,
};
use std::collections::HashMap;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = ChronoVmConfig::new("https://chronovm.com", std::env::var("CHRONOVM_API_KEY")?);
    let host = ChronoVmHostExecution::new(cfg)?;

    // Create a JavaScript context (a fresh microVM sandbox).
    let ctx = host
        .create_javascript_context(CreateJavascriptContextRequest {
            vm_id: "my-agent".to_string(),
            bootstrap_module: None,
        })
        .await?;

    // Start an execution inside it.
    let started = host
        .start_execution(StartExecutionRequest {
            vm_id: "my-agent".to_string(),
            context_id: ctx.context_id.clone(),
            command: vec!["echo".to_string(), "hello from agentos".to_string()],
            env: HashMap::new(),
            cwd: None,
            timeout_secs: Some(60),
        })
        .await?;

    // Drain the event stream.
    loop {
        match host
            .poll_execution_event(PollExecutionEventRequest {
                vm_id: "my-agent".to_string(),
                execution_id: started.execution_id.clone(),
            })
            .await?
        {
            Some(ExecutionEvent::Stdout(s)) => print!("{s}"),
            Some(ExecutionEvent::Exited { exit_code }) => {
                println!("exit: {exit_code}");
                break;
            }
            Some(_) | None => {}
        }
    }

    // Cleanup.
    host.destroy_context(&ctx.context_id).await?;
    Ok(())
}
```

## HostExecution trait

This crate re-declares rivet-dev/agentos's `HostExecution` trait inline
(from `crates/vm-host-interface/src/lib.rs`), adapted to `async` + `&self`
so downstream code can depend on this single crate without pulling in the
whole agentos workspace:

```rust
#[async_trait]
pub trait HostExecution: Send + Sync {
    async fn create_javascript_context(&self, request: CreateJavascriptContextRequest)
        -> Result<GuestContextHandle, ChronoVmError>;
    async fn create_wasm_context(&self, request: CreateWasmContextRequest)
        -> Result<GuestContextHandle, ChronoVmError>;
    async fn start_execution(&self, request: StartExecutionRequest)
        -> Result<StartedExecution, ChronoVmError>;
    async fn write_stdin(&self, request: WriteExecutionStdinRequest)
        -> Result<(), ChronoVmError>;
    async fn close_stdin(&self, request: ExecutionHandleRequest)
        -> Result<(), ChronoVmError>;
    async fn kill_execution(&self, request: KillExecutionRequest)
        -> Result<(), ChronoVmError>;
    async fn poll_execution_event(&self, request: PollExecutionEventRequest)
        -> Result<Option<ExecutionEvent>, ChronoVmError>;
}
```

`ExecutionEvent` is `Stdout(String)`, `Stderr(String)`,
`Exited { exit_code: i32 }`, or `Killed { signal: i32 }`. The terminal
event is delivered exactly once; subsequent polls return `None`.

## ChronoVM superpowers

The `ChronoVmHostExecution` struct exposes ChronoVM-specific lifecycle
methods beyond the `HostExecution` trait:

| Method              | Description                                          |
|---------------------|------------------------------------------------------|
| `checkpoint_context()` | Take a Merkle CoW checkpoint (7.44 ms)             |
| `fork_context()`      | Fork a microVM from a checkpoint (11.45 ms CoW fork) |
| `sleep_context()`     | Hibernate at `$0/hr` idle billing                    |
| `wake_context()`      | Resume a hibernated context                          |
| `destroy_context()`   | Destroy the sandbox (404 is idempotent OK)           |

## ChronoVM Edge REST

| Method | Path                                       | Body                                          |
|--------|--------------------------------------------|-----------------------------------------------|
| POST   | `/edge/v1/sandboxes`                       | `{"template","vcpus","mem_mib"}`              |
| POST   | `/edge/v1/sandboxes/{id}/exec`             | `{"command": "..."}`                          |
| POST   | `/edge/v1/sandboxes/{id}/stdin`            | `{"execution_id","chunk"}` (base64)           |
| POST   | `/edge/v1/sandboxes/{id}/checkpoint`       | `{}` (SINGULAR path)                          |
| POST   | `/edge/v1/sandboxes/{id}/sleep`            | `{}`                                          |
| POST   | `/edge/v1/sandboxes/{id}/wake`             | `{}`                                          |
| DELETE | `/edge/v1/sandboxes/{id}`                  | — (404 is idempotent OK)                      |

## Wire conventions

- **Sandbox ID resolution**: top-level `vm_id` → `sandbox_id` → `id` →
  `daemon.vm_id` → `daemon.sandbox_id`. The live Edge puts the public id at
  top-level `vm_id`; `daemon.vm_id` is internally tenant-prefixed.
- **Exec framing**: commands are wrapped with the
  `__AGENTOS_CVM_EXIT__:<code>` sentinel footer
  (`printf '\n__AGENTOS_CVM_EXIT__:%s\n' "$__rc"` — `%s` outside single
  quotes). Both the adapter sentinel and ChronoVM's guest daemon
  `__CMD_DONE__:<code>` marker are stripped from clean stdout. Precedence:
  `__AGENTOS_CVM_EXIT__` > `__CMD_DONE__` > daemon `exit_code` > 0.
- **Timeout ordering**: `timeout <secs>` is applied BEFORE the
  `cd <cwd> && ...` preamble so the timeout process is never killed before
  it can set up the environment.
- **Stdout preference**: `daemon.clean_stdout` → `daemon.stdout` →
  top-level `stdout`.
- **Async events**: each execution gets a background poller task that turns
  the exec result into `Stdout`/`Stderr` chunks plus exactly one terminal
  `Exited`/`Killed` event; `kill_execution` translates the terminal event
  to `Killed { signal }`.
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