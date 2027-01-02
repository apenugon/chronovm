# biome-chronovm-check

**Pure-Rust community adapter crate for [biomejs/biome](https://github.com/biomejs/biome)** (fast Rust toolchain for JS/TS/JSX/JSON/CSS formatting & linting): sync a `biome.json` + repo snapshot into an isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVM, snapshot the warm workspace once via Merkle CoW, fan out parallel `biome check`/`lint`/`format` sharded checks across monorepo packages up to 32 vCPU, and freeze warm workspaces at `$0/hr` between runs.

## Overview

Warming JS/TS monorepo verification locally is slow and per-branch. This crate gives you:

- **Hardware isolation**: every workspace is a real KVM microVM — untrusted `biome.json` configs and repo snapshots never touch your host.
- **Snapshot once, fork many**: warm the workspace (config sync + deps install) in a single microVM, capture a Merkle CoW checkpoint in ~7 ms, then fan out N parallel sharded `biome check`/`lint`/`format`/`ci` branches in ~11 ms each (up to 32 vCPU Pro burst).
- **`$0/hr` freezing**: idle workspaces sleep at zero cost between runs and wake in milliseconds.
- **`BiomeKvmRunner` trait / `ChronoVmBiomeRunner`**: `provision_workspace`, `sync_biome_config`, `read_workspace_file`, `run_check` (POSIX `export` env + cwd + `biome check/lint/format/ci` rendering), `snapshot_workspace`, `fanout_shards_cow` (N parallel CoW branches from isolated engine clones, each registered on **both** the parent engine and the parent domain tracker map), `freeze_workspace`, `wake_workspace`, `destroy_workspace`, `destroy_all`.
- **`ChronoVmEngine` + `ChronoVmClient` helpers**: the Edge REST machinery — sentinel-framed exit codes (`__BIOME_CVM_EXIT__:`), base64 file transport, idempotent destroy (404 = success), `rustls-tls` (zero OpenSSL), `#![forbid(unsafe_code)]`, zero `.unwrap()`/`.expect()` in `src/`.

## Quickstart

### Zero-Signup Trial Key (~7 ms)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"biome-check","purpose":"linting"}'
```

Returns a `cvm_trk_*` key good for ~30+ real KVM microVM runs (24h TTL, `$0.25` credit, 1 concurrent 2-vCPU/2-GiB VM).

### Installation

```toml
[dependencies]
biome-chronovm-check = { git = "https://github.com/apenugon/chronovm", package = "biome-chronovm-check" }
tokio = { version = "1", features = ["full"] }
```

### Run Sharded Biome Checks in a Warm Workspace MicroVM

```rust,no_run
use biome_chronovm_check::{
    BiomeCheckSpec, BiomeKvmRunner, BiomeMode, BiomeWorkspaceSpec, ChronoVmBiomeRunner,
};

# async fn example() -> Result<(), biome_chronovm_check::Error> {
let runner = ChronoVmBiomeRunner::from_api_key("cvm_trk_demo_key")?;

// Provision a warm workspace microVM (template defaults to "coding-agent").
let ws = runner
    .provision_workspace(
        &BiomeWorkspaceSpec::new("biome-dev-1", "/workspace")
            .with_env("CI", "true"),
    )
    .await?;

// Sync the biome.json into the microVM.
runner
    .sync_biome_config("biome-dev-1", r#"{"linter":{"enabled":true}}"#)
    .await?;

// Run a sharded check (rendered as `biome check --config-path 'biome.json' 'src'`).
let outcome = runner
    .run_check(
        "biome-dev-1",
        &BiomeCheckSpec::new("shard-0", BiomeMode::Check, vec!["src".into()])
            .with_config_path("biome.json")
            .with_reporter_json()
            .with_timeout(300),
    )
    .await?;
assert!(outcome.is_success());

// Snapshot the warm workspace (Merkle CoW checkpoint).
let snap = runner.snapshot_workspace("biome-dev-1", "after-sync").await?;

// Fan out parallel CoW branches — up to 32 concurrent shards.
let report = runner
    .fanout_shards_cow(
        "biome-dev-1",
        &snap,
        &[
            BiomeCheckSpec::new("lint-core", BiomeMode::Lint, vec!["packages/core".into()]),
            BiomeCheckSpec::new("fmt-web", BiomeMode::Format, vec!["packages/web".into()]),
            BiomeCheckSpec::new("ci-all", BiomeMode::Ci, vec![".".into()]),
        ],
    )
    .await?;
assert!(report.all_passed());

// Freeze idle at $0/hr; wake on demand.
runner.freeze_workspace("biome-dev-1").await?;
runner.wake_workspace("biome-dev-1").await?;

// Tear everything down idempotently.
runner.destroy_all().await?;
# Ok(())
# }
```

## Domain Model

| Type | Purpose |
| --- | --- |
| `BiomeMode` | `Check` / `Lint` / `Format` / `Ci` subcommand selection |
| `BiomeWorkspaceSpec` | `workspace_id`, `workdir`, `template`, `vcpus`, `mem_mib`, `env_vars` + builder/validation |
| `BiomeCheckSpec` | `shard_id`, `mode`, `paths`, `write`, `unsafe_fixes`, `reporter_json`, `config_path`, `cwd`, `env`, `timeout_secs` |
| `build_biome_command(mode, paths, write, unsafe, config)` | renders `biome check/lint/format/ci [flags] paths` with safe POSIX quoting |
| `BiomeCheckOutcome` | `shard_id`, `mode`, `workspace_id`, `sandbox_id`, `exit_code`, `stdout`, `stderr`, `duration_ms` |
| `BiomeFanoutReport` | `checkpoint_id`, `outcomes`, `passed`, `failed` + `retally()`/`all_passed()` |
| `BiomeWorkspaceSnapshot` | `workspace_id`, `checkpoint_id`, `cache_key` for CoW dedup |
| `BiomeWorkspace` | live workspace handle with `is_ready()` / `env_pairs()` |
| `derive_cache_key(files)` | deterministic FNV-1a content key for warm-snapshot reuse |

## Tests

```bash
# 117 offline unit tests (no network required)
cargo test --test unit_test

# 2 live end-to-end tests against a real ChronoVM microVM
CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
```

The live tests install a tiny `/usr/local/bin/biome` executable shim inside the
`coding-agent` template before exercising `run_check` and
`fanout_shards_cow`, verifying exit 0, `.trim()`-checked stdout, freeze/wake,
`destroy_all`, and idempotent unknown destroy.

## License

Apache-2.0