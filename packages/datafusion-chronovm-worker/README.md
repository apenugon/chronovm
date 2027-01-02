# datafusion-chronovm-worker

**Pure-Rust community adapter crate for [apache/datafusion](https://github.com/apache/datafusion)** (extensible SQL query execution framework written in Rust & Apache Arrow): stage Parquet/CSV datasets once inside an isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVM, snapshot the warm dataset workspace via Merkle CoW, fan out parallel `datafusion-cli` SQL benchmark / TPC-H / untrusted-agent analytics queries up to 32 vCPU **without re-staging per query**, and freeze warm workspaces at `$0/hr` between runs.

## Overview

Every DataFusion benchmark leg re-downloads TPC-H data, re-registers Parquet/CSV tables, and re-warms the Arrow memory pool — per query, per experiment branch. This crate gives you:

- **Hardware isolation**: every workspace is a real KVM microVM — untrusted-agent analytics queries and heavy TPC-H scans never touch your host.
- **Warm once, fork many**: stage datasets once, capture a Merkle CoW checkpoint of the warm dataset workspace in ~7 ms, then fan out N parallel `datafusion-cli -f ... --format ...` benchmark / TPC-H / ad-hoc queries in ~11 ms each (up to 32 vCPU Pro burst) — each fork is copy-on-write, so the staged data is never mutated.
- **`$0/hr` freezing**: idle warm dataset workspaces sleep at zero cost between query runs and wake in milliseconds.
- **`DataFusionKvmWorker` trait / `ChronoVmDataFusionWorker`**: `provision_workspace`, `sync_sql_file`, `read_workspace_file`, `run_query` (POSIX `export` env + cwd + `datafusion-cli -f ... --format ...` rendering), `snapshot_dataset_workspace`, `fanout_queries_cow` (N parallel CoW branches from isolated engine clones via `clone_for_parallel()`, each registered on **both** the parent engine and the parent domain tracker map), `freeze_workspace`, `wake_workspace`, `destroy_workspace`, `destroy_all`.
- **`ChronoVmEngine` + `ChronoVmClient` helpers**: the Edge REST machinery — sentinel-framed exit codes (`__DATAFUSION_CVM_EXIT__:`), base64 file transport, idempotent destroy (404 = success), `rustls-tls` (zero OpenSSL), `#![forbid(unsafe_code)]`, zero `.unwrap()`/`.expect()` in `src/`.

## Quickstart

### Zero-Signup Trial Key (~7 ms)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"sql-bench","purpose":"query-fanout"}'
```

Returns a `cvm_trk_*` key good for ~30+ real KVM microVM runs (24h TTL, `$0.25` credit, 1 concurrent 2-vCPU/2-GiB VM).

### Installation

```toml
[dependencies]
datafusion-chronovm-worker = { git = "https://github.com/apenugon/chronovm", package = "datafusion-chronovm-worker" }
tokio = { version = "1", features = ["full"] }
```

### Run DataFusion Queries in a Warm MicroVM

```rust,no_run
use datafusion_chronovm_worker::{
    ChronoVmDataFusionWorker, DataFusionFormat, DataFusionKvmWorker, DataFusionQuerySpec,
    DataFusionWorkspaceSpec,
};

# async fn example() -> Result<(), datafusion_chronovm_worker::Error> {
let worker = ChronoVmDataFusionWorker::from_api_key("cvm_trk_demo_key")?;

// Provision a warm dataset workspace microVM (template defaults to "coding-agent").
let ws = worker
    .provision_workspace(&DataFusionWorkspaceSpec::new("sql-dev-1", "/workspace/data"))
    .await?;

// Sync a TPC-H query file into the microVM.
worker
    .sync_sql_file("sql-dev-1", "/workspace/data/q1.sql", "SELECT count(*) FROM 'lineitem.parquet';")
    .await?;

// Run a benchmark query (rendered with safe POSIX quoting).
let outcome = worker
    .run_query(
        "sql-dev-1",
        &DataFusionQuerySpec::new("q1-run", "datafusion-cli", "/workspace/data/q1.sql")
            .with_output_format(DataFusionFormat::Parquet)
            .with_timeout(900),
    )
    .await?;
assert!(outcome.is_success());

// Snapshot the warm dataset workspace, then fan out the query matrix.
let snap = worker.snapshot_dataset_workspace("sql-dev-1", "after-warm").await?;
let report = worker
    .fanout_queries_cow(
        "sql-dev-1",
        &snap,
        &[
            DataFusionQuerySpec::new("tpch-q5", "datafusion-cli", "/workspace/data/q5.sql")
                .with_output_format(DataFusionFormat::Parquet),
            DataFusionQuerySpec::new("adhoc-csv", "datafusion-cli", "/workspace/data/adhoc.sql")
                .with_output_format(DataFusionFormat::Csv),
        ],
    )
    .await?;
assert!(report.all_passed());

// Freeze at $0/hr while the queries run elsewhere.
worker.freeze_workspace("sql-dev-1").await?;
worker.destroy_all().await?;
# Ok(())
# }
```

## Domain Types

| Type | Purpose |
| --- | --- |
| `DataFusionWorkspaceSpec` | workspace_id, data_dir, workdir, template (default `coding-agent`), vcpus, mem_mib, env vars |
| `DataFusionQuerySpec` | query_id, runner_cmd, sql_file, output_format, batch_size, mem_pool_mb, max_rows, cwd, env, timeout |
| `build_datafusion_command` | POSIX-quoted `datafusion-cli -f ... --format ...` rendering |
| `DataFusionFormat` | `Table` · `Csv` · `Json` · `NdJson` · `Parquet` |
| `DataFusionQueryOutcome` | Per-query exit code, stdout/stderr, duration, sandbox/workspace ids |
| `DataFusionFanoutReport` | Aggregated CoW fanout report with `all_passed()` + `retally()` |
| `DataFusionWorkspaceSnapshot` | Merkle CoW checkpoint + dedup cache key |
| `DataFusionKvmWorker` / `ChronoVmDataFusionWorker` | The worker lifecycle trait and ChronoVM backend |
| `ChronoVmEngine` / `ChronoVmClient` | Edge REST engine (exec, base64 R/W, checkpoint, fork, sleep/wake, destroy) |

## Testing

```bash
# Unit tests (no network required)
cargo test

# Live E2E against a real ChronoVM microVM (needs CHRONOVM_API_KEY)
CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
```

The live tests install a tiny `/usr/local/bin/datafusion-cli` shim inside the `coding-agent` microVM that echoes `datafusion-ok:` on stdout and writes an artifact file read back via `read_workspace_file`, then verify exit 0, 2× CoW fanout, freeze/wake, `destroy_all`, and idempotent unknown destroy.

## License

Apache-2.0