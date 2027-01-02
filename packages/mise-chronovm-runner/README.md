# mise-chronovm-runner

**Pure-Rust community adapter crate for [jdx/mise](https://github.com/jdx/mise)** (polyglot dev-tools, env-var & task runner): snapshot a warm `mise.toml` toolchain microVM once on bare-metal AMD Zen 5 Linux 6.12 KVM, fan out parallel `mise run <task>` jobs via Merkle CoW up to 32 vCPU, and freeze warm toolchains at `$0/hr` between runs.

## Overview

Warming polyglot toolchains (node, python, rust, ...) locally is slow and per-project. This crate gives you:

- **Hardware isolation**: every toolchain is a real KVM microVM — untrusted `mise.toml` task definitions and native toolchains never touch your host.
- **Snapshot once, fork many**: warm the toolchain (install + `mise.toml` sync) in a single microVM, capture a Merkle CoW checkpoint in ~7 ms, then fan out N parallel `mise run <task>` branches in ~11 ms each (up to 32 vCPU Pro burst).
- **`$0/hr` freezing**: idle warm toolchains sleep at zero cost between runs and wake in milliseconds.
- **`MiseKvmRunner` trait / `ChronoVmMiseRunner`**: `provision_toolchain`, `sync_mise_toml`, `read_workspace_file`, `run_mise_task` (POSIX `export` env + cwd), `snapshot_toolchain`, `fanout_tasks_cow` (N parallel CoW branches from isolated engine clones, each registered on **both** the parent engine and the parent domain tracker map), `freeze_toolchain`, `wake_toolchain`, `destroy_toolchain`, `destroy_all`.
- **`ChronoVmEngine` + `ChronoVmClient` helpers**: the Edge REST machinery — sentinel-framed exit codes, base64 file transport, idempotent destroy (404 = success), `rustls-tls` (zero OpenSSL), `#![forbid(unsafe_code)]`.

## Quickstart

### Zero-Signup Trial Key (~7 ms)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"mise-runner","purpose":"dev-tools"}'
```

Returns a `cvm_trk_*` key good for ~30+ real KVM microVM runs (24h TTL, `$0.25` credit, 1 concurrent 2-vCPU/2-GiB VM).

### Installation

```toml
[dependencies]
mise-chronovm-runner = { git = "https://github.com/apenugon/chronovm", package = "mise-chronovm-runner" }
tokio = { version = "1", features = ["full"] }
```

### Run `mise run` Tasks in a Warm Toolchain MicroVM

```rust,no_run
use mise_chronovm_runner::{
    ChronoVmMiseRunner, MiseKvmRunner, MiseToolchainSpec, MiseTaskSpec,
};

# async fn example() -> Result<(), mise_chronovm_runner::Error> {
let runner = ChronoVmMiseRunner::from_api_key("cvm_trk_demo_key")?;

// Provision a warm toolchain microVM (template defaults to "coding-agent").
let tc = runner
    .provision_toolchain(
        &MiseToolchainSpec::new("mise-dev-1", "/workspace")
            .with_tool("node", "22")
            .with_tool("python", "3.12"),
    )
    .await?;

// Sync the rendered mise.toml ([tools] pins) into the microVM.
runner
    .sync_mise_toml(
        "mise-dev-1",
        &MiseToolchainSpec::new("mise-dev-1", "/workspace").with_tool("node", "22"),
    )
    .await?;

// Run a task: renders to `cd '/workspace' && export ... && mise run '<task>' ...`
let outcome = runner
    .run_mise_task(
        "mise-dev-1",
        &MiseTaskSpec::new("build").with_args(["--release"]).with_timeout(300),
    )
    .await?;
assert!(outcome.is_success());

// Snapshot the warm toolchain, then fan out parallel CoW task branches.
let snap = runner.snapshot_toolchain("mise-dev-1", "after-build").await?;
let report = runner
    .fanout_tasks_cow(
        "mise-dev-1",
        &snap,
        &[MiseTaskSpec::new("test-a"), MiseTaskSpec::new("test-b")],
    )
    .await?;
assert!(report.all_passed());

// Freeze at $0/hr between runs; wake on demand.
runner.freeze_toolchain("mise-dev-1").await?;
runner.wake_toolchain("mise-dev-1").await?;

// Tear down (idempotent; unknown ids are a no-op).
runner.destroy_all().await?;
# Ok(())
# }
```

## Key Types

| Type | Purpose |
| --- | --- |
| `MiseToolchainSpec` | env_id, workdir, template, vcpus, mem_mib, tool pins, env vars; renders `mise.toml` |
| `MiseTaskSpec` | task_name, args, cwd, env, timeout_secs; renders `mise run <task>` |
| `MiseTaskOutcome` | task_name, env_id, sandbox_id, exit_code, stdout, stderr, duration_ms |
| `MiseToolchainSnapshot` | Merkle CoW checkpoint id + dedup cache key |
| `MiseFanoutReport` | checkpoint_id, per-branch outcomes, passed/failed tallies |
| `MiseToolchain` | live handle: sandbox_id, frozen flag, mise.toml path |
| `ChronoVmEngine` / `ChronoVmClient` | Edge REST transport (Bearer auth, rustls, sentinel exit codes, base64 file I/O) |

## Testing

```bash
cargo clippy --all-targets -- -D warnings   # 0 warnings
cargo test                                   # 112 unit + 7 in-lib + 1 doc test
CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored  # live E2E
```

The live E2E tests install a tiny `/usr/local/bin/mise` shim inside the warm `coding-agent` microVM so real `mise run` commands pass end-to-end (exit 0 + `.trim()` stdout checks) before fanout, freeze/wake, and idempotent destroy.

## License

MIT