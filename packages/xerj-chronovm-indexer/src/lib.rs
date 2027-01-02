//! Pure-Rust community indexer crate for [XERJ](https://github.com/xerj-org/xerj)
//! (Apache-2.0): an AI search engine and MCP server for bots and agents
//! (one Rust binary — BM25 + kNN + hybrid, `/__memory`). This crate isolates
//! untrusted repository cloning, BM25/kNN/hybrid auto-indexing, `/__memory`
//! agentic memory, and reference-coding verification inside hardware-isolated
//! Linux 6.12 KVM microVMs on ChronoVM with Merkle CoW index snapshots and
//! `$0/hr` idle sleep.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create,
//!   exec (sentinel-framed exit codes), base64 file R/W, Merkle CoW
//!   checkpoint, fork (registered!), sleep, wake, idempotent destroy, and
//!   destroy-all teardown.
//! - **[`XerjSandboxIndexer`] / [`ChronoVmXerjIndexer`]**: XERJ's corpus
//!   lifecycle — `prepare_corpus`, `ingest_document`, `read_document`,
//!   `run_index_command`, `write_memory`, `read_memory`, `snapshot_index`,
//!   `fork_query_worker`, `sleep_corpus`, `wake_corpus`, `destroy_corpus`.
//! - **[`IndexMode`]**: `Bm25`, `Knn`, `Hybrid`.
//! - **[`CorpusSpec`]**: corpus identity + resources, with validation
//!   (non-empty name, absolute workspace dir, positive vcpus/mem).
//! - **[`MemoryEntry`]**: `/__memory` agentic memory persisted under
//!   `/workspace/__memory/<namespace>/<key>` with path-traversal-safe keys.
//! - **[`IndexSnapshot`]**: Merkle CoW index snapshot receipts.
//!
//! # Example
//!
//! ```rust,no_run
//! use xerj_chronovm_indexer::{
//!     ChronoVmXerjIndexer, CorpusSpec, IndexMode, IndexSnapshot,
//!     MemoryEntry, XerjSandboxIndexer,
//! };
//!
//! # async fn example() -> Result<(), xerj_chronovm_indexer::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"xerj-indexer","purpose":"eval"}'
//! let indexer = ChronoVmXerjIndexer::from_api_key("cvm_trk_demo_key")?;
//!
//! // Provision an isolated KVM microVM corpus.
//! let spec = CorpusSpec::new("xerj-repo").with_mode(IndexMode::Hybrid);
//! indexer.prepare_corpus(&spec).await?;
//!
//! // Ingest a document from an untrusted repo clone.
//! indexer
//!     .ingest_document("xerj-repo", "/workspace/docs/guide.md", b"# guide")
//!     .await?;
//! let doc = indexer
//!     .read_document("xerj-repo", "/workspace/docs/guide.md")
//!     .await?;
//! assert_eq!(doc, b"# guide");
//!
//! // Persist a /__memory agentic memory entry.
//! let entry = MemoryEntry::new("repo-xerj", "last-scan", "/workspace");
//! indexer.write_memory("xerj-repo", &entry).await?;
//! let mem = indexer
//!     .read_memory("xerj-repo", &entry)
//!     .await?;
//! assert_eq!(mem, "/workspace");
//!
//! // Run an index-build command inside the corpus.
//! let out = indexer
//!     .run_index_command("xerj-repo", "echo indexed", Some("/workspace"), Some(30))
//!     .await?;
//! assert!(out.is_success());
//!
//! // Capture a Merkle CoW index snapshot and fork a query worker.
//! let snap = indexer.snapshot_index("xerj-repo").await?;
//! indexer.fork_query_worker(&snap, "xerj-query").await?;
//!
//! // Park idle corpora at $0/hr.
//! indexer.sleep_corpus("xerj-repo").await?;
//! indexer.wake_corpus("xerj-repo").await?;
//!
//! // Tear everything down idempotently.
//! indexer.destroy_corpus("xerj-repo").await?;
//! indexer.destroy_corpus("xerj-query").await?;
//! indexer.destroy_corpus("never-existed").await?;
//! indexer.engine().destroy_all_sandboxes().await?;
//! let _ = snap.ckpt_id;
//! let _ = IndexMode::Bm25;
//! let _ = IndexSnapshot {
//!     corpus_name: "x".into(),
//!     sandbox_id: "y".into(),
//!     ckpt_id: "z".into(),
//!     mode: IndexMode::Knn,
//! };
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod indexer;

pub use client::{
    build_command_with_timeout, build_mkdir_script, build_read_file_script,
    build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error,
    map_transport_error, shell_quote, ChronoVmConfig,
    CreateSandboxRequest, CreateSandboxResponse, DaemonCreate, DaemonExec, ExecOutcome,
    ExecRequestPayload, ExecResponse, API_KEY_ENV, BASE_URL_ENV, CMD_DONE_PREFIX,
    DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, DEFAULT_WORKSPACE_DIR,
    EXIT_SENTINEL_PREFIX, MEMORY_RELATIVE_DIR, UNKNOWN_EXIT_CODE,
};

pub use engine::ChronoVmEngine;

pub use error::{Error, ErrorKind};

pub use indexer::{
    ChronoVmXerjIndexer, CorpusRecordForTest, CorpusSpec, CorpusState, IndexMode, IndexSnapshot,
    MemoryEntry, XerjSandboxIndexer,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reexports_compile() {
        let _: fn() -> IndexMode = || IndexMode::Bm25;
        let _: fn() -> CorpusState = || CorpusState::Ready;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let _: fn() -> &'static str = || EXIT_SENTINEL_PREFIX;
        let spec = CorpusSpec::new("demo");
        assert_eq!(spec.name, "demo");
        assert_eq!(spec.mode, IndexMode::Hybrid);
    }
}
