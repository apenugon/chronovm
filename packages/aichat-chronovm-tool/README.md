# aichat-chronovm-tool

Pure-Rust ChronoVM tool-calling library and CLI for [sigoden/aichat]'s `llm-functions` contract, exposing nine ChronoVM microVM tools backed by bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs.

This is Pure-Rust crate #40 in the ChronoVM adapter family.

## Features

- **9 tools** for sandbox lifecycle, shell execution, and file I/O
- **Zero OpenSSL** (built with `rustls-tls` only)
- **Zero `unsafe`** (`#![forbid(unsafe_code)]`)
- **Pure-Rust CLI** binary `chronovm-aichat-tool`
- **CLI + library** for aichat's `functions.json` schema and JSON-args protocol
- **Zero warnings** under `cargo clippy --all-targets -- -D warnings`

## Nine Tools

1. **`chronovm_create_sandbox`** — provision a microVM under a name
2. **`chronovm_exec`** — run a shell command with optional cwd/timeout
3. **`chronovm_write_file`** — write a file (base64 round-trip)
4. **`chronovm_read_file`** — read a file (base64 round-trip)
5. **`chronovm_checkpoint`** — Merkle CoW snapshot
6. **`chronovm_fork`** — new VM from a checkpoint
7. **`chronovm_sleep`** — hibernate at `$0/hr`
8. **`chronovm_wake`** — resume a hibernated VM
9. **`chronovm_destroy`** — destroy a VM (idempotent 404)

## Hosted Service Notice

This tool talks to the hosted ChronoVM Edge REST service at **<https://chronovm.com>**.

- **Free Starter tier** (no credit card): <https://chronovm.com/studio?tab=billing>
- **Self-hosted Edge**: set `CHRONOVM_BASE_URL`

## Installation

```toml
[dependencies]
aichat-chronovm-tool = "0.1"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

## Library Usage

```rust
use aichat_chronovm_tool::ChronoVmAiChatRunner;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Build from API key
    let runner = ChronoVmAiChatRunner::from_api_key("cvm_trk_...")?;

    // Create a sandbox
    let result = runner.execute_tool(
        "chronovm_create_sandbox",
        r#"{"name": "my-vm"}"#
    ).await?;

    println!("Created sandbox: {}", result["sandbox_id"]);

    // Write a file
    runner.execute_tool(
        "chronovm_write_file",
        r#"{
            "sandbox_id": "my-vm",
            "path": "/workspace/hello.txt",
            "content_b64": "SGVsbG8sIFdvcmxkIQ=="
        }"#
    ).await?;

    // Run a command
    let exec_result = runner.execute_tool(
        "chronovm_exec",
        r#"{
            "sandbox_id": "my-vm",
            "command": "cat /workspace/hello.txt"
        }"#
    ).await?;

    println!("Output: {}", exec_result["stdout"]);

    // Checkpoint
    let ckpt = runner.execute_tool(
        "chronovm_checkpoint",
        r#"{"sandbox_id": "my-vm"}"#
    ).await?;

    println!("Checkpoint: {}", ckpt["ckpt_id"]);

    // Fork from checkpoint
    let fork = runner.execute_tool(
        "chronovm_fork",
        &format!(r#"{{"ckpt_id": "{}"}}"#, ckpt["ckpt_id"])
    ).await?;

    println!("Forked sandbox: {}", fork["sandbox_id"]);

    // Clean up
    runner.execute_tool("chronovm_destroy", r#"{"sandbox_id": "my-vm"}"#).await?;
    runner.execute_tool("chronovm_destroy", r#"{"sandbox_id": "{fork_id}"}"#).await?;

    Ok(())
}
```

## CLI Usage

### Print Function Declarations

```bash
export CHRONOVM_API_KEY="cvm_trk_..."
cargo run --bin chronovm-aichat-tool -- --print-declarations
```

Outputs the `functions.json` array (9 declarations) to stdout.

### Execute a Tool

```bash
export CHRONOVM_API_KEY="cvm_trk_..."

# Create a sandbox
cargo run --bin chronovm-aichat-tool -- \
  chronovm_create_sandbox \
  '{"name": "test-vm"}'

# Run a command
cargo run --bin chronovm-aichat-tool -- \
  chronovm_exec \
  '{"sandbox_id": "test-vm", "command": "echo hello"}'
```

If the `LLM_OUTPUT` environment variable is set, the JSON result is written to that file (per aichat's `llm-functions` protocol); otherwise JSON is printed to stdout.

## Environment Variables

- **`CHRONOVM_API_KEY`** — Bearer API key (required)
- **`CHRONOVM_BASE_URL`** — Edge REST base URL (default: `https://chronovm.com`)
- **`LLM_OUTPUT`** — If set, write JSON output to this path instead of stdout
- **`CHRONOVM_WORKSPACE_DIR`** — Default workspace directory (default: `/workspace`)

## Wire Conventions

### Sandbox ID Resolution

The public sandbox ID is ALWAYS parsed from top-level `vm_id` → `sandbox_id` → `id` FIRST. `daemon.*` fields are only a last-resort fallback.

### Exec Framing

Commands are wrapped with a `__AICHAT_CVM_EXIT__:%s` exit-code sentinel footer:

```sh
(command)
__rc=$?; printf '\n__AICHAT_CVM_EXIT__:%s\n' "$__rc"
```

The `printf` format MUST use `%s` with `"$__rc"` passed as a separate argv (never interpolated inside single quotes).

### Exec Response Parsing

ChronoVM Edge returns output inside:
- `daemon.clean_stdout` / `daemon.stdout` / `daemon.stderr` / `daemon.exit_code` (primary)
- Top-level `stdout` / `stderr` / `exit_code` (fallback)

Both shapes are parsed.

### Timeout Ordering

When `timeout_secs` is set, the whole `cd <cwd> && <cmd>` pipeline is wrapped as:

```sh
timeout <secs> sh -c 'cd <cwd> && <cmd>'
```

This ensures POSIX `timeout` never tries to exec the shell builtin `cd` directly.

### File Transfer

Base64 round-trip with:
- Writes: `mkdir -p "$(dirname ...)"` before writing
- Reads: Linux `base64` wraps at 76 columns, so ALL ASCII whitespace is stripped before decoding
- Exit sentinel is stripped BEFORE base64 decoding

## Architecture

### ChronoVmEngine

The shared ChronoVM Edge REST machinery. Holds:
- HTTP client (reqwest with rustls-tls)
- Config (base URL, API key, defaults)
- In-memory sandbox registry (name → sandbox_id map)

No lock is held across `.await` calls (satisfying `clippy::await_holding_lock`).

### ChronoVmAiChatRunner

Executes tool calls by name. Delegates to `ChronoVmEngine` for all remote operations.

### Tool Declarations

The `function_declarations()` function exports all 9 tools following the exact OpenAI/aichat `functions.json` schema:

```rust
pub struct FunctionDeclaration {
    pub name: String,
    pub description: String,
    pub parameters: serde_json::Value,  // JSON Schema
}
```

## Testing

### Unit Tests

48 unit tests covering:
- Config and env lookup
- Shell quoting and command building
- Base64 round-trip
- Exit code extraction
- ExecResponse parsing
- Checkpoint ID extraction
- Function declarations and serialization
- Error classification

Run with:

```bash
cargo test
```

### Live E2E Test

Full lifecycle test (create → write → read → exec → checkpoint → fork → sleep/wake → destroy) marked `#[ignore]`:

```bash
export CHRONOVM_API_KEY="cvm_trk_..."
cargo test --test live_e2e -- --ignored
```

## ChronoVM Edge REST Endpoints

- `POST   /edge/v1/sandboxes` — create (or fork with `template: ckpt_id`)
- `POST   /edge/v1/sandboxes/{id}/exec` — run shell command
- `POST   /edge/v1/sandboxes/{id}/checkpoint` — Merkle CoW snapshot
- `POST   /edge/v1/sandboxes/{id}/sleep` — hibernate, `$0/hr`
- `POST   /edge/v1/sandboxes/{id}/wake` — resume
- `DELETE /edge/v1/sandboxes/{id}` — destroy (404 is idempotent OK)

## License

MIT OR Apache-2.0

## References

- [sigoden/aichat](https://github.com/sigoden/aichat) — the LLM chat framework
- [ChronoVM](https://chronovm.com) — bare-metal Linux microVM cloud
- [Pure-Rust crate family](https://github.com/apenugon/chronovm) — adapter collection

[sigoden/aichat]: https://github.com/sigoden/aichat