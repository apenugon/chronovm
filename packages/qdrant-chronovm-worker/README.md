# qdrant-chronovm-worker

**Pure-Rust community adapter crate for [qdrant/qdrant](https://github.com/qdrant/qdrant)** (high-performance Rust vector search engine): seed and snapshot a warm Qdrant collection inside an isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVM, fan out parallel RAG retrieval, quantization benchmark, or agent-evaluation suites via Merkle CoW forks up to 32 vCPU **without mutating the baseline collection**, and freeze warm Qdrant VMs at `$0/hr` between runs.

## Overview

Warming a Qdrant collection locally is slow and per-eval. This crate gives you:

- **Hardware isolation**: every workspace is a real KVM microVM — untrusted RAG corpora and agent-evaluation suites never touch your host.
- **Snapshot once, fork many**: seed the warm collection in a single microVM, capture a Merkle CoW checkpoint in ~7 ms, then fan out N parallel RAG retrieval / quantization / agent-eval branches in ~11 ms each (up to 32 vCPU Pro burst) — each fork is copy-on-write, so the baseline collection is never mutated.
- **`$0/hr` freezing**: idle warm-collection VMs sleep at zero cost between benchmark runs and wake in milliseconds.
- **`QdrantKvmWorker` trait / `ChronoVmQdrantWorker`**: `provision_workspace`, `sync_collection_config`, `read_workspace_file`, `run_bench` (POSIX `export` env + cwd + `qdrant-bench` rendering), `snapshot_collection_workspace`, `fanout_benches_cow` (N parallel CoW branches from isolated engine clones via `clone_for_parallel()`, each registered on **both** the parent engine and the parent domain tracker map), `freeze_workspace`, `wake_workspace`, `destroy_workspace`, `destroy_all`.
- **`ChronoVmEngine` + `ChronoVmClient` helpers**: the Edge REST machinery — sentinel-framed exit codes (`__QDRANT_CVM_EXIT__:`), base64 file transport, idempotent destroy (404 = success), `rustls-tls` (zero OpenSSL), `#![forbid(unsafe_code)]`, zero `.unwrap()`/`.expect()` in `src/`.

## Quickstart

### Zero-Signup Trial Key (~7 ms)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"qdrant-benches","purpose":"retrieval-eval"}'
```

Returns a `cvm_trk_*` key good for ~30+ real KVM microVM runs (24h TTL, `$0.25` credit, 1 concurrent 2-vCPU/2-GiB VM).

### Installation

```toml
[dependencies]
qdrant-chronovm-worker = { git = "https://github.com/apenugon/chronovm", package = "qdrant-chronovm-worker" }
tokio = { version = "1", features = ["full"] }
```

### Run a RAG Retrieval Bench in a Warm Collection MicroVM

```rust,no_run
use qdrant_chronovm_worker::{
    ChronoVmQdrantWorker, QdrantBenchSpec, QdrantDistance, QdrantKvmWorker, QdrantWorkspaceSpec,
};

# async fn example() -> Result<(), qdrant_chronovm_worker::Error> {
let worker = ChronoVmQdrantWorker::from_api_key("cvm_trk_demo_key")?;

// Provision a warm workspace microVM (template defaults to "coding-agent").
let ws = worker
    .provision_workspace(
        &QdrantWorkspaceSpec::new("qdrant-dev-1", "/data/qdrant", "/workspace"),
    )
    .await?;

// Sync the collection config into the microVM.
worker
    .sync_collection_config(
        "qdrant-dev-1",
        r#"{"vectors":{"size":384,"distance":"Cosine"}}"#,
    )
    .await?;

// Run a RAG retrieval bench (rendered with safe POSIX quoting).
let outcome = worker
    .run_bench(
        "qdrant-dev-1",
        &QdrantBenchSpec::new("retrieval-0", "/usr/local/bin/qdrant-bench", "docs")
            .with_distance(QdrantDistance::Cosine)
            .with_top_k(10)
            .with_timeout(300),
    )
    .await?;
assert!(outcome.is_success());

// Snapshot the warm collection, then fan out parallel CoW eval branches.
let snap = worker.snapshot_collection_workspace("qdrant-dev-1", "after-seed").await?;
let report = worker
    .fanout_benches_cow(
        "qdrant-dev-1",
        &snap,
        &[
            QdrantBenchSpec::new("rag-eval", "qdrant-bench", "docs").with_top_k(5),
            QdrantBenchSpec::new("quant-bench", "qdrant-bench", "docs").with_ef_search(128),
        ],
    )
    .await?;
assert!(report.all_passed());

// Freeze the idle workspace at $0/hr, then tear everything down.
worker.freeze_workspace("qdrant-dev-1").await?;
worker.destroy_all().await?;
# Ok(())
# }
```

## Domain Types

| Type | Purpose |
| --- | --- |
| `QdrantDistance` | `Cosine` / `Euclid` / `Dot` / `Manhattan` distance metric |
| `QdrantWorkspaceSpec` | `workspace_id`, `storage_dir`, `workdir`, `template`, `vcpus`, `mem_mib`, `env_vars` |
| `QdrantBenchSpec` | `job_id`, `runner_cmd`, `collection`, `distance`, `vector_dim`, `top_k`, `ef_search`, `filter_json`, `cwd`, `env`, `timeout_secs` |
| `build_qdrant_command` | Safe POSIX-quoted `qdrant-bench` CLI rendering |
| `QdrantBenchOutcome` | `job_id`, `collection`, `workspace_id`, `sandbox_id`, `exit_code`, `stdout`, `stderr`, `duration_ms` |
| `QdrantFanoutReport` | `checkpoint_id`, `outcomes`, `passed`, `failed` |
| `QdrantWorkspace` / `QdrantWorkspaceSnapshot` | Live workspace handle / Merkle CoW snapshot with dedup cache key |
| `QdrantEnvReason` | Why an eval environment runs in a microVM |

## Live E2E Tests

```bash
CHRONOVM_API_KEY=cvm_trk_... cargo test --test live_e2e -- --ignored
```

Both tests install a tiny `/usr/local/bin/qdrant-bench` shim inside the `coding-agent` microVM, then verify the full lifecycle: exit 0 + `.trim()`-checked stdout, 2× CoW fanout, freeze/wake, `destroy_all`, and idempotent unknown destroy.

## License

Apache-2.0