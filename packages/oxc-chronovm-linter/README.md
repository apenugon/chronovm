# oxc-chronovm-linter

Pure-Rust community adapter crate for [oxc-project/oxc](https://github.com/oxc-project/oxc) (Oxidation Compiler — high-speed Rust JS/TS linter `oxlint` & transformer toolchain): sync `.oxlintrc.json` and source files into a bare-metal AMD Zen 5 Linux 6.12 KVM microVM, snapshot the warm workspace once via Merkle CoW, fan out parallel `oxlint` rule-category / package-shard sweeps up to 32 vCPU, and freeze idle workspaces at `$0/hr`.

## Installation

```bash
cargo add oxc-chronovm-linter
```

## Quick Start

### Provision an isolated linter workspace

```rust
use oxc_chronovm_linter::{ChronoVmOxlintRunner, OxlintKvmRunner, OxlintWorkspaceSpec};

#[tokio::main]
async fn main() -> Result<(), oxc_chronovm_linter::Error> {
    // Zero-signup trial key:
    //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
    //     -H "Content-Type: application/json" \
    //     -d '{"agent_name":"oxc-linter","purpose":"linting"}'
    let runner = ChronoVmOxlintRunner::from_api_key("cvm_trk_demo_key")?;

    // Provision a hardware-isolated warm workspace microVM.
    let ws = runner
        .provision_workspace(
            &OxlintWorkspaceSpec::new("oxc-dev-1", "/workspace")
                .with_env("CI", "true"),
        )
        .await?;

    Ok(())
}
```

### Sync your `.oxlintrc.json`

```rust
runner
    .sync_oxlint_config(
        "oxc-dev-1",
        r#"{"rules": {"no-unused-vars": "error", "eqeqeq": "warn"}}"#,
    )
    .await?;
```

### Run an `oxlint` sweep

```rust
use oxc_chronovm_linter::{OxlintSweepSpec, OxlintSeverity};

let outcome = runner
    .run_sweep(
        "oxc-dev-1",
        &OxlintSweepSpec::new("lint-main", vec!["src/".to_string()])
            .with_rules([(OxlintSeverity::Deny, "no-unused-vars".to_string())])
            .with_env("OXLINT_ENV", "remote-kvm")
            .with_timeout(300),
    )
    .await?;

if outcome.is_success() {
    println!("Lint passed!");
}
```

### Fan out parallel CoW sweeps

```rust
use oxc_chronovm_linter::OxlintSweepSpec;

// Snapshot the warm workspace (Merkle CoW checkpoint)
let snap = runner.snapshot_workspace("oxc-dev-1", "after-sync").await?;

// Fan out 4 parallel CoW branches running different lint categories
let report = runner
    .fanout_sweeps_cow(
        "oxc-dev-1",
        &snap,
        &[
            OxlintSweepSpec::new("lint-style", vec!["src/".to_string()]),
            OxlintSweepSpec::new("lint-correctness", vec!["src/".to_string()]),
            OxlintSweepSpec::new("lint-tests", vec!["tests/".to_string()]),
            OxlintSweepSpec::new("lint-benches", vec!["benches/".to_string()]),
        ],
    )
    .await?;

println!("Passed: {}/{}", report.passed, report.outcomes.len());
```

### Freeze idle workspaces at $0/hr

```rust
// Freeze when idle
runner.freeze_workspace("oxc-dev-1").await?;

// Wake when needed
runner.wake_workspace("oxc-dev-1").await?;

// Destroy all tracked workspaces
runner.destroy_all().await?;
```

## Architecture

This crate provides three main abstractions:

1. **`ChronoVmEngine`**: Low-level ChronoVM Edge REST machinery (create, exec, checkpoint, fork, sleep, wake, destroy).

2. **`OxlintKvmRunner` trait / `ChronoVmOxlintRunner`**: High-level workspace & sweep orchestration with automatic CoW fanout, env merging, and lifecycle management.

3. **Domain types**: `OxlintWorkspaceSpec`, `OxlintSweepSpec`, `OxlintSweepOutcome`, `OxlintFanoutReport`, `OxlintWorkspace`, `OxlintWorkspaceSnapshot` — all serializable with `serde`.

## Features

- **Pure Rust**: `#![forbid(unsafe_code)]`, zero `.unwrap()`/`.expect()` in `src/`
- **Zero OpenSSL**: `reqwest` with `rustls-tls` only
- **Hardware isolation**: Each workspace runs in a bare-metal AMD Zen 5 Linux 6.12 KVM microVM
- **Merkle CoW snapshots**: 7.44 ms checkpoint, 11.45 ms fork
- **Parallel fanout**: Up to 32 vCPU Pro burst via isolated engine clones
- **Idle cost freeze**: Sleep workspaces at `$0/hr` between runs
- **POSIX shell quoting**: Safe command rendering with single-quoted args
- **Sentinel exit codes**: Robust exit code extraction from guest stdout
- **Base64 file I/O**: Clean binary transport through the ChronoVM exec API

## Key Constraints

- **Language policy**: Pure Rust, edition 2021, MIT license
- **No unsafe**: `#![forbid(unsafe_code)]` at crate root
- **Zero unwrap**: No `.unwrap()` or `.expect()` in `src/` (only allowed in tests)
- **Zero OpenSSL**: `reqwest` with `default-features = false, features = ["json", "rustls-tls"]`
- **Template**: `DEFAULT_TEMPLATE = "coding-agent"` (real ChronoVM template)

## Example: Full Linter Lifecycle

```rust
use oxc_chronovm_linter::{
    ChronoVmOxlintRunner, OxlintKvmRunner, OxlintSweepSpec, OxlintWorkspaceSpec,
    OxlintSeverity,
};

#[tokio::main]
async fn main() -> Result<(), oxc_chronovm_linter::Error> {
    let runner = ChronoVmOxlintRunner::from_api_key("cvm_trk_demo_key")?;

    // 1. Provision workspace
    let ws = runner
        .provision_workspace(&OxlintWorkspaceSpec::new("linter-1", "/workspace"))
        .await?;

    // 2. Sync config
    runner
        .sync_oxlint_config(
            "linter-1",
            r#"{"rules": {"no-unused-vars": "error"}}"#,
        )
        .await?;

    // 3. Run sweep
    let outcome = runner
        .run_sweep(
            "linter-1",
            &OxlintSweepSpec::new("lint", vec!["src/".to_string()])
                .with_rules([(OxlintSeverity::Deny, "no-unused-vars".to_string())]),
        )
        .await?;

    // 4. Snapshot
    let snap = runner.snapshot_workspace("linter-1", "ready").await?;

    // 5. Fan out parallel sweeps
    let report = runner
        .fanout_sweeps_cow(
            "linter-1",
            &snap,
            &[
                OxlintSweepSpec::new("lint-a", vec!["src/".to_string()]),
                OxlintSweepSpec::new("lint-b", vec!["tests/".to_string()]),
            ],
        )
        .await?;

    // 6. Freeze/wake cycle
    runner.freeze_workspace("linter-1").await?;
    runner.wake_workspace("linter-1").await?;

    // 7. Cleanup
    runner.destroy_all().await?;

    Ok(())
}
```

## Testing

### Unit tests (offline, no ChronoVM API key needed)

```bash
cargo test --test unit_test
```

Includes 65+ tests covering:
- Constants and shell quoting
- Command building and env wrapping
- Base64 encoding/decoding
- Exit code extraction
- Spec validation
- Cache key derivation
- Error classification

### Live E2E tests (require `CHRONOVM_API_KEY`)

```bash
CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
```

Two E2E tests:
1. **Full lifecycle**: provision → sync → install shim → sweep → snapshot → fanout → freeze/wake → destroy
2. **Parallel fanout**: provision → install shim → snapshot → 3-branch fanout → freeze/wake → destroy

Both install a tiny `/usr/local/bin/oxlint` shim inside the `coding-agent` microVM before calling `run_sweep` / `fanout_sweeps_cow`.

## API Key

Get a free 24h trial key (no credit card, no signup):

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"oxc-linter","purpose":"linting"}'
```

Or set it as an environment variable:

```bash
export CHRONOVM_API_KEY=cvm_trk_...
```

## License

MIT

## Links

- **ChronoVM**: https://chronovm.com
- **oxc**: https://github.com/oxc-project/oxc
- **Repository**: https://github.com/apenugon/chronovm