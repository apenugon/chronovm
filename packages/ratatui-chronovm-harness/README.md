# ratatui-chronovm-harness

**Pure-Rust community adapter crate for [ratatui/ratatui](https://github.com/ratatui/ratatui)** (Rust library for cooking up rich terminal user interfaces): build and snapshot a warm Ratatui app once inside a bare-metal AMD Zen 5 Linux 6.12 KVM microVM, fan out parallel headless PTY snapshot tests across terminal sizes, color profiles, and keystroke scripts via Merkle CoW forks up to 32 vCPU, and freeze warm build caches at `$0/hr`.

## Overview

Snapshot-testing a TUI locally means one terminal size, one color profile, and a warm Cargo build you pay for on every run. This crate gives you:

- **Hardware isolation**: every workspace is a real KVM microVM — untrusted TUI builds and AI agent branches never touch your host.
- **Snapshot once, fork many**: build the Ratatui app in a single microVM, capture a Merkle CoW checkpoint in ~7 ms, then fan out N parallel headless PTY snapshot cells across `cols x rows` sizes and `TERM`/`COLORTERM` profiles in ~11 ms each (up to 32 vCPU Pro burst).
- **`$0/hr` freezing**: idle build-cache workspaces sleep at zero cost between runs and wake in milliseconds.
- **`RatatuiKvmHarness` trait / `ChronoVmRatatuiHarness`**: `provision_workspace`, `sync_scenario_file`, `read_snapshot_file`, `run_scenario` (POSIX `export` env + cwd + `COLUMNS`/`LINES`/`TERM`/`COLORTERM` headless PTY rendering), `snapshot_build_workspace`, `fanout_matrix_cow` (N parallel CoW branches from isolated engine clones, each registered on **both** the parent engine and the parent domain tracker map), `freeze_workspace`, `wake_workspace`, `destroy_workspace`, `destroy_all`.
- **`ChronoVmEngine` + `ChronoVmClient` helpers**: the Edge REST machinery — sentinel-framed exit codes (`__RATTUI_CVM_EXIT__:`), base64 file transport, idempotent destroy (404 = success), `rustls-tls` (zero OpenSSL), `#![forbid(unsafe_code)]`, zero `.unwrap()`/`.expect()` in `src/`.

## Quickstart

### Zero-Signup Trial Key (~7 ms)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"ratatui-tui-tests","purpose":"tui-snapshots"}'
```

Returns a `cvm_trk_*` key good for ~30+ real KVM microVM runs (24h TTL, `$0.25` credit, 1 concurrent 2-vCPU/2-GiB VM).

### Installation

```toml
[dependencies]
ratatui-chronovm-harness = { git = "https://github.com/apenugon/chronovm", package = "ratatui-chronovm-harness" }
tokio = { version = "1", features = ["full"] }
```

### Headless PTY Snapshot Matrix in a Warm Workspace MicroVM

```rust,no_run
use ratatui_chronovm_harness::{
    ChronoVmRatatuiHarness, RatatuiKvmHarness, RatatuiWorkspaceSpec,
    TerminalColorProfile, TuiSnapshotSpec,
};

# async fn example() -> Result<(), ratatui_chronovm_harness::Error> {
let harness = ChronoVmRatatuiHarness::from_api_key("cvm_trk_demo_key")?;

// Provision a warm workspace microVM (template defaults to "coding-agent").
let ws = harness
    .provision_workspace(
        &RatatuiWorkspaceSpec::new("ratatui-dev-1", "/workspace")
            .with_env("CI", "true"),
    )
    .await?;

// Sync the demo binary shim / scenario fixture into the microVM.
harness
    .sync_scenario_file(
        "ratatui-dev-1",
        "/usr/local/bin/ratatui-demo",
        "#!/bin/sh\ncat > /workspace/snapshot.txt\n",
    )
    .await?;

// Run one headless PTY snapshot scenario. The rendered command sets
// COLUMNS/LINES/TERM/COLORTERM and replays the keystroke script through
// `printf '%b' | <binary_cmd>`, capturing the screen render to snapshot_out.
let outcome = harness
    .run_scenario(
        "ratatui-dev-1",
        &TuiSnapshotSpec::new(
            "smoke-80x24",
            "/usr/local/bin/ratatui-demo",
            "/workspace/snapshot.txt",
        )
        .with_size(80, 24)
        .with_color_profile(TerminalColorProfile::TrueColor)
        .with_keystrokes(vec!["q".into()])
        .with_timeout(300),
    )
    .await?;
assert!(outcome.is_success());

// Read the screen render back out (base64 transport).
let bytes = harness
    .read_snapshot_file("ratatui-dev-1", "/workspace/snapshot.txt")
    .await?;

// Snapshot the warm build workspace (Merkle CoW checkpoint).
let snap = harness.snapshot_build_workspace("ratatui-dev-1", "after-sync").await?;

// Fan out the snapshot matrix: two CoW branches, different sizes/profiles.
let report = harness
    .fanout_matrix_cow(
        "ratatui-dev-1",
        &snap,
        &[
            TuiSnapshotSpec::new("small-mono", "/usr/local/bin/ratatui-demo", "/workspace/a.txt")
                .with_size(40, 10)
                .with_color_profile(TerminalColorProfile::Mono),
            TuiSnapshotSpec::new("large-truecolor", "/usr/local/bin/ratatui-demo", "/workspace/b.txt")
                .with_size(200, 50)
                .with_color_profile(TerminalColorProfile::TrueColor),
        ],
    )
    .await?;
assert!(report.all_passed());

// Freeze the idle build cache at $0/hr, then wake it.
harness.freeze_workspace("ratatui-dev-1").await?;
harness.wake_workspace("ratatui-dev-1").await?;

// Tear everything down idempotently.
harness.destroy_workspace("ratatui-dev-1").await?;
harness.destroy_all().await?;
# Ok(())
# }
```

## Domain Abstractions

| Type | Purpose |
| --- | --- |
| `TerminalColorProfile` | `Mono` (`TERM=dumb`), `Ansi16` (`TERM=xterm`), `Ansi256` (`TERM=xterm-256color`), `TrueColor` (+ `COLORTERM=truecolor`) |
| `RatatuiWorkspaceSpec` | workspace_id, workdir, template, vcpus, mem_mib, env_vars |
| `TuiSnapshotSpec` | scenario_id, binary_cmd, cols, rows, color_profile, keystrokes, snapshot_out, cwd, env, timeout_secs |
| `build_tui_snapshot_command` | Safe POSIX quoting; sets `COLUMNS`/`LINES`/`TERM`/`COLORTERM` and replays keystrokes via `printf '%b'` |
| `TuiSnapshotOutcome` | Per-cell result: scenario_id, cols, rows, workspace_id, sandbox_id, snapshot_out, exit_code, stdout, stderr, duration_ms |
| `TuiMatrixReport` | checkpoint_id, outcomes, passed, failed, `all_passed()`, `retally()` |
| `RatatuiKvmHarness` / `ChronoVmRatatuiHarness` | The full workspace + snapshot lifecycle |
| `ChronoVmEngine` / `ChronoVmClient` | Edge REST engine + Bearer-auth HTTP transport |

## Testing

```bash
# Unit tests (no network):
cargo test

# Lints:
cargo clippy --all-targets -- -D warnings

# Live end-to-end tests (needs a real ChronoVM API key):
CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
```

The live tests install a tiny `/usr/local/bin/ratatui-demo` shim inside the
`coding-agent` microVM that writes the `snapshot_out` file before exiting 0,
then exercise `read_snapshot_file`, `.trim()`-checked stdout, 2x CoW matrix
fanout, freeze/wake, `destroy_all`, and idempotent unknown destroy.

## License

MIT