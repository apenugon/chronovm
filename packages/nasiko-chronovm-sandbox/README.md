# nasiko-chronovm-sandbox

Pure-Rust ChronoVM sandbox backend for
[Nasiko-Labs/nasiko](https://github.com/Nasiko-Labs/nasiko), implementing the
exact `Sandbox` trait from `agents/coding/src/sandbox/mod.rs` on top of
**ChronoVM** bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs.

This is the 26th pure-Rust crate in the ChronoVM adapter ecosystem
(Adapter #26).

> [!IMPORTANT]
> ## Hosted Service Notice
>
> This backend talks to the **hosted ChronoVM Edge REST service** at
> `https://chronovm.com`. A free Starter tier (no credit card) is available
> at <https://chronovm.com/studio?tab=billing>.
>
> Self-hosted Edge is also supported: set `CHRONOVM_BASE_URL` to your own
> Edge endpoint. The wire contract is identical.

## The nasiko `Sandbox` trait

`SANDBOX_MODE=remote` in nasiko's coding agent is reserved for Phase 2
remote microVM backends. This crate implements that contract exactly:

```rust
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub struct ExecResult {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
}

pub trait Sandbox: Send + Sync {
    fn read_file<'a>(&'a self, path: &'a str, range: Option<(usize, usize)>) -> BoxFuture<'a, Result<String, String>>;
    fn read_file_raw<'a>(&'a self, path: &'a str) -> BoxFuture<'a, Result<String, String>>;
    fn write_file<'a>(&'a self, path: &'a str, content: &'a str) -> BoxFuture<'a, Result<(), String>>;
    fn list_dir<'a>(&'a self, path: &'a str, depth: Option<usize>) -> BoxFuture<'a, Result<String, String>>;
    fn exec<'a>(&'a self, command: &'a str, timeout_s: Option<u64>) -> BoxFuture<'a, Result<ExecResult, String>>;
}
```

[`ChronoVmSandbox`] implements this trait and adds ChronoVM superpowers:
`checkpoint()`, `fork_from_checkpoint()`, `sleep()`, `wake()`, `destroy()`.

## Quick start

```rust
use nasiko_chronovm_sandbox::{ChronoVmSandbox, Sandbox};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // SANDBOX_MODE=remote in nasiko's config selects this backend.
    let sandbox = ChronoVmSandbox::from_env()?;

    // File I/O with workspace path-traversal rejection.
    sandbox.write_file("src/main.rs", "fn main() { println!(\"hi\"); }\n").await?;
    let content = sandbox.read_file_raw("src/main.rs").await?;
    let ranged = sandbox.read_file("src/main.rs", Some((1, 1))).await?;
    println!("line-numbered: {ranged}");

    // Directory listing (relative paths, up to 2 levels).
    let listing = sandbox.list_dir("", Some(2)).await?;
    println!("{listing}");

    // Exec with timeout (POSIX seconds, applied BEFORE cd).
    let out = sandbox.exec("echo hello", Some(30)).await?;
    println!("exit={} stdout={}", out.exit_code, out.stdout);

    // ChronoVM superpowers: checkpoint, fork, sleep, wake, destroy.
    let ckpt = sandbox.checkpoint().await?;
    let forked = sandbox.fork_from_checkpoint(&ckpt).await?;
    sandbox.sleep().await?;
    sandbox.wake().await?;
    sandbox.destroy().await?;

    Ok(())
}
```

## Environment variables

| Variable | Purpose | Default |
|----------|---------|---------|
| `CHRONOVM_API_KEY` | Bearer API key (required) | — |
| `CHRONOVM_BASE_URL` | Edge REST base URL | `https://chronovm.com` |
| `CHRONOVM_TEMPLATE` | Sandbox template id | `coding-agent` |
| `CHRONOVM_WORKSPACE_DIR` | In-VM workspace root | `/work` |

## Workspace path traversal rejection

All five trait methods accept relative paths which MUST stay inside the
configured workspace root. The resolver:

- Collapses `.` components.
- Resolves `..` lexically; rejects if they escape above root.
- Allows absolute paths only when lexically inside root.
- Returns a descriptive `String` error (matching the trait's `Result<_, String>`)
  on rejection.

## ChronoVM Edge REST

Every sandbox lifecycle call goes through the ChronoVM Edge REST API
(default base URL `https://chronovm.com`, overridable via `CHRONOVM_BASE_URL`):

| Method | Path | Body |
|--------|------|------|
| POST | `/edge/v1/sandboxes` | `{"template","vcpus","mem_mib"}` |
| POST | `/edge/v1/sandboxes/{id}/exec` | `{"command": "..."}` |
| POST | `/edge/v1/sandboxes/{id}/checkpoint` | `{}` (SINGULAR path) |
| POST | `/edge/v1/sandboxes/{id}/sleep` | `{}` |
| POST | `/edge/v1/sandboxes/{id}/wake` | `{}` |
| DELETE | `/edge/v1/sandboxes/{id}` | — (404 is idempotent OK) |

## Wire conventions

- **Sandbox ID resolution**: top-level `vm_id` → `sandbox_id` → `id` →
  `daemon.vm_id` → `daemon.sandbox_id`. The live Edge puts the public id at
  top-level `vm_id`; `daemon.vm_id` is internally tenant-prefixed.
- **Exec framing**: commands are wrapped with the `__NASIKO_CVM_EXIT__:<code>`
  sentinel footer using `printf '\n__NASIKO_CVM_EXIT__:%s\n' "$__rc"` (the
  `%s` is interpolated by the shell, never quoted literally). Both the adapter
  sentinel and ChronoVM's guest daemon `__CMD_DONE__:<code>` marker are
  stripped from clean stdout. Precedence:
  `__NASIKO_CVM_EXIT__` > `__CMD_DONE__` > `daemon.exit_code` > `0`.
- **Timeout**: `timeout <secs>` (POSIX integer seconds) is applied BEFORE
  `cd <cwd> && ...` so `timeout` never tries to exec the shell builtin `cd`.
- **File transfer**: `write_file` / `read_file_raw` base64 round-trip
  payloads on the wire (guest stdout strips raw `\t` and non-ASCII bytes).
  Writes create the parent directory with `mkdir -p "$(dirname ...)"`.
  All base64 payloads are decoded leniently (Linux `base64` wraps at 76
  columns, so ALL ASCII whitespace is stripped before decoding).
- **Shell quoting**: every path is single-quoted with `'\\''` escaping.

## Purity

- **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only.
- **Zero `unsafe`** (not even in tests): `#![forbid(unsafe_code)]`.
- **Zero warnings** under `cargo clippy --all-targets -- -D warnings`.

## Testing

```bash
# Pure helpers + mock HTTP server (no network, no API key).
cargo test

# Live smoke test against the real ChronoVM Edge.
CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored
```

The live test exercises the full lifecycle:
create → write_file → read_file_raw → read_file(range) → list_dir → exec →
checkpoint → fork → sleep/wake → **always destroy both VMs**.

## License

Apache-2.0