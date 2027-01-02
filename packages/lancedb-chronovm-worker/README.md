# lancedb-chronovm-worker

**Pure-Rust community adapter crate for [lancedb/lancedb](https://github.com/lancedb/lancedb)** (developer-friendly Rust-native embedded vector database): build and snapshot a warm LanceDB index once inside an isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVM, fan out parallel RAG retrieval / index-benchmarking / agent-evaluation queries via Merkle CoW up to 32 vCPU without mutating the baseline Lance dataset, and freeze warm index VMs at `$0/hr` between batches.

## Overview

Vector-index work is bursty: you build an index once, then run hundreds of
queries across it. This crate gives you:

- **Hardware isolation**: every workspace is a real KVM microVM — untrusted
  scalar-filter SQL and agent-supplied query parameters never touch your host.
- **Index once, query many**: build the Lance index in a single microVM, capture
  a Merkle CoW checkpoint in ~7 ms, then fan out N parallel `search` /
  `benchmark` / `eval` branches in ~11 ms each (up to 32 vCPU Pro burst).
  Branches are copy-on-write, so **the baseline Lance dataset is never mutated**
  by concurrent fanout queries.
- **`$0/hr` freezing**: idle warm-index VMs sleep at zero cost between benchmark
  batches and wake in milliseconds.
- **`LanceKvmWorker` trait / `ChronoVmLanceWorker`**: `provision_workspace`,
  `sync_seed_config`, `read_workspace_file`, `run_query` (POSIX `export` env +
  cwd + `lance-worker <runner> query --table … --metric … --top-k …` rendering),
  `snapshot_index_workspace`, `fanout_queries_cow` (N parallel CoW branches from
  isolated engine clones, each registered on **both** the parent engine and the
  parent domain tracker map), `freeze_workspace`, `wake_workspace`,
  `destroy_workspace`, `destroy_all`.
- **`ChronoVmEngine` + `ChronoVmClient` helpers**: the Edge REST machinery —
  sentinel-framed exit codes (`__LANCE_CVM_EXIT__:`), base64 file transport,
  idempotent destroy (404 = success), `rustls-tls` (zero OpenSSL),
  `#![forbid(unsafe_code)]`, zero `.unwrap()`/`.expect()` in `src/`.

## Quickstart

### Zero-Signup Trial Key (~7 ms)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"lancedb-worker","purpose":"rag-retrieval"}'
```

Returns a `cvm_trk_*` key good for ~30+ real KVM microVM runs (24h TTL, `$0.25`
credit, 1 concurrent 2-vCPU/2-GiB VM).

### Installation

```toml
[dependencies]
lancedb-chronovm-worker = { git = "https://github.com/apenugon/chronovm", package = "lancedb-chronovm-worker" }
tokio = { version = "1", features = ["full"] }
```

### Parallel RAG Retrieval from a Warm Lance Index

```rust,no_run
use lancedb_chronovm_worker::{
    ChronoVmLanceWorker, LanceKvmWorker, LanceMetric, LanceQuerySpec, LanceWorkspaceSpec,
};

# async fn example() -> Result<(), lancedb_chronovm_worker::Error> {
let worker = ChronoVmLanceWorker::from_api_key("cvm_trk_demo_key")?;

// Provision a warm index microVM (template defaults to "coding-agent").
let ws = worker
    .provision_workspace(&LanceWorkspaceSpec::new(
        "lance-rag-1",
        "/workspace/data.lance",
        "/workspace",
    ))
    .await?;

// Sync the seed config into the microVM.
worker
    .sync_seed_config("lance-rag-1", r#"{"index":{"type":"ivf_pq"}}"#)
    .await?;

// Run one retrieval query.
let outcome = worker
    .run_query(
        "lance-rag-1",
        &LanceQuerySpec::new("q-0", "search", "documents")
            .with_metric(LanceMetric::Cosine)
            .with_top_k(8)
            .with_filter("category = 'physics'")
            .with_nprobes(16)
            .with_timeout(300),
    )
    .await?;
assert!(outcome.is_success());

// Snapshot the warm index (Merkle CoW checkpoint).
let snap = worker
    .snapshot_index_workspace("lance-rag-1", "after-index-build")
    .await?;

// Fan out parallel CoW branches — up to 32 concurrent queries. The baseline
// dataset is untouched because each branch is copy-on-write.
let report = worker
    .fanout_queries_cow(
        "lance-rag-1",
        &snap,
        &[
            LanceQuerySpec::new("rag-a", "search", "documents")
                .with_metric(LanceMetric::Cosine)
                .with_top_k(8),
            LanceQuerySpec::new("rag-b", "search", "documents")
                .with_metric(LanceMetric::Cosine)
                .with_top_k(8)
                .with_filter("category = 'biology'"),
            LanceQuerySpec::new("bench", "benchmark", "documents")
                .with_metric(LanceMetric::L2)
                .with_top_k(64),
        ],
    )
    .await?;
assert!(report.all_passed());

// Freeze idle at $0/hr; wake on demand.
worker.freeze_workspace("lance-rag-1").await?;
worker.wake_workspace("lance-rag-1").await?;

// Tear everything down idempotently.
worker.destroy_all().await?;
# Ok(())
# }
```

## Domain Model

| Type | Purpose |
| --- | --- |
| `LanceMetric` | `L2` / `Cosine` / `Dot` distance-metric selection |
| `LanceEnvReason` | why the workload belongs in a microVM (CoW fanout, native index build, untrusted filters, idle freeze, override) |
| `LanceWorkspaceSpec` | `workspace_id`, `db_uri`, `workdir`, `template`, `vcpus`, `mem_mib`, `env_vars` + builder/validation |
| `LanceQuerySpec` | `query_id`, `runner_cmd`, `table_name`, `metric`, `top_k`, `filter_sql`, `nprobes`, `cwd`, `env`, `timeout_secs` |
| `build_lance_command(spec)` | renders `lance-worker <runner> query --table T --metric M --top-k K [--filter F] [--nprobes N]` with safe POSIX quoting |
| `LanceQueryOutcome` | `query_id`, `table_name`, `workspace_id`, `sandbox_id`, `exit_code`, `stdout`, `stderr`, `duration_ms` |
| `LanceFanoutReport` | `checkpoint_id`, `outcomes`, `passed`, `failed` + `retally()`/`all_passed()` |
| `LanceIndexSnapshot` | `workspace_id`, `checkpoint_id`, `cache_key` for CoW dedup |
| `LanceWorkspace` | live workspace handle with `is_ready()` / `env_pairs()` |
| `derive_cache_key(files)` | deterministic FNV-1a content key for warm-snapshot reuse |

## Fanout & CoW semantics

`fanout_queries_cow` forks one microVM per query from the snapshot checkpoint.
Each fork is created through an isolated `ChronoVmEngine::clone_for_parallel()`
registry, and then registered **twice** so later operations resolve cleanly:

1. on the **parent** `self.state.engine` registry (`register_sandbox`), so
   `exec_in` / `read_file_bytes` / destroy on the branch resolve; and
2. in the **parent domain tracker map** (`track_workspace`), so
   `get_workspace`, `run_query`, `freeze_workspace`, and `destroy_all` see the
   branch.

Because forks are Merkle copy-on-write, all branches share the parent's Lance
dataset pages until a branch writes — the baseline index is read-only from the
fanout's point of view.

## Tests

```bash
# offline unit tests (no network required)
cargo test --test unit_test

# 2 live end-to-end tests against a real ChronoVM microVM
CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
```

The live tests install a tiny `/usr/local/bin/lance-worker` executable shim
inside the `coding-agent` template before exercising `run_query` and
`fanout_queries_cow`, verifying exit 0, `.trim()`-checked stdout, freeze/wake,
`destroy_all`, and idempotent unknown destroy.

## License

Apache-2.0