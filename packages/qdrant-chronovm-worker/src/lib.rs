//! Pure-Rust community adapter crate for [qdrant/qdrant](https://github.com/qdrant/qdrant)
//! (high-performance Rust vector search engine): seed and snapshot a warm
//! Qdrant collection inside an isolated bare-metal AMD Zen 5 Linux 6.12 KVM
//! microVM on ChronoVM, fan out parallel RAG retrieval, quantization
//! benchmark, or agent-evaluation suites via Merkle CoW forks (up to 32 vCPU)
//! without mutating the baseline collection, and freeze warm Qdrant VMs at
//! `$0/hr` between runs.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create, exec
//!   (sentinel-framed exit codes), base64 file R/W, Merkle CoW checkpoint,
//!   fork, sleep, wake, idempotent destroy, and destroy-all teardown.
//! - **[`ChronoVmClient`]**: the thin Bearer-auth HTTP transport wrapper
//!   (zero OpenSSL via `rustls-tls`).
//! - **[`QdrantKvmWorker`] trait / [`ChronoVmQdrantWorker`]**: the workspace &
//!   bench lifecycle — `provision_workspace`, `sync_collection_config`,
//!   `read_workspace_file`, `run_bench` (POSIX `export` env + cwd +
//!   `qdrant-bench` rendering), `snapshot_collection_workspace`,
//!   `fanout_benches_cow` (N parallel CoW branches from isolated engine clones,
//!   each registered on BOTH the parent engine and the parent domain tracker
//!   map), `freeze_workspace` at `$0/hr`, `wake_workspace`, `destroy_workspace`,
//!   `destroy_all`.
//! - **[`QdrantWorkspaceSpec`] / [`QdrantBenchSpec`] / [`build_qdrant_command`] /
//!   [`QdrantBenchOutcome`] / [`QdrantFanoutReport`] / [`QdrantWorkspace`] /
//!   [`QdrantWorkspaceSnapshot`] / [`QdrantDistance`] / [`QdrantEnvReason`]**:
//!   structured workspace, bench, snapshot, and fanout data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use qdrant_chronovm_worker::{
//!     build_qdrant_command, ChronoVmQdrantWorker, QdrantBenchSpec, QdrantDistance,
//!     QdrantKvmWorker, QdrantWorkspaceSpec,
//! };
//!
//! # async fn example() -> Result<(), qdrant_chronovm_worker::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"qdrant-benches","purpose":"retrieval-eval"}'
//! let worker = ChronoVmQdrantWorker::from_api_key("cvm_trk_demo_key")?;
//!
//! // Provision a hardware-isolated warm collection workspace microVM.
//! let ws = worker
//!     .provision_workspace(
//!         &QdrantWorkspaceSpec::new("qdrant-dev-1", "/data/qdrant", "/workspace")
//!             .with_env("CI", "true"),
//!     )
//!     .await?;
//! assert!(!ws.sandbox_id.is_empty());
//!
//! // Sync a collection config into the microVM.
//! worker
//!     .sync_collection_config(
//!         "qdrant-dev-1",
//!         r#"{"vectors":{"size":384,"distance":"Cosine"}}"#,
//!     )
//!     .await?;
//!
//! // Run a RAG retrieval bench (POSIX env + cwd honored).
//! let outcome = worker
//!     .run_bench(
//!         "qdrant-dev-1",
//!         &QdrantBenchSpec::new("retrieval-0", "/usr/local/bin/qdrant-bench", "docs")
//!             .with_distance(QdrantDistance::Cosine)
//!             .with_vector_dim(384)
//!             .with_top_k(10)
//!             .with_timeout(300),
//!     )
//!     .await?;
//! assert!(outcome.is_success());
//!
//! // Read a workspace file back out.
//! let bytes = worker
//!     .read_workspace_file("qdrant-dev-1", "/workspace/qdrant-collection.json")
//!     .await?;
//! assert!(!bytes.is_empty());
//!
//! // Snapshot the warm workspace (Merkle CoW) with a dedup cache key.
//! let snap = worker
//!     .snapshot_collection_workspace("qdrant-dev-1", "after-seed")
//!     .await?;
//!
//! // Fan out two parallel CoW branches: retrieval + quantization benchmark.
//! let report = worker
//!     .fanout_benches_cow(
//!         "qdrant-dev-1",
//!         &snap,
//!         &[
//!             QdrantBenchSpec::new("rag-eval", "qdrant-bench", "docs")
//!                 .with_top_k(5),
//!             QdrantBenchSpec::new("quant-bench", "qdrant-bench", "docs")
//!                 .with_ef_search(128),
//!         ],
//!     )
//!     .await?;
//! assert_eq!(report.outcomes.len(), 2);
//!
//! // Freeze the idle workspace at $0/hr, then wake it.
//! worker.freeze_workspace("qdrant-dev-1").await?;
//! worker.wake_workspace("qdrant-dev-1").await?;
//!
//! // Tear everything down idempotently.
//! worker.destroy_workspace("qdrant-dev-1").await?;
//! worker.destroy_all().await?;
//!
//! // The bench CLI rendering is safe for POSIX sh (every token quoted).
//! let cmd = build_qdrant_command(
//!     &QdrantBenchSpec::new("render-check", "qdrant-bench", "docs").with_ef_search(64),
//! )?;
//! assert!(cmd.contains("--ef '64'") || cmd.contains("--ef 64"));
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod qdrant;

pub use client::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export, build_mkdir_script,
    build_read_file_script, build_wrapped_command, build_write_file_script, decode_base64_lenient,
    encode_base64, extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error,
    map_transport_error, shell_quote, ChronoVmClient, ChronoVmConfig, CreateSandboxRequest,
    CreateSandboxResponse, DaemonCreate, DaemonExec, ExecOutcome, ExecRequestPayload,
    ExecResponse, API_KEY_ENV, BASE_URL_ENV, CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_MEM_MIB,
    DEFAULT_TEMPLATE, DEFAULT_VCPUS, DEFAULT_WORKDIR, EXIT_SENTINEL_PREFIX, MAX_FANOUT_WIDTH,
    UNKNOWN_EXIT_CODE, WORKDIR_ENV,
};

pub use engine::ChronoVmEngine;

pub use error::{Error, ErrorKind};

pub use qdrant::{
    build_qdrant_command, derive_cache_key, ChronoVmQdrantWorker, QdrantBenchOutcome,
    QdrantBenchSpec, QdrantDistance, QdrantEnvReason, QdrantFanoutReport, QdrantKvmWorker,
    QdrantWorkspace, QdrantWorkspaceSnapshot, QdrantWorkspaceSpec, DEFAULT_QDRANT_WORKDIR,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> QdrantEnvReason = || QdrantEnvReason::IdleCostFreeze;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_env_reason_variants() {
        assert_eq!(QdrantEnvReason::ParallelCoWFanout.as_str(), "parallel_cow_fanout");
        assert_eq!(QdrantEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
        assert_eq!(QdrantEnvReason::UntrustedCorpora.as_str(), "untrusted_corpora");
        assert_eq!(
            QdrantEnvReason::NativeToolchainRequired.as_str(),
            "native_toolchain_required"
        );
        assert_eq!(
            QdrantEnvReason::ExplicitPolicyOverride.as_str(),
            "explicit_policy_override"
        );
    }

    #[test]
    fn test_distance_variants() {
        assert_eq!(QdrantDistance::Cosine.as_str(), "Cosine");
        assert_eq!(QdrantDistance::Euclid.as_str(), "Euclid");
        assert_eq!(QdrantDistance::Dot.as_str(), "Dot");
        assert_eq!(QdrantDistance::Manhattan.as_str(), "Manhattan");
    }

    #[test]
    fn test_workspace_spec_defaults() {
        let spec = QdrantWorkspaceSpec::new("env-1", "/data/qdrant", "/workspace");
        assert_eq!(spec.template, DEFAULT_TEMPLATE);
        assert_eq!(spec.vcpus, DEFAULT_VCPUS);
        assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn test_bench_spec_defaults() {
        let bench = QdrantBenchSpec::new("b0", "qdrant-bench", "docs");
        assert!(bench.ef_search.is_none());
        assert!(bench.filter_json.is_none());
        assert!(bench.cwd.is_none());
        assert!(bench.env.is_empty());
        assert!(bench.timeout_secs.is_none());
        assert_eq!(bench.distance, QdrantDistance::Cosine);
        assert!(bench.validate().is_ok());
    }

    #[test]
    fn test_max_fanout_width() {
        assert_eq!(MAX_FANOUT_WIDTH, 32);
    }

    #[test]
    fn test_default_template_is_real() {
        assert_eq!(DEFAULT_TEMPLATE, "coding-agent");
    }

    #[test]
    fn test_derive_cache_key_deterministic() {
        let k1 = derive_cache_key(&[("qdrant.json", b"x".as_slice())]);
        let k2 = derive_cache_key(&[("qdrant.json", b"x".as_slice())]);
        let k3 = derive_cache_key(&[("qdrant.json", b"y".as_slice())]);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
    }
}