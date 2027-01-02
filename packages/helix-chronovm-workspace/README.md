# helix-chronovm-workspace

**Pure-Rust community adapter crate for [helix-editor/helix](https://github.com/helix-editor/helix)** (post-modern modal text editor written in Rust): provision a remote bare-metal AMD Zen 5 Linux 6.12 KVM microVM with Helix `languages.toml` + LSP servers, snapshot the warm LSP/index workspace once via Merkle CoW, fan out parallel isolated formatter/LSP-check/refactor tasks across branches up to 32 vCPU, and freeze idle dev workspaces at `$0/hr`.

## Overview

Warming Helix's tree-sitter grammars and LSP servers locally is slow and per-task. This crate gives you:

- **Hardware isolation**: every workspace is a real KVM microVM — untrusted project trees and LSP servers never touch your host.
- **Snapshot once, fork many**: sync `languages.toml` in a single microVM, capture a Merkle CoW checkpoint in ~7 ms, then fan out N parallel formatter / LSP-check / refactor branches in ~11 ms each (up to 32 vCPU Pro burst) — each fork is copy-on-write, so the warm baseline is never mutated.
- **`$0/hr` freezing**: idle dev workspaces sleep at zero cost between editing sessions and wake in milliseconds.
- **`HelixKvmWorkspace` trait / `ChronoVmHelixWorkspace`**: `provision_workspace`, `sync_languages_toml`, `read_workspace_file`, `run_task` (POSIX `export` env + cwd + `hx` rendering), `snapshot_lsp_workspace`, `fanout_tasks_cow` (N parallel CoW branches from isolated engine clones via `clone_for_parallel()`, each registered on **both** the parent engine and the parent domain tracker map), `freeze_workspace`, `wake_workspace`, `destroy_workspace`, `destroy_all`.
- **`ChronoVmEngine` + `ChronoVmClient` helpers**: the Edge REST machinery — sentinel-framed exit codes (`__HELIX_CVM_EXIT__:`), base64 file transport, idempotent destroy (404 = success), `rustls-tls` (zero OpenSSL), `#![forbid(unsafe_code)]`, zero `.unwrap()`/`.expect()` in `src/`.

## Quickstart

### Zero-Signup Trial Key (~7 ms)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"helix-workspaces","purpose":"lsp-check"}'
```

Returns a `cvm_trk_*` key good for ~30+ real KVM microVM runs (24h TTL, `$0.25` credit, 1 concurrent 2-vCPU/2-GiB VM).

### Installation

```toml
[dependencies]
helix-chronovm-workspace = { git = "https://github.com/apenugon/chronovm", package = "helix-chronovm-workspace" }
tokio = { version = "1", features = ["full"] }
```

### Run LSP Checks in a Warm Helix MicroVM

```rust,no_run
use helix_chronovm_workspace::{
    ChronoVmHelixWorkspace, HelixKvmWorkspace, HelixTaskKind, HelixTaskSpec, HelixWorkspaceSpec,
};

# async fn example() -> Result<(), helix_chronovm_workspace::Error> {
let worker = ChronoVmHelixWorkspace::from_api_key("cvm_trk_demo_key")?;

// Provision a warm workspace microVM (template defaults to "coding-agent").
let ws = worker
    .provision_workspace(&HelixWorkspaceSpec::new("helix-dev-1", "/workspace"))
    .await?;

// Sync the Helix languages.toml (with LSP server config) into the microVM.
worker
    .sync_languages_toml(
        "helix-dev-1",
        r#"[language]
name = "rust"

[language-server.rust-analyzer]
command = "rust-analyzer""#,
    )
    .await?;

// Run an LSP check (rendered with safe POSIX quoting, POSIX env + cwd).
let outcome = worker
    .run_task(
        "helix-dev-1",
        &HelixTaskSpec::new("lsp-0", HelixTaskKind::LspCheck, "hx")
            .with_language("rust")
            .with_timeout(120),
    )
    .await?;
assert!(outcome.is_success());

// Snapshot the warm LSP/index workspace once.
let snap = worker
    .snapshot_lsp_workspace("helix-dev-1", "after-sync")
    .await?;

// Fan out parallel formatter + refactor branches from the snapshot.
let report = worker
    .fanout_tasks_cow(
        "helix-dev-1",
        &snap,
        &[
            HelixTaskSpec::new("fmt", HelixTaskKind::Custom, "hx").with_args(&["--", "-f"]),
            HelixTaskSpec::new("refactor", HelixTaskKind::Custom, "hx")
                .with_language("rust"),
        ],
    )
    .await?;
assert!(report.all_passed());

// Freeze idle at $0/hr; wake when work resumes.
worker.freeze_workspace("helix-dev-1").await?;
worker.wake_workspace("helix-dev-1").await?;

// Tear down idempotently.
worker.destroy_workspace("helix-dev-1").await?;
worker.destroy_all().await?;
# Ok(())
# }
```

## Task Kinds

| `HelixTaskKind` | Use |
|---|---|
| `HealthCheck` | Probe grammars + LSP availability (`hx --health`) |
| `GrammarBuild` | Build a tree-sitter grammar for a language |
| `LspCheck` | LSP diagnostics check for a language |
| `Custom` | Anything else (formatter, refactor, arbitrary `hx` invocation) |

## Development

```bash
cargo clippy --all-targets -- -D warnings
cargo test                          # 100+ unit tests
CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
```

## License

Apache-2.0