//! Pure-Rust community adapter crate for [lancedb/lancedb](https://github.com/lancedb/lancedb)
//! (developer-friendly Rust-native embedded vector database): build and snapshot
//! a warm LanceDB index once inside an isolated bare-metal AMD Zen 5 Linux 6.12
//! KVM microVM on ChronoVM, fan out parallel RAG retrieval / index-benchmarking /
//! agent-evaluation queries via Merkle CoW (up to 32 vCPU) without mutating the
//! baseline Lance dataset, and freeze warm index VMs at `$0/hr` between batches.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create, exec
//!   (sentinel-framed exit codes), base64 file R/W, Merkle CoW checkpoint,
//!   fork, sleep, wake, idempotent destroy, and destroy-all teardown.
//! - **[`ChronoVmClient`]**: the thin Bearer-auth HTTP transport wrapper
//!   (zero OpenSSL via `rustls-tls`).
//! - **[`LanceKvmWorker`] trait / [`ChronoVmLanceWorker`]**: the workspace &
//!   query lifecycle — `provision_workspace`, `sync_seed_config`,
//!   `read_workspace_file`, `run_query` (POSIX `export` env + cwd +
//!   `lance-worker <runner> query --table … --metric … --top-k …` rendering),
//!   `snapshot_index_workspace`, `fanout_queries_cow` (N parallel CoW branches
//!   from isolated engine clones, each registered on BOTH the parent engine and
//!   the parent domain tracker map), `freeze_workspace` at `$0/hr`,
//!   `wake_workspace`, `destroy_workspace`, `destroy_all`.
//! - **[`LanceWorkspaceSpec`] / [`LanceQuerySpec`] / [`build_lance_command`] /
//!   [`LanceQueryOutcome`] / [`LanceFanoutReport`] / [`LanceWorkspace`] /
//!   [`LanceIndexSnapshot`] / [`LanceMetric`] / [`LanceEnvReason`]**: structured
//!   workspace, query, snapshot, and fanout data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use lancedb_chronovm_worker::{
//!     ChronoVmLanceWorker, LanceKvmWorker, LanceMetric, LanceQuerySpec,
//!     LanceWorkspaceSpec,
//! };
//!
//! # async fn example() -> Result<(), lancedb_chronovm_worker::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"lancedb-worker","purpose":"rag-retrieval"}'
//! let worker = ChronoVmLanceWorker::from_api_key("cvm_trk_demo_key")?;
//!
//! // Provision a hardware-isolated warm LanceDB index microVM.
//! let ws = worker
//!     .provision_workspace(
//!         &LanceWorkspaceSpec::new(
//!             "lance-rag-1",
//!             "/workspace/data.lance",
//!             "/workspace",
//!         )
//!         .with_env("CI", "true"),
//!     )
//!     .await?;
//! assert!(!ws.sandbox_id.is_empty());
//!
//! // Sync the seed config into the microVM.
//! worker
//!     .sync_seed_config(
//!         "lance-rag-1",
//!         r#"{"db_uri":"/workspace/data.lance","index":{"type":"ivf_pq"}}"#,
//!     )
//!     .await?;
//!
//! // Run one RAG retrieval query (POSIX env + cwd honored).
//! let outcome = worker
//!     .run_query(
//!         "lance-rag-1",
//!         &LanceQuerySpec::new("q-0", "search", "documents")
//!             .with_metric(LanceMetric::Cosine)
//!             .with_top_k(8)
//!             .with_nprobes(16)
//!             .with_timeout(300),
//!     )
//!     .await?;
//! assert!(outcome.is_success());
//!
//! // Read a workspace file back out.
//! let bytes = worker
//!     .read_workspace_file("lance-rag-1", "/workspace/lance-worker.json")
//!     .await?;
//! assert!(!bytes.is_empty());
//!
//! // Snapshot the warm index (Merkle CoW) with a dedup cache key.
//! let snap = worker
//!     .snapshot_index_workspace("lance-rag-1", "after-index-build")
//!     .await?;
//!
//! // Fan out parallel CoW branches: retrieval, benchmark, agent eval. The
//! // baseline Lance dataset is never mutated because branches are CoW.
//! let report = worker
//!     .fanout_queries_cow(
//!         "lance-rag-1",
//!         &snap,
//!         &[
//!             LanceQuerySpec::new("rag", "search", "documents")
//!                 .with_metric(LanceMetric::Cosine)
//!                 .with_top_k(8),
//!             LanceQuerySpec::new("bench", "benchmark", "documents")
//!                 .with_metric(LanceMetric::L2)
//!                 .with_top_k(64),
//!         ],
//!     )
//!     .await?;
//! assert_eq!(report.outcomes.len(), 2);
//!
//! // Freeze the idle index VM at $0/hr, then wake it.
//! worker.freeze_workspace("lance-rag-1").await?;
//! worker.wake_workspace("lance-rag-1").await?;
//!
//! // Tear everything down idempotently.
//! worker.destroy_workspace("lance-rag-1").await?;
//! worker.destroy_all().await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod lancedb;

pub use client::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export,
    build_lance_command, build_mkdir_script, build_read_file_script, build_wrapped_command,
    build_write_file_script, decode_base64_lenient, encode_base64, extract_checkpoint_id,
    extract_exit_code, is_timeout_exit, map_status_error, map_transport_error, shell_quote,
    ChronoVmClient, ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DaemonCreate,
    DaemonExec, ExecOutcome, ExecRequestPayload, ExecResponse, API_KEY_ENV, BASE_URL_ENV,
    CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
    DEFAULT_WORKDIR, EXIT_SENTINEL_PREFIX, MAX_FANOUT_WIDTH, UNKNOWN_EXIT_CODE, WORKDIR_ENV,
};

pub use engine::ChronoVmEngine;

pub use error::{Error, ErrorKind};

pub use lancedb::{
    derive_cache_key, ChronoVmLanceWorker, LanceEnvReason, LanceFanoutReport, LanceIndexSnapshot,
    LanceKvmWorker, LanceMetric, LanceQueryOutcome, LanceQuerySpec, LanceWorkspace,
    LanceWorkspaceSpec, DEFAULT_LANCE_WORKDIR,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> LanceEnvReason = || LanceEnvReason::IdleCostFreeze;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_env_reason_variants() {
        assert_eq!(
            LanceEnvReason::ParallelCoWFanout.as_str(),
            "parallel_cow_fanout"
        );
        assert_eq!(LanceEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
        assert_eq!(
            LanceEnvReason::UntrustedQueryFilters.as_str(),
            "untrusted_query_filters"
        );
        assert_eq!(
            LanceEnvReason::NativeIndexBuildRequired.as_str(),
            "native_index_build_required"
        );
        assert_eq!(
            LanceEnvReason::ExplicitPolicyOverride.as_str(),
            "explicit_policy_override"
        );
    }

    #[test]
    fn test_metric_variants() {
        assert_eq!(LanceMetric::L2.as_str(), "l2");
        assert_eq!(LanceMetric::Cosine.as_str(), "cosine");
        assert_eq!(LanceMetric::Dot.as_str(), "dot");
        assert_eq!(LanceMetric::all().len(), 3);
    }

    #[test]
    fn test_workspace_spec_defaults() {
        let spec = LanceWorkspaceSpec::new("idx-1", "/workspace/data.lance", "/workspace");
        assert_eq!(spec.template, DEFAULT_TEMPLATE);
        assert_eq!(spec.vcpus, DEFAULT_VCPUS);
        assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn test_query_spec_defaults() {
        let query = LanceQuerySpec::new("q0", "search", "documents");
        assert_eq!(query.metric, LanceMetric::L2);
        assert_eq!(query.top_k, 10);
        assert!(query.filter_sql.is_none());
        assert!(query.nprobes.is_none());
        assert!(query.cwd.is_none());
        assert!(query.env.is_empty());
        assert!(query.timeout_secs.is_none());
        assert!(query.validate().is_ok());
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
        let k1 = derive_cache_key(&[("data.lance", b"x".as_slice())]);
        let k2 = derive_cache_key(&[("data.lance", b"x".as_slice())]);
        let k3 = derive_cache_key(&[("data.lance", b"y".as_slice())]);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
    }
}