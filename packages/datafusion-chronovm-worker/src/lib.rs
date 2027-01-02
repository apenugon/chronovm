//! Pure-Rust community adapter crate for
//! [apache/datafusion](https://github.com/apache/datafusion) (extensible SQL
//! query execution framework written in Rust & Apache Arrow): stage Parquet/CSV
//! datasets once inside an isolated bare-metal AMD Zen 5 Linux 6.12 KVM
//! microVM on ChronoVM, snapshot the warm dataset workspace via Merkle CoW,
//! fan out parallel `datafusion-cli` SQL benchmark / TPC-H / untrusted-agent
//! analytics queries (up to 32 vCPU) with hardware isolation, and freeze warm
//! workspaces at `$0/hr`.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create, exec
//!   (sentinel-framed exit codes), base64 file R/W, Merkle CoW checkpoint,
//!   fork, sleep, wake, idempotent destroy, and destroy-all teardown.
//! - **[`ChronoVmClient`]**: the thin Bearer-auth HTTP transport wrapper
//!   (zero OpenSSL via `rustls-tls`).
//! - **[`DataFusionKvmWorker`] trait / [`ChronoVmDataFusionWorker`]**: the
//!   workspace & query lifecycle — `provision_workspace`, `sync_sql_file`,
//!   `read_workspace_file`, `run_query` (POSIX `export` env + cwd +
//!   `datafusion-cli -f ... --format ...` rendering),
//!   `snapshot_dataset_workspace`, `fanout_queries_cow` (N parallel CoW
//!   branches from isolated engine clones, each registered on BOTH the parent
//!   engine and the parent domain tracker map), `freeze_workspace` at `$0/hr`,
//!   `wake_workspace`, `destroy_workspace`, `destroy_all`.
//! - **[`DataFusionWorkspaceSpec`] / [`DataFusionQuerySpec`] /
//!   [`build_datafusion_command`] / [`DataFusionQueryOutcome`] /
//!   [`DataFusionFanoutReport`] / [`DataFusionWorkspace`] /
//!   [`DataFusionWorkspaceSnapshot`] / [`DataFusionFormat`] /
//!   [`DataFusionEnvReason`] / [`derive_cache_key`]**: structured workspace,
//!   query, snapshot, and fanout data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use datafusion_chronovm_worker::{
//!     build_datafusion_command, ChronoVmDataFusionWorker, DataFusionFormat, DataFusionKvmWorker,
//!     DataFusionQuerySpec, DataFusionWorkspaceSpec,
//! };
//!
//! # async fn example() -> Result<(), datafusion_chronovm_worker::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"sql-bench","purpose":"query-fanout"}'
//! let worker = ChronoVmDataFusionWorker::from_api_key("cvm_trk_demo_key")?;
//!
//! // Provision a hardware-isolated warm dataset workspace microVM.
//! let ws = worker
//!     .provision_workspace(
//!         &DataFusionWorkspaceSpec::new("sql-dev-1", "/workspace/data").with_env(
//!             "CI",
//!             "true",
//!         ),
//!     )
//!     .await?;
//! assert!(!ws.sandbox_id.is_empty());
//!
//! // Sync a TPC-H query SQL file into the microVM.
//! worker
//!     .sync_sql_file(
//!         "sql-dev-1",
//!         "/workspace/data/q1.sql",
//!         "SELECT count(*) FROM 'lineitem.parquet';",
//!     )
//!     .await?;
//!
//! // Run a benchmark query (POSIX env + cwd honored).
//! let outcome = worker
//!     .run_query(
//!         "sql-dev-1",
//!         &DataFusionQuerySpec::new("q1-run", "datafusion-cli", "/workspace/data/q1.sql")
//!             .with_output_format(DataFusionFormat::Parquet)
//!             .with_max_rows(100)
//!             .with_timeout(300),
//!     )
//!     .await?;
//! assert!(outcome.is_success());
//!
//! // Read a workspace result file back out.
//! let bytes = worker
//!     .read_workspace_file("sql-dev-1", "/workspace/data/q1-result.csv")
//!     .await?;
//! assert!(!bytes.is_empty());
//!
//! // Snapshot the warm dataset workspace (Merkle CoW) with a dedup cache key.
//! let snap = worker
//!     .snapshot_dataset_workspace("sql-dev-1", "after-warm")
//!     .await?;
//!
//! // Fan out parallel CoW branches across the query matrix.
//! let report = worker
//!     .fanout_queries_cow(
//!         "sql-dev-1",
//!         &snap,
//!         &[
//!             DataFusionQuerySpec::new("tpch-q5", "datafusion-cli", "/workspace/data/q5.sql")
//!                 .with_output_format(DataFusionFormat::Parquet),
//!             DataFusionQuerySpec::new("adhoc-csv", "datafusion-cli", "/workspace/data/adhoc.sql")
//!                 .with_output_format(DataFusionFormat::Csv),
//!         ],
//!     )
//!     .await?;
//! assert_eq!(report.outcomes.len(), 2);
//!
//! // Freeze the idle workspace at $0/hr, then wake it.
//! worker.freeze_workspace("sql-dev-1").await?;
//! worker.wake_workspace("sql-dev-1").await?;
//!
//! // Tear everything down idempotently.
//! worker.destroy_workspace("sql-dev-1").await?;
//! worker.destroy_all().await?;
//!
//! // The datafusion-cli rendering is safe for POSIX sh (every token quoted).
//! let cmd = build_datafusion_command(
//!     &DataFusionQuerySpec::new("render-check", "datafusion-cli", "/workspace/data/q1.sql")
//!         .with_output_format(DataFusionFormat::Parquet)
//!         .with_max_rows(50),
//! )?;
//! assert!(cmd.contains("--max-rows 50"));
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod datafusion;
pub mod engine;
pub mod error;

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

pub use datafusion::{
    build_datafusion_command, derive_cache_key, ChronoVmDataFusionWorker, DataFusionEnvReason,
    DataFusionFanoutReport, DataFusionFormat, DataFusionKvmWorker, DataFusionQueryOutcome,
    DataFusionQuerySpec, DataFusionWorkspace, DataFusionWorkspaceSnapshot,
    DataFusionWorkspaceSpec, DEFAULT_DATAFUSION_DATA_DIR, DEFAULT_DATAFUSION_WORKDIR,
};

pub use engine::ChronoVmEngine;

pub use error::{Error, ErrorKind};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> DataFusionEnvReason = || DataFusionEnvReason::IdleCostFreeze;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_env_reason_variants() {
        assert_eq!(DataFusionEnvReason::ParallelCoWFanout.as_str(), "parallel_cow_fanout");
        assert_eq!(DataFusionEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
        assert_eq!(DataFusionEnvReason::UntrustedAgents.as_str(), "untrusted_agents");
        assert_eq!(
            DataFusionEnvReason::ArrowToolchainRequired.as_str(),
            "arrow_toolchain_required"
        );
        assert_eq!(
            DataFusionEnvReason::DedicatedScanCapacity.as_str(),
            "dedicated_scan_capacity"
        );
        assert_eq!(
            DataFusionEnvReason::ExplicitPolicyOverride.as_str(),
            "explicit_policy_override"
        );
    }

    #[test]
    fn test_format_variants() {
        assert_eq!(DataFusionFormat::Table.as_str(), "table");
        assert_eq!(DataFusionFormat::Csv.as_str(), "csv");
        assert_eq!(DataFusionFormat::Json.as_str(), "json");
        assert_eq!(DataFusionFormat::NdJson.as_str(), "ndjson");
        assert_eq!(DataFusionFormat::Parquet.as_str(), "parquet");
        assert_eq!(DataFusionFormat::Parquet.file_extension(), "parquet");
    }

    #[test]
    fn test_workspace_spec_defaults() {
        let spec = DataFusionWorkspaceSpec::new("env-1", "/workspace/data");
        assert_eq!(spec.template, DEFAULT_TEMPLATE);
        assert_eq!(spec.vcpus, DEFAULT_VCPUS);
        assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
        assert_eq!(spec.workdir, "/workspace");
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn test_query_spec_defaults() {
        let query = DataFusionQuerySpec::new("q0", "datafusion-cli", "/workspace/data/q1.sql");
        assert_eq!(query.output_format, DataFusionFormat::Parquet);
        assert!(query.batch_size.is_none());
        assert!(query.mem_pool_mb.is_none());
        assert!(query.max_rows.is_none());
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
        let k1 = derive_cache_key(&[("data.csv", b"x".as_slice())]);
        let k2 = derive_cache_key(&[("data.csv", b"x".as_slice())]);
        let k3 = derive_cache_key(&[("data.csv", b"y".as_slice())]);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
    }
}