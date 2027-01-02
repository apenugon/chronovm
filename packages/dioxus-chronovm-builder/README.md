# dioxus-chronovm-builder

**Pure-Rust community adapter crate for [DioxusLabs/dioxus](https://github.com/DioxusLabs/dioxus)** (full-stack Rust framework for web, desktop, and mobile): warm the Cargo/wasm32/fullstack build cache once inside an isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVM, snapshot the warm build cache via Merkle CoW, fan out parallel `dx build` / `dx check` / `dx bundle` matrix targets up to 32 vCPU **without re-warming per leg**, and freeze warm builder VMs at `$0/hr` between runs.

## Overview

Every Dioxus build cold start re-resolves crates, recompiles the `wasm32-unknown-unknown` target, and re-runs Trunk/bundling — per platform target, per PR. This crate gives you:

- **Hardware isolation**: every builder workspace is a real KVM microVM — untrusted PR branches and contributor apps never touch your host.
- **Warm once, fork many**: build the Cargo + wasm32/fullstack cache in a single microVM, capture a Merkle CoW checkpoint in ~7 ms, then fan out N parallel `dx build` / `dx check` / platform-matrix branches (web, desktop, fullstack, server, static-generation) in ~11 ms each (up to 32 vCPU Pro burst) — each fork is copy-on-write, so the warm cache is never mutated.
- **`$0/hr` freezing**: idle warm-builder VMs sleep at zero cost between matrix runs and wake in milliseconds.
- **`DioxusKvmBuilder` trait / `ChronoVmDioxusBuilder`**: `provision_workspace`, `sync_dioxus_toml`, `read_artifact_file`, `run_build` (POSIX `export` env + cwd + `dx build --platform …` rendering), `snapshot_build_cache`, `fanout_platforms_cow` (N parallel CoW branches from isolated engine clones via `clone_for_parallel()`, each registered on **both** the parent engine and the parent domain tracker map), `freeze_workspace`, `wake_workspace`, `destroy_workspace`, `destroy_all`.
- **`ChronoVmEngine` + `ChronoVmClient` helpers**: the Edge REST machinery — sentinel-framed exit codes (`__DIOXUS_CVM_EXIT__:`), base64 file transport, idempotent destroy (404 = success), `rustls-tls` (zero OpenSSL), `#![forbid(unsafe_code)]`, zero `.unwrap()`/`.expect()` in `src/`.

## Quickstart

### Zero-Signup Trial Key (~7 ms)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"dioxus-builds","purpose":"platform-matrix"}'
```

Returns a `cvm_trk_*` key good for ~30+ real KVM microVM runs (24h TTL, `$0.25` credit, 1 concurrent 2-vCPU/2-GiB VM).

### Installation

```toml
[dependencies]
dioxus-chronovm-builder = { git = "https://github.com/apenugon/chronovm", package = "dioxus-chronovm-builder" }
tokio = { version = "1", features = ["full"] }
```

### Run a Dioxus Platform Build in a Warm Builder MicroVM

```rust,no_run
use dioxus_chronovm_builder::{
    ChronoVmDioxusBuilder, DioxusBuildSpec, DioxusKvmBuilder, DioxusPlatform, DioxusWorkspaceSpec,
};

# async fn example() -> Result<(), dioxus_chronovm_builder::Error> {
let builder = ChronoVmDioxusBuilder::from_api_key("cvm_trk_demo_key")?;

// Provision a warm builder workspace microVM (template defaults to "coding-agent").
let ws = builder
    .provision_workspace(&DioxusWorkspaceSpec::new("dioxus-dev-1", "/workspace"))
    .await?;

// Sync the app's Dioxus.toml into the microVM.
builder
    .sync_dioxus_toml("dioxus-dev-1", "application = \"dioxus-app\"\n")
    .await?;

// Run a release web build (rendered with safe POSIX quoting).
let outcome = builder
    .run_build(
        "dioxus-dev-1",
        &DioxusBuildSpec::new("web-0", "dx")
            .with_platform(DioxusPlatform::Web)
            .with_release(true)
            .with_timeout(900),
    )
    .await?;
assert!(outcome.is_success());

// Read the produced bundle back out.
let _bundle = builder
    .read_artifact_file("dioxus-dev-1", "/workspace/target/dioxus/web/release/public/main.js")
    .await?;

// Snapshot the warm build cache, then fan out the platform matrix.
let snap = builder.snapshot_build_cache("dioxus-dev-1", "after-warm").await?;
let report = builder
    .fanout_platforms_cow(
        "dioxus-dev-1",
        &snap,
        &[
            DioxusBuildSpec::new("desktop-matrix", "dx")
                .with_platform(DioxusPlatform::Desktop),
            DioxusBuildSpec::new("fullstack-check", "dx")
                .with_platform(DioxusPlatform::Fullstack),
        ],
    )
    .await?;
assert!(report.all_passed());

// Freeze at $0/hr while the matrix runs elsewhere.
builder.freeze_workspace("dioxus-dev-1").await?;
builder.destroy_all().await?;
# Ok(())
# }
```

## Domain Types

| Type | Purpose |
| --- | --- |
| `DioxusWorkspaceSpec` | Workspace id, workdir, template (default `coding-agent`), vcpus, mem_mib, env vars |
| `DioxusBuildSpec` | job_id, runner_cmd, platform, release, features, package, out_dir, cwd, env, timeout |
| `build_dioxus_command` | POSIX-quoted `dx build --platform …` rendering |
| `DioxusPlatform` | `Web` · `Desktop` · `Fullstack` · `Server` · `StaticGeneration` |
| `DioxusArtifactKind` | Conventional guest artifact paths per platform target |
| `DioxusBuildOutcome` | Per-job exit code, stdout/stderr, duration, sandbox/workspace ids |
| `DioxusMatrixReport` | Aggregated CoW fanout report with `all_passed()` + `retally()` |
| `DioxusWorkspaceSnapshot` | Merkle CoW checkpoint + dedup cache key |
| `DioxusKvmBuilder` / `ChronoVmDioxusBuilder` | The builder lifecycle trait and ChronoVM backend |
| `ChronoVmEngine` / `ChronoVmClient` | Edge REST engine (exec, base64 R/W, checkpoint, fork, sleep/wake, destroy) |

## Testing

```bash
# Unit tests (no network required)
cargo test

# Live E2E against a real ChronoVM microVM (needs CHRONOVM_API_KEY)
CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
```

The live tests install a tiny `/usr/local/bin/dx` shim inside the `coding-agent` microVM that echoes `dx-build-ok:` on stdout and writes an artifact file read back via `read_artifact_file`, then verify exit 0, 2× CoW fanout, freeze/wake, `destroy_all`, and idempotent unknown destroy.

## License

Apache-2.0