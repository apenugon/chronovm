# foundry-chronovm-runner

**Pure-Rust community adapter crate for [foundry-rs/foundry](https://github.com/foundry-rs/foundry)** (blazing-fast Rust Ethereum smart-contract toolchain): compile Solidity contracts and warm `out/` + `cache/` once inside an isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVM, snapshot the warm build cache via Merkle CoW, fan out parallel `forge test` / fuzz / invariant / gas-snapshot shards up to 32 vCPU **without re-compiling per shard**, and freeze warm workspaces at `$0/hr` between runs.

## Overview

Every Foundry CI leg cold-starts `solc` version downloads (svm), recompiles the whole `out/` tree, and re-runs the test suite — per shard, per audit branch. This crate gives you:

- **Hardware isolation**: every workspace is a real KVM microVM — untrusted audits, contributor contracts, and FFI cheatcode jobs (which escape into a host shell) never touch your host.
- **Warm once, fork many**: compile once, capture a Merkle CoW checkpoint of `out/` + `cache/` in ~7 ms, then fan out N parallel `forge test` / fuzz / invariant / coverage / snapshot shards in ~11 ms each (up to 32 vCPU Pro burst) — each fork is copy-on-write, so the warm cache is never mutated.
- **`$0/hr` freezing**: idle warm workspaces sleep at zero cost between shard runs and wake in milliseconds.
- **`FoundryKvmRunner` trait / `ChronoVmFoundryRunner`**: `provision_workspace`, `sync_foundry_toml`, `read_workspace_file`, `run_job` (POSIX `export` env + cwd + `forge test/build/coverage/snapshot` rendering), `snapshot_compiled_workspace`, `fanout_shards_cow` (N parallel CoW branches from isolated engine clones via `clone_for_parallel()`, each registered on **both** the parent engine and the parent domain tracker map), `freeze_workspace`, `wake_workspace`, `destroy_workspace`, `destroy_all`.
- **`ChronoVmEngine` + `ChronoVmClient` helpers**: the Edge REST machinery — sentinel-framed exit codes (`__FOUNDRY_CVM_EXIT__:`), base64 file transport, idempotent destroy (404 = success), `rustls-tls` (zero OpenSSL), `#![forbid(unsafe_code)]`, zero `.unwrap()`/`.expect()` in `src/`.

## Quickstart

### Zero-Signup Trial Key (~7 ms)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"forge-shards","purpose":"test-fanout"}'
```

Returns a `cvm_trk_*` key good for ~30+ real KVM microVM runs (24h TTL, `$0.25` credit, 1 concurrent 2-vCPU/2-GiB VM).

### Installation

```toml
[dependencies]
foundry-chronovm-runner = { git = "https://github.com/apenugon/chronovm", package = "foundry-chronovm-runner" }
tokio = { version = "1", features = ["full"] }
```

### Run Foundry Test Shards in a Warm MicroVM

```rust,no_run
use foundry_chronovm_runner::{
    ChronoVmFoundryRunner, ForgeAction, ForgeJobSpec, FoundryKvmRunner, FoundryWorkspaceSpec,
};

# async fn example() -> Result<(), foundry_chronovm_runner::Error> {
let runner = ChronoVmFoundryRunner::from_api_key("cvm_trk_demo_key")?;

// Provision a warm builder workspace microVM (template defaults to "coding-agent").
let ws = runner
    .provision_workspace(&FoundryWorkspaceSpec::new("foundry-dev-1", "/workspace"))
    .await?;

// Sync the repo's foundry.toml into the microVM.
runner
    .sync_foundry_toml("foundry-dev-1", "[profile.default]\nsrc = \"src\"\ntest = \"test\"\n")
    .await?;

// Compile once to warm out/ + cache/ (rendered with safe POSIX quoting).
runner
    .run_job(
        "foundry-dev-1",
        &ForgeJobSpec::new("build-0", "forge")
            .with_action(ForgeAction::Build)
            .with_timeout(900),
    )
    .await?;

// Run a fuzz test shard with a deterministic seed.
let outcome = runner
    .run_job(
        "foundry-dev-1",
        &ForgeJobSpec::new("test-0", "forge")
            .with_action(ForgeAction::Test)
            .with_match_contract("TokenTest")
            .with_fuzz_runs(256)
            .with_fuzz_seed("seed-1")
            .with_json_output(true),
    )
    .await?;
assert!(outcome.is_success());

// Snapshot the warm compiled workspace, then fan out the shard matrix.
let snap = runner.snapshot_compiled_workspace("foundry-dev-1", "after-warm").await?;
let report = runner
    .fanout_shards_cow(
        "foundry-dev-1",
        &snap,
        &[
            ForgeJobSpec::new("invariant-shard", "forge")
                .with_action(ForgeAction::Test)
                .with_ffi(true),
            ForgeJobSpec::new("gas-shard", "forge")
                .with_action(ForgeAction::Snapshot),
        ],
    )
    .await?;
assert!(report.all_passed());

// Freeze at $0/hr while the shards run elsewhere.
runner.freeze_workspace("foundry-dev-1").await?;
runner.destroy_all().await?;
# Ok(())
# }
```

## Domain Types

| Type | Purpose |
| --- | --- |
| `FoundryWorkspaceSpec` | Workspace id, workdir, template (default `coding-agent`), vcpus, mem_mib, env vars |
| `ForgeJobSpec` | job_id, action, runner_cmd, match_contract, match_test, fuzz_runs, fuzz_seed, ffi, json_output, profile, cwd, env, timeout |
| `build_forge_command` | POSIX-quoted `forge build/test/coverage/snapshot` rendering |
| `ForgeAction` | `Build` · `Test` · `Coverage` · `Snapshot` |
| `ForgeArtifactKind` | Conventional guest artifact paths (`out/`, `cache/`, `lcov.info`, `.gas-snapshot`) |
| `ForgeJobOutcome` | Per-job exit code, stdout/stderr, duration, sandbox/workspace ids |
| `ForgeFanoutReport` | Aggregated CoW fanout report with `all_passed()` + `retally()` |
| `FoundryWorkspaceSnapshot` | Merkle CoW checkpoint + dedup cache key |
| `FoundryKvmRunner` / `ChronoVmFoundryRunner` | The runner lifecycle trait and ChronoVM backend |
| `ChronoVmEngine` / `ChronoVmClient` | Edge REST engine (exec, base64 R/W, checkpoint, fork, sleep/wake, destroy) |

## Testing

```bash
# Unit tests (no network required)
cargo test

# Live E2E against a real ChronoVM microVM (needs CHRONOVM_API_KEY)
CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
```

The live tests install a tiny `/usr/local/bin/forge` shim inside the `coding-agent` microVM that echoes `forge-ok:` on stdout and writes an artifact file read back via `read_workspace_file`, then verify exit 0, 2× CoW fanout, freeze/wake, `destroy_all`, and idempotent unknown destroy.

## License

Apache-2.0