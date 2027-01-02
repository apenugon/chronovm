# hyperfine-chronovm-bench

Pure-Rust community adapter crate for [sharkdp/hyperfine](https://github.com/sharkdp/hyperfine) —
a command-line benchmarking tool written in Rust.

Stage a build/repo **once** inside a bare-metal AMD Zen 5 Linux 6.12 KVM microVM on
[ChronoVM](https://chronovm.com), snapshot the warm workspace via Merkle CoW, fan out parallel
A/B commit or parameter-sweep `hyperfine` microbenchmark shards (up to 32 vCPU, hardware
isolation, JSON/Markdown/CSV export), and freeze warm benchmark workspaces at `$0/hr`.

## Install

```bash
cargo add hyperfine-chronovm-bench
```

## Quickstart

```rust,no_run
use hyperfine_chronovm_bench::{
    ChronoVmHyperfineBench, HyperfineBenchSpec, HyperfineExportFormat, HyperfineKvmBench,
    HyperfineWorkspaceSpec,
};

# async fn demo() -> Result<(), hyperfine_chronovm_bench::Error> {
// Zero-signup trial key:
//   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//     -H "Content-Type: application/json" \
//     -d '{"agent_name":"hyperfine-bench","purpose":"bench-fanout"}'
let runner = ChronoVmHyperfineBench::from_api_key("cvm_trk_demo_key")?;

// 1. Provision a hardware-isolated benchmark microVM.
runner
    .provision_workspace(&HyperfineWorkspaceSpec::new("hyperfine-bench", "/workspace"))
    .await?;

// 2. Stage your repo (hyperfine's source tree, build artifacts, etc.).
runner
    .sync_bench_script(
        "hyperfine-bench",
        "/workspace/run_bench.sh",
        "#!/bin/sh\n./target/release/microbench --iterations 1000\n",
    )
    .await?;

// 3. Snapshot the warm workspace via Merkle CoW.
let snap = runner
    .snapshot_bench_workspace("hyperfine-bench", "after-warm")
    .await?;

// 4. Fan out parallel hyperfine benchmark shards (A/B commits, parameter sweeps).
let report = runner
    .fanout_benches_cow(
        "hyperfine-bench",
        &snap,
        &[
            HyperfineBenchSpec::new("baseline", "hyperfine", "sleep 0.1")
                .with_export_format(HyperfineExportFormat::Json),
            HyperfineBenchSpec::new("candidate", "hyperfine", "sleep 0.05")
                .with_warmup(2)
                .with_min_runs(10)
                .with_export_format(HyperfineExportFormat::Markdown),
        ],
    )
    .await?;
assert!(report.all_passed());

// 5. Read the exported benchmark results back.
let json_bytes = runner
    .read_export_file("hyperfine-bench", "/workspace/results.json")
    .await?;
assert!(!json_bytes.is_empty());

// 6. Freeze the warm benchmark workspace at $0/hr, wake, tear down.
runner.freeze_workspace("hyperfine-bench").await?;
runner.wake_workspace("hyperfine-bench").await?;
runner.destroy_all().await?;
# Ok(())
# }
```

## Domain model

| Type | Purpose |
|---|---|
| `HyperfineWorkspaceSpec` | Workspace microVM spec: `workspace_id`, `workdir`, `template`, `vcpus`, `mem_mib`, `env_vars` |
| `HyperfineBenchSpec` | One `hyperfine` benchmark job: `bench_id`, `runner_cmd`, `commands`, `warmup_runs`, `min_runs`, `prepare_cmd`, export format/path, `shell_none`, `cwd`, `env`, `timeout_secs` |
| `HyperfineExportFormat` | `Json` (`--export-json`) / `Markdown` (`--export-markdown`) / `Csv` (`--export-csv`) export format |
| `build_hyperfine_command` | Renders `hyperfine --warmup … --min-runs … --export-json … <commands>` with POSIX-safe quoting |
| `HyperfineBenchOutcome` | Per-benchmark result: exit code, stdout/stderr, duration |
| `HyperfineWorkspaceSnapshot` | Merkle CoW checkpoint of the warm benchmark workspace + deterministic dedup cache key |
| `HyperfineFanoutReport` | Aggregated N-way CoW fanout report with `passed`/`failed` tally |
| `HyperfineKvmBench` (trait) / `ChronoVmHyperfineBench` | `provision_workspace`, `sync_bench_script`, `read_export_file`, `run_bench`, `snapshot_bench_workspace`, `fanout_benches_cow`, `freeze_workspace` ($0/hr), `wake_workspace`, `destroy_workspace`, `destroy_all` |
| `ChronoVmEngine` / `ChronoVmClient` | Low-level Edge REST transport: create/exec/checkpoint/fork/sleep/wake/destroy with sentinel exit-code extraction and base64 file I/O |

## Why a microVM?

- **Hardware isolation** — benchmark shards run in a real KVM, not a shared container, so
  timing noise from co-tenants is eliminated.
- **Warm-once, fork-many** — the build/staging step runs once; every subsequent benchmark
  fork (~11 ms) of the Merkle CoW snapshot instead of re-building.
- **$0/hr idle** — warm workspaces sleep when idle and wake on demand.
- **Zero OpenSSL** — `rustls-tls` only, `#![forbid(unsafe_code)]`, no `unsafe` anywhere.

## Testing

```bash
# Unit tests (offline):
cargo test

# Live E2E (needs a CHRONOVM_API_KEY; installs a hyperfine shim in the sandbox):
CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
```

## License

Apache-2.0