# leptos-chronovm-builder

**Pure-Rust community adapter crate for [leptos-rs/leptos](https://github.com/leptos-rs/leptos)** (fine-grained reactive Rust web framework): warm the Cargo + `wasm32-unknown-unknown` + `cargo-leptos` build cache once inside an isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVM, snapshot via Merkle CoW, fan out parallel `cargo leptos build` / `test` / `end-to-end` feature-matrix checks up to 32 vCPU **without re-warming per leg**, and freeze warm builder VMs at `$0/hr` between runs.

## Overview

Every Leptos build cold start re-resolves crates, recompiles the `wasm32-unknown-unknown` target, and re-runs `cargo-leptos` bundling — per feature-matrix leg, per PR. This crate gives you:

- **Hardware isolation**: every builder workspace is a real KVM microVM — untrusted PR branches and contributor apps never touch your host.
- **Warm once, fork many**: build the Cargo + wasm32 + cargo-leptos cache in a single microVM, capture a Merkle CoW checkpoint in ~7 ms, then fan out N parallel `cargo leptos build` / `test` / `end-to-end` branches (up to 32 vCPU Pro burst) in ~11 ms each — each fork is copy-on-write, so the warm cache is never mutated.
- **`$0/hr` freezing**: idle warm-builder VMs sleep at zero cost between matrix runs and wake in milliseconds.
- **`LeptosKvmBuilder` trait / `ChronoVmLeptosBuilder`**: `provision_workspace`, `sync_cargo_toml`, `read_workspace_file`, `run_job` (POSIX `export` env + cwd + `cargo leptos <subcommand>` rendering), `snapshot_build_cache`, `fanout_jobs_cow` (N parallel CoW branches from isolated engine clones via `clone_for_parallel()`, each registered on **both** the parent engine and the parent domain tracker map), `freeze_workspace`, `wake_workspace`, `destroy_workspace`, `destroy_all`.
- **`ChronoVmEngine` + `ChronoVmClient` helpers**: the Edge REST machinery — sentinel-framed exit codes (`__LEPTOS_CVM_EXIT__:`), base64 file transport, idempotent destroy (404 = success), `rustls-tls` (zero OpenSSL), `#![forbid(unsafe_code)]`, zero `.unwrap()`/`.expect()` in `src/`.

## Quickstart

### Zero-Signup Trial Key (~7 ms)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"leptos-builds","purpose":"feature-matrix"}'
```

Returns a `cvm_trk_*` key good for ~30+ real KVM microVM runs (24h TTL, `$0.25` credit, 1 concurrent 2-vCPU/2-GiB VM).

### Installation

```toml
[dependencies]
leptos-chronovm-builder = { git = "https://github.com/apenugon/chronovm", package = "leptos-chronovm-builder" }
tokio = { version = "1", features = ["full"] }
```

### Run a Leptos Build/Test/E2E Matrix in a Warm Builder MicroVM

```rust,no_run
use leptos_chronovm_builder::{
    build_leptos_command, ChronoVmLeptosBuilder, LeptosJobSpec, LeptosKvmBuilder,
    LeptosSubcommand, LeptosWorkspaceSpec,
};

# async fn example() -> Result<(), leptos_chronovm_builder::Error> {
let builder = ChronoVmLeptosBuilder::from_api_key("cvm_trk_demo_key")?;

// Provision a warm builder workspace microVM (template defaults to "coding-agent").
let ws = builder
    .provision_workspace(&LeptosWorkspaceSpec::new("leptos-dev-1", "/workspace"))
    .await?;

// Sync the app's Cargo.toml into the microVM.
builder
    .sync_cargo_toml("leptos-dev-1", "[package]\nname = \"leptos-app\"\n")
    .await?;

// Run a release build (rendered with safe POSIX quoting).
let outcome = builder
    .run_job(
        "leptos-dev-1",
        &LeptosJobSpec::new("web-0", LeptosSubcommand::Build, "cargo")
            .with_runner("/usr/local/bin/cargo-leptos")
            .with_release(true)
            .with_timeout(900),
    )
    .await?;
assert!(outcome.is_success());

// Read a produced artifact back out.
let _bundle = builder
    .read_workspace_file("leptos-dev-1", "/workspace/target/site/pkg/leptos_app.js")
    .await?;

// Snapshot the warm build cache, then fan out the feature matrix.
let snap = builder.snapshot_build_cache("leptos-dev-1", "after-warm").await?;
let report = builder
    .fanout_jobs_cow(
        "leptos-dev-1",
        &snap,
        &[
            LeptosJobSpec::new("test-matrix", LeptosSubcommand::Test, "cargo"),
            LeptosJobSpec::new("e2e-check", LeptosSubcommand::EndToEnd, "cargo")
                .with_split(true),
        ],
    )
    .await?;
assert!(report.all_passed());

// Freeze at $0/hr while the matrix runs elsewhere.
builder.freeze_workspace("leptos-dev-1").await?;
builder.destroy_all().await?;

// The CLI rendering is safe for POSIX sh (every token quoted).
let cmd = build_leptos_command(
    &LeptosJobSpec::new("render-check", LeptosSubcommand::Build, "cargo")
        .with_release(true),
)?;
assert!(cmd.contains("--release"));
# Ok(())
# }
```

## Domain Types

| Type | Purpose |
| --- | --- |
| `LeptosWorkspaceSpec` | Workspace id, workdir, template (default `coding-agent`), vcpus, mem_mib, env vars |
| `LeptosJobSpec` | job_id, subcommand, runner_cmd, release, split, project, bin/lib features, cwd, env, timeout |
| `build_leptos_command` | POSIX-quoted `cargo leptos <subcommand>` rendering |
| `LeptosSubcommand` | `Build` · `Test` · `EndToEnd` · `WatchOnce` |
| `LeptosJobOutcome` | Per-job exit code, stdout/stderr, duration, sandbox/workspace ids |
| `LeptosMatrixReport` | Aggregated CoW fanout report with `all_passed()` + `retally()` |
| `LeptosWorkspaceSnapshot` | Merkle CoW checkpoint + dedup cache key |
| `LeptosKvmBuilder` / `ChronoVmLeptosBuilder` | The builder lifecycle trait and ChronoVM backend |
| `ChronoVmEngine` / `ChronoVmClient` | Edge REST engine (exec, base64 R/W, checkpoint, fork, sleep/wake, destroy) |

## Testing

```bash
# Unit tests (no network required)
cargo test

# Live E2E against a real ChronoVM microVM (needs CHRONOVM_API_KEY)
CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
```

The live tests install a tiny `/usr/local/bin/cargo-leptos` shim inside the `coding-agent` microVM that echoes `leptos-ok:` on stdout, then verify exit 0, 2× CoW fanout, freeze/wake, `destroy_all`, and idempotent unknown destroy.

## License

MIT