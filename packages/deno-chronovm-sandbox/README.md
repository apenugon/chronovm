# deno-chronovm-sandbox

**Pure-Rust community adapter crate for [denoland/deno](https://github.com/denoland/deno)** (modern Rust runtime for TypeScript, JavaScript, and WebAssembly): escalate untrusted Deno scripts, FFI/npm/subprocess workloads, and parallel `deno test` shards into hardware-isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVMs, with warm `DENO_DIR` Merkle CoW snapshots up to 32 vCPU and `$0/hr` idle freeze.

## Overview

Every untrusted Deno script can demand network, file, env, subprocess, and FFI access — and every `deno test` shard re-resolves remote modules from a cold `DENO_DIR`. This crate gives you:

- **Hardware isolation**: every workspace is a real KVM microVM — untrusted scripts, FFI/npm/subprocess workloads, and contributor PRs never touch your host.
- **Least-privilege permissions per job**: `DenoPermissionSet` renders `--allow-net` / `--allow-read` / `--allow-write` / `--allow-env` / `--allow-run` / `--allow-ffi` flags with safe POSIX quoting for `deno run/test/check/bench`.
- **Warm once, fork many**: populate `DENO_DIR` in a single microVM, capture a Merkle CoW checkpoint in ~7 ms, then fan out N parallel `deno test` shards / `deno bench` jobs (up to 32 vCPU Pro burst) in ~11 ms each — each fork is copy-on-write, so the warm cache is never mutated.
- **`$0/hr` freezing**: idle warm `DENO_DIR` VMs sleep at zero cost between shard runs and wake in milliseconds.
- **`DenoKvmSandbox` trait / `ChronoVmDenoSandbox`**: `provision_workspace`, `sync_deno_json`, `read_workspace_file`, `run_job` (POSIX `export` env + cwd + `deno` rendering), `snapshot_deno_dir`, `fanout_jobs_cow` (N parallel CoW branches from isolated engine clones via `clone_for_parallel()`, each registered on **both** the parent engine and the parent domain tracker map), `freeze_workspace`, `wake_workspace`, `destroy_workspace`, `destroy_all`.
- **`ChronoVmEngine` + `ChronoVmClient` helpers**: the Edge REST machinery — sentinel-framed exit codes (`__DENO_CVM_EXIT__:`), base64 file transport, idempotent destroy (404 = success), `rustls-tls` (zero OpenSSL), `#![forbid(unsafe_code)]`, zero `.unwrap()`/`.expect()` in `src/`.

## Quickstart

### Zero-Signup Trial Key (~7 ms)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"deno-jobs","purpose":"test-shards"}'
```

Returns a `cvm_trk_*` key good for ~30+ real KVM microVM runs (24h TTL, `$0.25` credit, 1 concurrent 2-vCPU/2-GiB VM).

### Installation

```toml
[dependencies]
deno-chronovm-sandbox = { git = "https://github.com/apenugon/chronovm", package = "deno-chronovm-sandbox" }
tokio = { version = "1", features = ["full"] }
```

### Run an Untrusted Deno Script and Fan Out Test Shards

```rust,no_run
use deno_chronovm_sandbox::{
    ChronoVmDenoSandbox, DenoJobSpec, DenoPermissionSet, DenoKvmSandbox, DenoSubcommand,
    DenoWorkspaceSpec,
};

# async fn example() -> Result<(), deno_chronovm_sandbox::Error> {
let sandbox = ChronoVmDenoSandbox::from_api_key("cvm_trk_demo_key")?;

// Provision a warm sandbox workspace microVM (template defaults to "coding-agent").
let ws = sandbox
    .provision_workspace(&DenoWorkspaceSpec::new("deno-dev-1", "/workspace"))
    .await?;

// Sync the project's deno.json into the microVM.
sandbox
    .sync_deno_json("deno-dev-1", r#"{"tasks":{"test":"deno test"}}"#)
    .await?;

// Run an untrusted entrypoint with least-privilege permissions.
let outcome = sandbox
    .run_job(
        "deno-dev-1",
        &DenoJobSpec::new("run-main", DenoSubcommand::Run, "main.ts")
            .with_permissions(
                DenoPermissionSet::none()
                    .with_read(vec!["/workspace".to_string()])
                    .with_net(vec!["deno.land".to_string()]),
            )
            .with_timeout(120),
    )
    .await?;
assert!(outcome.is_success());

// Snapshot the warm DENO_DIR cache, then fan out test shards.
let snap = sandbox.snapshot_deno_dir("deno-dev-1", "after-warm").await?;
let report = sandbox
    .fanout_jobs_cow(
        "deno-dev-1",
        &snap,
        &[
            DenoJobSpec::new("shard-a", DenoSubcommand::Test, "test_a.ts"),
            DenoJobSpec::new("shard-b", DenoSubcommand::Test, "test_b.ts"),
        ],
    )
    .await?;
assert!(report.all_passed());

// Freeze at $0/hr while the shards run elsewhere.
sandbox.freeze_workspace("deno-dev-1").await?;
sandbox.destroy_all().await?;
# Ok(())
# }
```

## Domain Types

| Type | Purpose |
| --- | --- |
| `DenoWorkspaceSpec` | Workspace id, workdir, template (default `coding-agent`), vcpus, mem_mib, env vars |
| `DenoJobSpec` | job_id, subcommand, runner_cmd, entrypoint, permissions, args, config_path, cwd, env, timeout |
| `build_deno_command` | POSIX-quoted `deno run/test/check/bench` rendering with permission flags |
| `DenoSubcommand` | `Run` · `Test` · `Check` · `Bench` |
| `DenoPermissionSet` | allow_net / allow_read / allow_write / allow_env lists + allow_run / allow_ffi bools |
| `DenoJobOutcome` | Per-job exit code, stdout/stderr, duration, sandbox/workspace ids |
| `DenoFanoutReport` | Aggregated CoW fanout report with `all_passed()` + `retally()` |
| `DenoWorkspaceSnapshot` | Merkle CoW checkpoint + dedup cache key |
| `DenoKvmSandbox` / `ChronoVmDenoSandbox` | The sandbox lifecycle trait and ChronoVM backend |
| `ChronoVmEngine` / `ChronoVmClient` | Edge REST engine (exec, base64 R/W, checkpoint, fork, sleep/wake, destroy) |

## Testing

```bash
# Unit tests (no network required)
cargo test

# Live E2E against a real ChronoVM microVM (needs CHRONOVM_API_KEY)
CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
```

The live tests install a tiny `/usr/local/bin/deno` shim inside the `coding-agent` microVM that echoes `deno-ok:` on stdout and writes an artifact file read back via `read_workspace_file`, then verify exit 0, `.trim()`-checked stdout, 2× CoW fanout, freeze/wake, `destroy_all`, and idempotent unknown destroy.

## License

MIT