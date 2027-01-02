# xerj-chronovm-indexer

Pure-Rust community indexer crate for [XERJ](https://github.com/xerj-org/xerj)
(Apache-2.0): an AI search engine and MCP server for bots and agents (one Rust
binary — BM25 + kNN + hybrid, `/__memory`). This crate isolates untrusted
repository cloning, BM25/kNN/hybrid auto-indexing, `/__memory` agentic memory,
and reference-coding verification inside hardware-isolated Linux 6.12 KVM
microVMs on ChronoVM with Merkle CoW index snapshots and `$0/hr` idle sleep.

## Overview

- **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create,
  exec (sentinel-framed exit codes via `__XERJ_CVM_EXIT__`), base64 file R/W,
  Merkle CoW checkpoint, fork (registered!), sleep, wake, idempotent destroy,
  and destroy-all teardown.
- **[`XerjSandboxIndexer`] / [`ChronoVmXerjIndexer`]**: XERJ's corpus
  lifecycle — `prepare_corpus`, `ingest_document`, `read_document`,
  `run_index_command`, `write_memory`, `read_memory`, `snapshot_index`,
  `fork_query_worker`, `sleep_corpus`, `wake_corpus`, `destroy_corpus`.
- **[`IndexMode`]**: `Bm25`, `Knn`, `Hybrid`.
- **[`CorpusSpec`]**: corpus identity + resources, with validation
  (non-empty name, absolute workspace dir, positive vcpus/mem).
- **[`MemoryEntry`]**: `/__memory` agentic memory persisted under
  `/workspace/__memory/<namespace>/<key>` with path-traversal-safe keys.
- **[`IndexSnapshot`]**: Merkle CoW index snapshot receipts.

## Quick Start

### Zero-signup trial key

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"xerj-indexer","purpose":"eval"}'
```

Returns a `cvm_trk_*` API key good for 24h / ~30+ KVM microVM runs.

### Basic indexing

```rust
use xerj_chronovm_indexer::{
    ChronoVmXerjIndexer, CorpusSpec, IndexMode, MemoryEntry, XerjSandboxIndexer,
};

# async fn example() -> Result<(), xerj_chronovm_indexer::Error> {
// Provision an isolated KVM microVM corpus.
let indexer = ChronoVmXerjIndexer::from_api_key("cvm_trk_...")?;
let spec = CorpusSpec::new("my-repo").with_mode(IndexMode::Hybrid);
indexer.prepare_corpus(&spec).await?;

// Ingest documents from an untrusted repo clone.
indexer
    .ingest_document("my-repo", "/workspace/docs/guide.md", b"# Guide")
    .await?;

// Run an index-build command.
let out = indexer
    .run_index_command("my-repo", "echo indexed", Some("/workspace"), Some(30))
    .await?;
assert!(out.is_success());

// Persist a /__memory agentic memory entry.
let entry = MemoryEntry::new("repo-my-repo", "last-scan", "/workspace");
indexer.write_memory("my-repo", &entry).await?;
let mem = indexer.read_memory("my-repo", &entry).await?;
assert_eq!(mem, "/workspace");

// Capture a Merkle CoW index snapshot and fork a query worker.
let snap = indexer.snapshot_index("my-repo").await?;
indexer.fork_query_worker(&snap, "my-query-worker").await?;

// Park idle corpora at $0/hr.
indexer.sleep_corpus("my-repo").await?;
indexer.wake_corpus("my-repo").await?;

// Tear everything down idempotently.
indexer.destroy_corpus("my-repo").await?;
indexer.destroy_corpus("my-query-worker").await?;
indexer.destroy_corpus("never-existed").await?;  // idempotent
indexer.engine().destroy_all_sandboxes().await?;
# Ok(())
# }
```

## Isolated KVM Repo Auto-Indexing

Each corpus runs in its own Linux 6.12 KVM microVM:

1. **`prepare_corpus`** provisions a fresh microVM (2 vCPU / 2 GiB by default)
   and creates `/workspace/__memory/` for agentic memory.
2. **`ingest_document`** / **`read_document`** round-trip files through base64
   with `mkdir -p "$(dirname ...)"` and ASCII-whitespace-stripping decode.
3. **`run_index_command`** executes BM25/kNN/hybrid index builds inside the
   corpus with optional `cwd` and wall-clock timeout (POSIX `timeout` wraps the
   whole `cd && cmd` pipeline in `sh -c` so `cd` builtin never tries to exec).
4. **`write_memory`** / **`read_memory`** persist `/__memory` entries as plain
   files under `/workspace/__memory/<namespace>/<key>` with path-traversal-safe
   keys (no `..`, no `/`, no NUL).
5. **`snapshot_index`** captures a Merkle CoW checkpoint (~7.44 ms) for
   provenance and cheap query-worker forks.
6. **`fork_query_worker`** replays an index snapshot into a fresh registered
   query microVM (~11.45 ms CoW fork). Both created AND forked names are
   registered in `ChronoVmEngine` so `destroy_all_sandboxes` tears everything
   down.
7. **`sleep_corpus`** / **`wake_corpus`** park idle corpora at `$0/hr`.
8. **`destroy_corpus`** is idempotent (404 = success).

## `/__memory` Merkle CoW Snapshots & Query-Worker Forks

XERJ's `/__memory` agentic memory is persisted as plain files inside the KVM
microVM under `/workspace/__memory/<namespace>/<key>`. A Merkle CoW checkpoint
captures the entire corpus state (index + memory + workspace files) in ~7.44
ms, and forking a query worker from that checkpoint takes ~11.45 ms (copy-on-
write, zero copy of unchanged pages).

This means you can:

- Snapshot a corpus after each indexing session for provenance.
- Fork multiple query workers from the same snapshot (each fork is isolated).
- Sleep idle corpora at `$0/hr` and wake them on demand.

## `$0/hr` Idle Sleep

When a corpus is idle (no indexing or querying), call `sleep_corpus` to hibernate
it at `$0/hr`. The microVM's state is checkpointed and the compute resources are
released. When you need it again, `wake_corpus` restores it from the checkpoint
in ~100 ms.

## Zero-Signup Trial Key (Curl)

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"xerj-indexer","purpose":"eval"}'
```

Response:

```json
{
  "api_key": "cvm_trk_...",
  "expires_at": "2027-01-03T05:00:00Z",
  "tier": "trial"
}
```

## MCP Endpoint

XERJ exposes a Streamable HTTP MCP server at `https://chronovm.com/mcp` with
17 tools, 7 prompts, 39 resources, and 2 URI templates. Zero-signup tools work
without an API key:

- `mint_agent_trial_key` (instant `$0.25` live KVM key!)
- `submit_feedback`
- `playground_swarm_merge`
- `playground_wasm_erp`
- `agent_swarm_cost_calculator`
- `get_pricing_and_pro_upgrade`

Claude Code:
```bash
claude mcp add --transport http chronovm https://chronovm.com/mcp
```

OpenAI Codex CLI:
```bash
codex mcp add chronovm --url https://chronovm.com/mcp
```

Gemini CLI:
```bash
gemini extensions install https://github.com/apenugon/chronovm
```

## Live E2E Tests

The crate ships two `#[ignore]` live E2E tests that run against the real
ChronoVM Edge (require a `CHRONOVM_API_KEY`):

```bash
export CHRONOVM_API_KEY="cvm_trk_..."
cargo test -- --ignored --test-threads=1
```

- **`test_full_corpus_lifecycle`**: prepare -> ingest -> read -> write_memory
  -> read_memory -> run_index_command -> snapshot -> fork_query_worker ->
  read_memory on fork -> sleep -> wake -> destroy + idempotent destroy.
- **`test_idempotent_destroy_and_memory_validation`**: idempotent destroy on
  unknown corpus + memory path-traversal rejection on a live corpus.

## Constraints

- **Language policy**: Pure Rust ONLY (`#![forbid(unsafe_code)]`, zero OpenSSL,
  zero `unwrap()` in `src/`).
- **Dependencies**: `reqwest` with `default-features = false, features =
  ["json", "rustls-tls"]`, `tokio`, `async-trait`, `serde`, `serde_json`,
  `thiserror`, `base64`, `tracing`.

## License

Apache-2.0

## Links

- [XERJ](https://github.com/xerj-org/xerj) — AI search engine + MCP server
- [ChronoVM](https://chronovm.com) — Bare-metal Linux KVM microVM cloud
- [Repository](https://github.com/apenugon/chronovm) — ChronoVM monorepo
