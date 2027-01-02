# tauri-chronovm-builder

**Pure-Rust community adapter crate for [tauri-apps/tauri](https://github.com/tauri-apps/tauri)** (build smaller, faster, more secure desktop/mobile apps with a Rust backend): warm the Cargo + WebKitGTK/frontend build cache once inside an isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVM, snapshot the warm build cache via Merkle CoW, fan out parallel `cargo tauri build` / WebDriver E2E / target-bundle matrix jobs up to 32 vCPU **without re-warming per leg**, and freeze warm builder VMs at `$0/hr` between runs.

## Overview

Every `cargo tauri build` cold start re-resolves crates, re-compiles the Rust backend against WebKitGTK, and rebuilds the frontend — per bundle target, per PR. This crate gives you:

- **Hardware isolation**: every builder workspace is a real KVM microVM — untrusted PR branches and contributor apps never touch your host.
- **Warm once, fork many**: build the Cargo + WebKitGTK/frontend cache in a single microVM, capture a Merkle CoW checkpoint in ~7 ms, then fan out N parallel `cargo tauri build` / WebDriver E2E / bundle-matrix branches (deb, rpm, appimage, nsis, all) in ~11 ms each (up to 32 vCPU Pro burst) — each fork is copy-on-write, so the warm cache is never mutated.
- **`$0/hr` freezing**: idle warm-builder VMs sleep at zero cost between matrix runs and wake in milliseconds.
- **`TauriKvmBuilder` trait / `ChronoVmTauriBuilder`**: `provision_workspace`, `sync_tauri_config`, `read_artifact_file`, `run_build` (POSIX `export` env + cwd + `cargo tauri build` rendering), `snapshot_build_cache`, `fanout_matrix_cow` (N parallel CoW branches from isolated engine clones via `clone_for_parallel()`, each registered on **both** the parent engine and the parent domain tracker map), `freeze_workspace`, `wake_workspace`, `destroy_workspace`, `destroy_all`.
- **`ChronoVmEngine` + `ChronoVmClient` helpers**: the Edge REST machinery — sentinel-framed exit codes (`__TAURI_CVM_EXIT__:`), base64 file transport, idempotent destroy (404 = success), `rustls-tls` (zero OpenSSL), `#![forbid(unsafe_code)]`, zero `.unwrap()`/`.expect()` in `src/`.

## Quickstart

### Zero-Signup Trial Key (~7 ms)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"tauri-builds","purpose":"bundle-matrix"}'
```

Returns a `cvm_trk_*` key good for ~30+ real KVM microVM runs (24h TTL, `$0.25` credit, 1 concurrent 2-vCPU/2-GiB VM).

### Installation

```toml
[dependencies]
tauri-chronovm-builder = { git = "https://github.com/apenugon/chronovm", package = "tauri-chronovm-builder" }
tokio = { version = "1", features = ["full"] }
```

### Run a Tauri Bundle Build in a Warm Builder MicroVM

```rust,no_run
use tauri_chronovm_builder::{
    ChronoVmTauriBuilder, TauriBuildSpec, TauriBundleTarget, TauriKvmBuilder, TauriWorkspaceSpec,
};

# async fn example() -> Result<(), tauri_chronovm_builder::Error> {
let builder = ChronoVmTauriBuilder::from_api_key("cvm_trk_demo_key")?;

// Provision a warm builder workspace microVM (template defaults to "coding-agent").
let ws = builder
    .provision_workspace(&TauriWorkspaceSpec::new("tauri-dev-1", "/workspace"))
    .await?;

// Sync the app's tauri.conf.json into the microVM.
builder
    .sync_tauri_config(
        "tauri-dev-1",
        r#"{"productName":"demo","version":"0.1.0"}"#,
    )
    .await?;

// Run a release deb build (rendered with safe POSIX quoting).
let outcome = builder
    .run_build(
        "tauri-dev-1",
        &TauriBuildSpec::new("deb-0", "cargo tauri")
            .with_bundle_target(TauriBundleTarget::Deb)
            .with_timeout(900),
    )
    .await?;
assert!(outcome.is_success());

// Read the produced bundle back out.
let _deb = builder
    .read_artifact_file("tauri-dev-1", "/workspace/target/release/bundle/deb/demo.deb")
    .await?;

// Snapshot the warm build cache, then fan out the bundle matrix + E2E.
let snap = builder.snapshot_build_cache("tauri-dev-1", "after-warm").await?;
let report = builder
    .fanout_matrix_cow(
        "tauri-dev-1",
        &snap,
        &[
            TauriBuildSpec::new("bundle-matrix", "cargo tauri")
                .with_bundle_target(TauriBundleTarget::All),
            TauriBuildSpec::new("e2e-webdriver", "cargo tauri").with_debug(true),
        ],
    )
    .await?;
assert!(report.all_passed());

// Freeze at $0/hr while the matrix runs elsewhere.
builder.freeze_workspace("tauri-dev-1").await?;
builder.destroy_all().await?;
# Ok(())
# }
```

## Domain Types

| Type | Purpose |
| --- | --- |
| `TauriWorkspaceSpec` | Workspace id, workdir, template (default `coding-agent`), vcpus, mem_mib, env vars |
| `TauriBuildSpec` | job_id, runner_cmd, bundle target, debug, features, target triple, config override, cwd, env, timeout |
| `build_tauri_command` | POSIX-quoted `cargo tauri build --bundles …` rendering |
| `TauriBundleTarget` | `Deb` · `Rpm` · `AppImage` · `Nsis` · `All` |
| `TauriBuildOutcome` | Per-job exit code, stdout/stderr, duration, sandbox/workspace ids |
| `TauriMatrixReport` | Aggregated CoW fanout report with `all_passed()` + `retally()` |
| `TauriWorkspaceSnapshot` | Merkle CoW checkpoint + dedup cache key |
| `TauriKvmBuilder` / `ChronoVmTauriBuilder` | The builder lifecycle trait and ChronoVM backend |
| `ChronoVmEngine` / `ChronoVmClient` | Edge REST engine (exec, base64 R/W, checkpoint, fork, sleep/wake, destroy) |

## Testing

```bash
# Unit tests (no network required)
cargo test

# Live E2E against a real ChronoVM microVM (needs CHRONOVM_API_KEY)
CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
```

The live tests install a tiny `/usr/local/bin/cargo-tauri` shim inside the `coding-agent` microVM that echoes `tauri-build-ok:` on stdout and writes an artifact file read back via `read_artifact_file`, then verify exit 0, 2× CoW fanout, freeze/wake, `destroy_all`, and idempotent unknown destroy.

## License

Apache-2.0