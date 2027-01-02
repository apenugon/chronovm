# surrealdb-chronovm-worker

**Pure-Rust community adapter crate for [surrealdb/surrealdb](https://github.com/surrealdb/surrealdb)** (multi-model Rust database for relational, graph, document, and vector AI agent memory): seed and snapshot a warm SurrealDB RocksDB/SurrealKV store once inside an isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVM, fan out parallel isolated SurrealQL migration/graph/vector evals via Merkle CoW forks up to 32 vCPU **without mutating the baseline DB**, and freeze warm DB workspaces at `$0/hr` between runs.

## Overview

Every SurrealDB migration, graph traversal, and vector eval cold start re-seeds tables, re-indexes data, and re-loads the embedded store — per query, per PR. This crate gives you:

- **Hardware isolation**: every DB worker workspace is a real KVM microVM — untrusted AI agent workloads and contributor evals never touch your host.
- **Warm once, fork many**: seed and snapshot the RocksDB/SurrealKV store in a single microVM, capture a Merkle CoW checkpoint in ~7 ms, then fan out N parallel query-eval/migration/graph branches in ~11 ms each (up to 32 vCPU Pro burst) — each fork is copy-on-write, so the warm DB store is never mutated.
- **`$0/hr` freezing**: idle warm-DB VMs sleep at zero cost between eval runs and wake in milliseconds.
- **`SurrealKvmWorker` trait / `ChronoVmSurrealWorker`**: `provision_workspace`, `sync_surql_file`, `read_workspace_file`, `run_query` (POSIX `export` env + cwd + `surreal sql` rendering), `snapshot_db_workspace`, `fanout_queries_cow` (N parallel CoW branches from isolated engine clones via `clone_for_parallel()`, each registered on **both** the parent engine and the parent domain tracker map), `freeze_workspace`, `wake_workspace`, `destroy_workspace`, `destroy_all`.
- **`ChronoVmEngine` + `ChronoVmClient` helpers**: the Edge REST machinery — sentinel-framed exit codes (`__SURREALDB_CVM_EXIT__:`), base64 file transport, idempotent destroy (404 = success), `rustls-tls` (zero OpenSSL), `#![forbid(unsafe_code)]`, zero `.unwrap()`/`.expect()` in `src/`.

## Quickstart

### Zero-Signup Trial Key (~7 ms)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"surrealdb-queries","purpose":"migration-evals"}'
```

Returns a `cvm_trk_*` key good for ~30+ real KVM microVM runs (24h TTL, `$0.25` credit, 1 concurrent 2-vCPU/2-GiB VM).

### Installation

```toml
[dependencies]
surrealdb-chronovm-worker = { git = "https://github.com/apenugon/chronovm", package = "surrealdb-chronovm-worker" }
tokio = { version = "1", features = ["full"] }
```

### Run a SurrealDB Query in a Warm DB MicroVM

```rust,no_run
use surrealdb_chronovm_worker::{
    ChronoVmSurrealWorker, SurrealQuerySpec, SurrealKvmWorker, SurrealStorageMode, SurrealWorkspaceSpec,
};

# async fn example() -> Result<(), surrealdb_chronovm_worker::Error> {
let worker = ChronoVmSurrealWorker::from_api_key("cvm_trk_demo_key")?;

// Provision a warm DB workspace microVM (template defaults to "coding-agent").
let ws = worker
    .provision_workspace(
        &SurrealWorkspaceSpec::new("surreal-dev-1", "test-ns", "test-db", "/workspace")
            .with_storage_mode(SurrealStorageMode::Memory)
    )
    .await?;

// Sync the query's SurrealQL file into the microVM.
worker
    .sync_surql_file("surreal-dev-1", "/workspace/seed.surql", "DEFINE TABLE agent;\nCREATE agent SET name = 'demo';")
    .await?;

// Run a query (rendered with safe POSIX quoting).
let outcome = worker
    .run_query(
        "surreal-dev-1",
        &SurrealQuerySpec::new("seed-0", "surreal", "mem://", "test-ns", "test-db", "/workspace/seed.surql")
            .with_json_output(true)
            .with_timeout(900),
    )
    .await?;
assert!(outcome.is_success());

// Read the query result back out.
let _result = worker
    .read_workspace_file("surreal-dev-1", "/workspace/output.json")
    .await?;

// Snapshot the warm DB workspace, then fan out the query matrix.
let snap = worker.snapshot_db_workspace("surreal-dev-1", "after-seed").await?;
let report = worker
    .fanout_queries_cow(
        "surreal-dev-1",
        &snap,
        &[
            SurrealQuerySpec::new("migration-0", "surreal", "mem://", "test-ns", "test-db", "/workspace/migrate.surql"),
            SurrealQuerySpec::new("graph-eval-0", "surreal", "mem://", "test-ns", "test-db", "/workspace/graph.surql"),
        ],
    )
    .await?;
assert!(report.all_passed());

// Freeze at $0/hr while the matrix runs elsewhere.
worker.freeze_workspace("surreal-dev-1").await?;
worker.destroy_all().await?;
# Ok(())
# }
```

## Domain Types

| Type | Purpose |
| --- | --- |
| `SurrealWorkspaceSpec` | Workspace id, namespace, database, storage mode, workdir, template (default `coding-agent`), vcpus, mem_mib, env vars |
| `SurrealQuerySpec` | job_id, runner_cmd, endpoint, namespace, database, query_file, json_output, cwd, env, timeout |
| `build_surreal_command` | POSIX-quoted `surreal sql --endpoint --namespace --database <query_file>` rendering |
| `SurrealStorageMode` | `Memory` · `RocksDb` · `SurrealKv` |
| `SurrealQueryOutcome` | Per-job exit code, stdout/stderr, duration, sandbox/workspace ids |
| `SurrealFanoutReport` | Aggregated CoW fanout report with `all_passed()` + `retally()` |
| `SurrealWorkspaceSnapshot` | Merkle CoW checkpoint + dedup cache key |
| `SurrealKvmWorker` / `ChronoVmSurrealWorker` | The worker lifecycle trait and ChronoVM backend |
| `ChronoVmEngine` / `ChronoVmClient` | Edge REST engine (exec, base64 R/W, checkpoint, fork, sleep/wake, destroy) |

## Testing

```bash
# Unit tests (no network required)
cargo test

# Live E2E against a real ChronoVM microVM (needs CHRONOVM_API_KEY)
CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
```

The live tests install a tiny `/usr/local/bin/surreal` shim inside the `coding-agent` microVM that echoes `surreal-ok:` on stdout and writes a result file read back via `read_workspace_file`, then verify exit 0, 2× CoW fanout, freeze/wake, `destroy_all`, and idempotent unknown destroy.

## License

Apache-2.0