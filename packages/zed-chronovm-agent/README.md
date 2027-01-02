# zed-chronovm-agent

**Pure-Rust community adapter crate for [zed-industries/zed](https://github.com/zed-industries/zed)**: run the Zed Agent Panel / ACP coding agent inside isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVMs on ChronoVM — hardware-isolated agent edits and terminal commands, Merkle CoW speculative edit branching for parallel candidate patches, and `$0/hr` idle workspace freezing.

## Overview

The Zed Agent Panel edits your real working tree and runs commands on your real shell. This crate gives you:

- **Hardware isolation**: every workspace is a real KVM microVM — agent `cargo build`s, `rm -rf`s, and native toolchains can never touch your laptop.
- **Speculative CoW branching**: snapshot a workspace in ~7 ms (Merkle CoW) and fork N parallel edit branches in ~11 ms each to evaluate candidate patches, then keep the winner.
- **`$0/hr` freezing**: idle workspaces sleep at zero cost and resume in milliseconds — close the Zed laptop lid, keep the session.
- **`ZedAgentBackend` trait / `ChronoVmZedBackend`**: `open_workspace`, `sync_buffer`, `read_buffer`, `run_terminal_command` (POSIX `export` env + cwd), `snapshot_workspace`, `fork_speculative_branches`, `freeze_workspace`, `resume_workspace`, `close_workspace`, `close_all`.
- **`ChronoVmEngine` + `ChronoVmClient` helpers**: the Edge REST machinery — sentinel-framed exit codes, base64 file transport, idempotent destroy (404 = success), `rustls-tls` (zero OpenSSL).

## Quickstart

### Zero-Signup Trial Key (~7 ms)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"zed-agent","purpose":"agent-panel"}'
```

Returns a `cvm_trk_*` key good for ~30+ real KVM microVM runs (24h TTL, `$0.25` credit, 1 concurrent 2-vCPU/2-GiB VM).

### Zed Agent Panel + MCP

Point your agent at the Streamable HTTP MCP endpoint `https://chronovm.com/mcp` (17 tools, zero-auth trial minting via `mint_agent_trial_key`):

- Claude Code: `/plugin marketplace add apenugon/chronovm && /plugin install chronovm@chronovm` or `claude mcp add --transport http chronovm https://chronovm.com/mcp`
- OpenAI Codex CLI: `codex mcp add chronovm --url https://chronovm.com/mcp`
- Gemini CLI: `gemini extensions install https://github.com/apenugon/chronovm`

Then in Zed, drive the Agent Panel against the remote workspace through the MCP tools (or via this crate from a custom ACP host).

### Installation

```toml
[dependencies]
zed-chronovm-agent = { git = "https://github.com/apenugon/chronovm", package = "zed-chronovm-agent" }
tokio = { version = "1", features = ["full"] }
```

### Open a Remote Agent Panel Workspace

```rust,no_run
use zed_chronovm_agent::{
    ChronoVmZedBackend, ZedAgentBackend, ZedWorkspaceSpec, ZedAgentCommand,
    ZedBranchSpec, ZedWorkspaceReason,
};

#[tokio::main]
async fn main() -> Result<(), zed_chronovm_agent::Error> {
    let backend = ChronoVmZedBackend::from_api_key("cvm_trk_your_key")?;

    // Open a hardware-isolated Agent Panel workspace.
    let ws = backend
        .open_workspace(
            &ZedWorkspaceSpec::new("zed-ws-1", "/workspace")
                .with_reason(ZedWorkspaceReason::SpeculativeEditBranching)
                .with_env("RUSTFLAGS", "-C target-cpu=native"),
        )
        .await?;

    // Sync an editor buffer in, run a command, read it back.
    backend.sync_buffer("zed-ws-1", "/workspace/src/main.rs", b"fn main() {}").await?;
    let result = backend
        .run_terminal_command(
            "zed-ws-1",
            &ZedAgentCommand::new("cargo build --release")
                .with_cwd("/workspace")
                .with_timeout(300),
        )
        .await?;
    assert!(result.is_success());
    let bytes = backend.read_buffer("zed-ws-1", "/workspace/src/main.rs").await?;

    // Freeze idle workspaces at $0/hr.
    backend.freeze_workspace("zed-ws-1").await?;
    backend.resume_workspace("zed-ws-1").await?;

    backend.close_all().await?;
    Ok(())
}
```

## Speculative CoW Branching Guide

Evaluate N candidate agent edits in parallel without N copies of your workspace:

1. **Sync the baseline**: push the current buffer state into the workspace with `sync_buffer`.
2. **Snapshot**: `snapshot_workspace` produces a Merkle CoW checkpoint id in ~7 ms — no data is copied.
3. **Fork**: `fork_speculative_branches` fans out N microVMs from that checkpoint in ~11 ms each. Each fork runs on an isolated engine clone (shared HTTP pool, per-branch registry), and every branch is **registered on the parent engine** so later `read_buffer` / `run_terminal_command` / `close_workspace` calls resolve branch ids cleanly.
4. **Diverge**: run each branch's candidate patch (`cargo test`, build, eval) concurrently.
5. **Keep the winner**: exec/read the surviving branch, then `close_all` the rest.

```rust,no_run
use zed_chronovm_agent::{ChronoVmZedBackend, ZedAgentBackend, ZedBranchSpec};

# async fn branch() -> Result<(), zed_chronovm_agent::Error> {
# let backend = ChronoVmZedBackend::from_api_key("cvm_trk_demo_key")?;
let ckpt_id = backend.snapshot_workspace("zed-ws-1").await?;
let branches = backend
    .fork_speculative_branches(
        "zed-ws-1",
        &ZedBranchSpec::new(
            ckpt_id,
            vec!["candidate-a".to_string(), "candidate-b".to_string()],
        ),
    )
    .await?;
for b in &branches {
    // Each branch is resolvable via the parent backend:
    let out = backend
        .read_buffer(&b.branch_id, "/workspace/src/main.rs")
        .await?;
}
# Ok(())
# }
```

## API

### `ZedAgentBackend` Trait

```rust
#[async_trait]
pub trait ZedAgentBackend: Send + Sync {
    fn backend_name(&self) -> &'static str;
    async fn open_workspace(&self, spec: &ZedWorkspaceSpec) -> Result<ZedWorkspace, Error>;
    async fn sync_buffer(&self, workspace_id: &str, guest_path: &str, bytes: &[u8]) -> Result<(), Error>;
    async fn read_buffer(&self, workspace_id: &str, guest_path: &str) -> Result<Vec<u8>, Error>;
    async fn run_terminal_command(&self, workspace_id: &str, cmd: &ZedAgentCommand) -> Result<ZedToolResult, Error>;
    async fn snapshot_workspace(&self, workspace_id: &str) -> Result<String, Error>;
    async fn fork_speculative_branches(&self, workspace_id: &str, spec: &ZedBranchSpec) -> Result<Vec<ZedBranchOutcome>, Error>;
    async fn freeze_workspace(&self, workspace_id: &str) -> Result<(), Error>;
    async fn resume_workspace(&self, workspace_id: &str) -> Result<(), Error>;
    async fn close_workspace(&self, workspace_id: &str) -> Result<(), Error>;
    async fn close_all(&self) -> Result<(), Error>;
}
```

`run_terminal_command` wraps the command in POSIX `export 'KEY'='value'` statements joined with `&&` (workspace-level env first, command-level env wins), honors `cwd` via `cd '<dir>' && ...` (defaulting to the workspace `project_root`), and applies `timeout <secs> sh -c ...` when a timeout is set.

### Configuration

Environment variables:

- `CHRONOVM_API_KEY` — Bearer API key (required).
- `CHRONOVM_BASE_URL` — Override base URL (default: `https://chronovm.com`).
- `CHRONOVM_WORKSPACE_DIR` — Default workspace directory (default: `/workspace`).

## Live Tests

Two E2E tests cover the full lifecycle. Run them with a live ChronoVM API key:

```bash
export CHRONOVM_API_KEY="cvm_trk_your_key"
cargo test --test live_e2e -- --ignored
```

**Coverage:**
1. **`live_zed_full_lifecycle`**: `open_workspace` → `sync_buffer` → `run_terminal_command` (env + cwd, `.trim()` stdout checks) → `read_buffer` → `snapshot_workspace` → 2x parallel `fork_speculative_branches` (+ CoW inheritance + exec on forked branch) → `freeze_workspace`/`resume_workspace` → `close_all`.
2. **`live_zed_idempotent_close_unknown_workspace`**: closing a workspace that was never opened succeeds.

## Constraints

- **Pure Rust** (edition 2021, `#![forbid(unsafe_code)]`)
- **Apache-2.0 license**
- **Zero OpenSSL** (`reqwest` with `rustls-tls`)
- **Zero `.unwrap()` / `.expect()`** in `src/`
- **55+ unit tests**: spec/command validation, POSIX shell quoting & `export` env wrapping, sentinel extraction, base64 I/O, error mapping, config builders, serde roundtrips, offline registry/backend behavior
- **1 `no_run` doc test** in `src/lib.rs`
- **2 live E2E tests** (`cargo test --test live_e2e -- --ignored`)

## Development

```bash
cd packages/zed-chronovm-agent
cargo clippy --all-targets -- -D warnings
cargo test
```

## Links

- [ChronoVM Homepage](https://chronovm.com)
- [Zed](https://github.com/zed-industries/zed)
- [GitHub Repository](https://github.com/apenugon/chronovm)