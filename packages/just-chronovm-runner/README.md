# just-chronovm-runner

**Pure-Rust community adapter crate for [casey/just](https://github.com/casey/just)** (modern command runner): sync a justfile into an isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVM, snapshot the warm workspace once via Merkle CoW, fan out parallel `just <recipe>` runs up to 32 vCPU, and freeze idle workspaces at `$0/hr` between runs.

## Overview

Warming just project workspaces locally is slow and per-branch. This crate gives you:

- **Hardware isolation**: every workspace is a real KVM microVM — untrusted justfile recipes and their shell lines never touch your host.
- **Snapshot once, fork many**: warm the workspace (justfile sync + deps install) in a single microVM, capture a Merkle CoW checkpoint in ~7 ms, then fan out N parallel `just <recipe>` branches in ~11 ms each (up to 32 vCPU Pro burst).
- **`$0/hr` freezing**: idle workspaces sleep at zero cost between runs and wake in milliseconds.
- **`JustKvmRunner` trait / `ChronoVmJustRunner`**: `provision_workspace`, `sync_justfile`, `read_workspace_file`, `run_recipe` (POSIX `export` env + cwd + `just var=val` rendering), `snapshot_workspace`, `fanout_recipes_cow` (N parallel CoW branches from isolated engine clones, each registered on **both** the parent engine and the parent domain tracker map), `freeze_workspace`, `wake_workspace`, `destroy_workspace`, `destroy_all`.
- **`ChronoVmEngine` + `ChronoVmClient` helpers**: the Edge REST machinery — sentinel-framed exit codes (`__JUST_CVM_EXIT__:`), base64 file transport, idempotent destroy (404 = success), `rustls-tls` (zero OpenSSL), `#![forbid(unsafe_code)]`, zero `.unwrap()`/`.expect()` in `src/`.

## Quickstart

### Zero-Signup Trial Key (~7 ms)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"just-runner","purpose":"task-runner"}'
```

Returns a `cvm_trk_*` key good for ~30+ real KVM microVM runs (24h TTL, `$0.25` credit, 1 concurrent 2-vCPU/2-GiB VM).

### Installation

```toml
[dependencies]
just-chronovm-runner = { git = "https://github.com/apenugon/chronovm", package = "just-chronovm-runner" }
tokio = { version = "1", features = ["full"] }
```

### Run `just` Recipes in a Warm Workspace MicroVM

```rust,no_run
use just_chronovm_runner::{
    ChronoVmJustRunner, JustKvmRunner, JustRecipeSpec, JustWorkspaceSpec,
};

# async fn example() -> Result<(), just_chronovm_runner::Error> {
let runner = ChronoVmJustRunner::from_api_key("cvm_trk_demo_key")?;

// Provision a warm workspace microVM (template defaults to "coding-agent").
let ws = runner
    .provision_workspace(
        &JustWorkspaceSpec::new("just-dev-1", "/workspace")
            .with_env("CI", "true"),
    )
    .await?;

// Sync the justfile into the microVM.
runner
    .sync_justfile("just-dev-1", "build:\n    cargo build --release\n")
    .await?;

// Run a recipe with a `just` variable and POSIX env (rendered as
// `just 'target'='release' 'build' '--release'`).
let outcome = runner
    .run_recipe(
        "just-dev-1",
        &JustRecipeSpec::new("build")
            .with_var("target", "release")
            .with_args(["--release"])
            .with_timeout(300),
    )
    .await?;
assert!(outcome.is_success());

// Snapshot the warm workspace (Merkle CoW checkpoint).
let snap = runner.snapshot_workspace("just-dev-1", "after-build").await?;

// Fan out parallel CoW branches — up to 32 concurrent recipes.
let report = runner
    .fanout_recipes_cow(
        "just-dev-1",
        &snap,
        &[
            JustRecipeSpec::new("test-unit"),
            JustRecipeSpec::new("test-integration"),
            JustRecipeSpec::new("lint"),
        ],
    )
    .await?;
assert!(report.all_passed());

// Freeze idle at $0/hr; wake on demand.
runner.freeze_workspace("just-dev-1").await?;
runner.wake_workspace("just-dev-1").await?;

// Tear everything down idempotently.
runner.destroy_all().await?;
# Ok(())
# }
```

## Domain Model

| Type | Purpose |
| --- | --- |
| `JustWorkspaceSpec` | `workspace_id`, `workdir`, `template`, `vcpus`, `mem_mib`, `env_vars` + builder/validation |
| `JustRecipeSpec` | `recipe`, `args`, `vars: Vec<(String, String)>`, `cwd`, `env`, `timeout_secs` |
| `build_just_command(&spec)` | renders `just var=val recipe arg1 arg2` with safe POSIX quoting |
| `JustRecipeOutcome` | `recipe`, `workspace_id`, `sandbox_id`, `exit_code`, `stdout`, `stderr`, `duration_ms` |
| `JustFanoutReport` | `checkpoint_id`, `outcomes`, `passed`, `failed` + `retally()`/`all_passed()` |
| `JustWorkspaceSnapshot` | `workspace_id`, `checkpoint_id`, `cache_key` for CoW dedup |
| `JustWorkspace` | live workspace handle with `is_ready()` / `env_pairs()` |
| `derive_cache_key(files)` | deterministic FNV-1a content key for warm-snapshot reuse |

## Tests

```bash
# 113 offline unit tests (no network required)
cargo test --test unit_test

# 2 live end-to-end tests against a real ChronoVM microVM
CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
```

The live tests install a tiny `/usr/local/bin/just` executable shim inside the
`coding-agent` template before exercising `run_recipe` and
`fanout_recipes_cow`, verifying exit 0, `.trim()`-checked stdout, freeze/wake,
`destroy_all`, and idempotent unknown destroy.

## License

MIT