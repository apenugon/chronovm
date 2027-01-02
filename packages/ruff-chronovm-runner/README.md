# ruff-chronovm-runner

**Pure-Rust community adapter crate for [astral-sh/ruff](https://github.com/astral-sh/ruff)** (extremely fast Python linter & formatter written in Rust): sync a `ruff.toml`/`pyproject.toml` + repo snapshot into an isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVM, snapshot the warm workspace once via Merkle CoW, fan out parallel `ruff check`/`ruff format` sharded sweeps across monorepo Python packages or untrusted AI agent branches up to 32 vCPU, and freeze warm workspaces at `$0/hr` between runs.

## Overview

Warming Python monorepo lint/format runs locally is slow and per-branch. This crate gives you:

- **Hardware isolation**: every workspace is a real KVM microVM — untrusted repo snapshots and AI agent branches never touch your host.
- **Snapshot once, fork many**: warm the workspace (config sync + repo checkout) in a single microVM, capture a Merkle CoW checkpoint in ~7 ms, then fan out N parallel sharded `ruff check`/`ruff format` branches in ~11 ms each (up to 32 vCPU Pro burst).
- **`$0/hr` freezing**: idle workspaces sleep at zero cost between runs and wake in milliseconds.
- **`RuffKvmRunner` trait / `ChronoVmRuffRunner`**: `provision_workspace`, `sync_ruff_config`, `read_workspace_file`, `run_sweep` (POSIX `export` env + cwd + `ruff check`/`ruff format` rendering), `snapshot_workspace`, `fanout_sweeps_cow` (N parallel CoW branches from isolated engine clones, each registered on **both** the parent engine and the parent domain tracker map), `freeze_workspace`, `wake_workspace`, `destroy_workspace`, `destroy_all`.
- **`ChronoVmEngine` + `ChronoVmClient` helpers**: the Edge REST machinery — sentinel-framed exit codes (`__RUFF_CVM_EXIT__:`), base64 file transport, idempotent destroy (404 = success), `rustls-tls` (zero OpenSSL), `#![forbid(unsafe_code)]`, zero `.unwrap()`/`.expect()` in `src/`.

## Quickstart

### Zero-Signup Trial Key (~7 ms)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"ruff-sweeps","purpose":"linting"}'
```

Returns a `cvm_trk_*` key good for ~30+ real KVM microVM runs (24h TTL, `$0.25` credit, 1 concurrent 2-vCPU/2-GiB VM).

### Installation

```toml
[dependencies]
ruff-chronovm-runner = { git = "https://github.com/apenugon/chronovm", package = "ruff-chronovm-runner" }
tokio = { version = "1", features = ["full"] }
```

### Run Sharded Ruff Sweeps in a Warm Workspace MicroVM

```rust,no_run
use ruff_chronovm_runner::{
    ChronoVmRuffRunner, RuffKvmRunner, RuffMode, RuffSweepSpec, RuffWorkspaceSpec,
};

# async fn example() -> Result<(), ruff_chronovm_runner::Error> {
let runner = ChronoVmRuffRunner::from_api_key("cvm_trk_demo_key")?;

// Provision a warm workspace microVM (template defaults to "coding-agent").
let ws = runner
    .provision_workspace(
        &RuffWorkspaceSpec::new("ruff-dev-1", "/workspace")
            .with_env("CI", "true"),
    )
    .await?;

// Sync the ruff.toml into the microVM.
runner
    .sync_ruff_config("ruff-dev-1", "[lint]\nselect = [\"E\", \"F\"]\n")
    .await?;

// Run a sharded check (rendered as `ruff check --config 'ruff.toml' 'src'`).
let outcome = runner
    .run_sweep(
        "ruff-dev-1",
        &RuffSweepSpec::new("shard-0", RuffMode::Check, vec!["src".into()])
            .with_config_path("ruff.toml")
            .with_output_json()
            .with_timeout(300),
    )
    .await?;
assert!(outcome.is_success());

// Snapshot the warm workspace (Merkle CoW checkpoint).
let snap = runner.snapshot_workspace("ruff-dev-1", "after-sync").await?;

// Fan out parallel CoW branches — up to 32 concurrent sweeps.
let report = runner
    .fanout_sweeps_cow(
        "ruff-dev-1",
        &snap,
        &[
            RuffSweepSpec::new("lint-core", RuffMode::Check, vec!["packages/core".into()]),
            RuffSweepSpec::new("fmt-web", RuffMode::FormatCheck, vec!["packages/web".into()]),
            RuffSweepSpec::new("fmt-all", RuffMode::FormatWrite, vec![".".into()]),
        ],
    )
    .await?;
assert!(report.all_passed());

// Freeze idle at $0/hr; wake on demand.
runner.freeze_workspace("ruff-dev-1").await?;
runner.wake_workspace("ruff-dev-1").await?;

// Tear everything down idempotently.
runner.destroy_all().await?;
# Ok(())
# }
```

## Domain Model

| Type | Purpose |
| --- | --- |
| `RuffMode` | `Check` / `FormatCheck` / `FormatWrite` subcommand selection |
| `RuffWorkspaceSpec` | `workspace_id`, `workdir`, `template`, `vcpus`, `mem_mib`, `env_vars` + builder/validation |
| `RuffSweepSpec` | `sweep_id`, `mode`, `paths`, `select`, `ignore`, `fix`, `unsafe_fixes`, `output_json`, `config_path`, `cwd`, `env`, `timeout_secs` |
| `build_ruff_command(mode, paths, select, ignore, fix, unsafe, json, config)` | renders `ruff check`/`ruff format [flags] paths` with safe POSIX quoting |
| `RuffSweepOutcome` | `sweep_id`, `mode`, `workspace_id`, `sandbox_id`, `exit_code`, `stdout`, `stderr`, `duration_ms` |
| `RuffFanoutReport` | `checkpoint_id`, `outcomes`, `passed`, `failed` + `retally()`/`all_passed()` |
| `RuffWorkspaceSnapshot` | `workspace_id`, `checkpoint_id`, `cache_key` for CoW dedup |
| `RuffWorkspace` | live workspace handle with `is_ready()` / `env_pairs()` |
| `derive_cache_key(files)` | deterministic FNV-1a content key for warm-snapshot reuse |

## Tests

```bash
# 126 offline unit tests (no network required)
cargo test --test unit_test

# 2 live end-to-end tests against a real ChronoVM microVM
CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
```

The live tests install a tiny `/usr/local/bin/ruff` executable shim inside the
`coding-agent` template before exercising `run_sweep` and
`fanout_sweeps_cow`, verifying exit 0, `.trim()`-checked stdout, freeze/wake,
`destroy_all`, and idempotent unknown destroy.

## License

MIT