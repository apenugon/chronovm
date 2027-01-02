# mesh-llm-chronovm-plugin

> **Installable `mesh-llm` Binary Plugin (`v0.1.1`):** For direct installation into `mesh-llm` (`mesh-llm 0.81+`), use the dedicated native `mesh-llm-plugin` binary repository **[`apenugon/mesh-chronovm-plugin`](https://github.com/apenugon/mesh-chronovm-plugin)**:
> ```bash
> mesh-llm plugins install apenugon/mesh-chronovm-plugin
> ```
> **Hosted Service Notice:** Commands, environment variables, and files passed to this adapter or plugin are transmitted over HTTPS (TLS 1.3) to the hosted ChronoVM cloud service (`https://chronovm.com`, configurable via `CHRONOVM_BASE_URL`) for execution inside isolated Linux KVM microVMs.

Pure-Rust **Mesh-LLM plugin library adapter** (Crate #20) modeled on
[Mesh-LLM/mesh-llm](https://github.com/Mesh-LLM/mesh-llm)'s `mesh-llm-plugin`
architecture, backed by **ChronoVM** bare-metal AMD Zen 5 / Linux 6.12 KVM
microVMs.

- **Zero OpenSSL** — `reqwest` with `rustls-tls` only.
- **Zero `unsafe`** — `#![forbid(unsafe_code)]`, even in tests.
- **Zero warnings** — `cargo clippy --all-targets -- -D warnings`.

## Mesh-LLM plugin surface

The crate re-declares a minimal, self-contained mirror of Mesh-LLM's plugin
contract so a host can depend on this single crate:

- [`PluginMetadata`] — advertised identity & capabilities (`list_tools`).
- [`OperationSpec`] — declarative operation with a **JSON Schema Draft-07**
  `input_schema`, projected to Mesh-LLM `list_tools` / MCP `tools/list`.
- [`ToolCallRequest`] / [`ToolCallResult`] — structured MCP-style call & result
  types (`ToolCallResult.is_error` serializes as `isError`, accepting the
  `is_error` alias).
- [`MeshLlmChronoVmPlugin`] — the dispatcher exposing 9 typed operations.

## The 9 typed operations

| Operation | ChronoVM Edge wire call |
|---|---|
| `chronovm_create_sandbox` | `POST /edge/v1/sandboxes` (`template`, `vcpus`, `mem_mib`) |
| `chronovm_exec` | `POST /edge/v1/sandboxes/{id}/exec` (`command`, wrapped in `__MESH_CVM_EXIT__:$__rc`) |
| `chronovm_write_file` | exec `printf … \| base64 -d > path` (base64 on wire, plain UTF-8 to caller) |
| `chronovm_read_file` | exec `base64 path` then decode to plain UTF-8 |
| `chronovm_checkpoint` | `POST /edge/v1/sandboxes/{id}/checkpoint` (SINGULAR, `{}`) → `daemon.ckpt_id` |
| `chronovm_fork` | `POST /edge/v1/sandboxes` with `template = checkpoint_id` |
| `chronovm_sleep` | `POST /edge/v1/sandboxes/{id}/sleep` (`{}`) |
| `chronovm_wake` | `POST /edge/v1/sandboxes/{id}/wake` (`{}`) |
| `chronovm_destroy` | `DELETE /edge/v1/sandboxes/{id}` (404 = idempotent OK) |

## Wire quirks handled

- **Nested `daemon`**: live Edge nests exec/checkpoint results inside
  `"daemon": { stdout, clean_stdout, stderr, exit_code, ckpt_id }`; mocks and
  older builds use top-level fields — both are supported, with `clean_stdout`
  preferred over `stdout`.
- **Exit sentinels**: `__MESH_CVM_EXIT__:<rc>` takes precedence over ChronoVM's
  `__CMD_DONE__:<rc>`; both are stripped from clean stdout (inline or on their
  own line).
- **File I/O**: guest stdout strips raw `\t` and non-ASCII UTF-8, so file
  contents always round-trip **base64** on the wire while staying plain UTF-8
  for the caller — lossless for tabs and emoji.

## Usage

```rust
use mesh_llm_chronovm_plugin::{MeshLlmChronoVmPlugin, ToolCallRequest};
use serde_json::json;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let plugin = MeshLlmChronoVmPlugin::from_env()?;

    // Advertise operations to the Mesh-LLM host.
    for op in plugin.list_operations() {
        println!("{} — {:?}", op.name, op.description);
    }

    // Create a sandbox and run a command.
    let created = plugin
        .call_operation(ToolCallRequest {
            name: "chronovm_create_sandbox".into(),
            arguments: json!({"template": "coding-agent", "vcpus": 2, "mem_mib": 2048}),
        })
        .await;
    println!("create error? {}", created.is_error);

    Ok(())
}
```

## Configuration

Read from environment (via `MeshLlmChronoVmPlugin::from_env()`):

- `CHRONOVM_BASE_URL` — Edge base URL (default `https://chronovm.com/edge/v1`).
- `CHRONOVM_API_KEY` — Bearer token (optional for zero-signup trial tools).

## Verification

```bash
export PATH="$HOME/.rustup/toolchains/$(rustup show active-toolchain | awk '{print $1}')/bin:$PATH"
cargo test
cargo clippy --all-targets -- -D warnings
```

Live end-to-end smoke (needs a real API key):

```bash
CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored
```

## License

MIT