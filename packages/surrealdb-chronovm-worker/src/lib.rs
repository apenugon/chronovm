//! Pure-Rust community adapter crate for [surrealdb/surrealdb](https://github.com/surrealdb/surrealdb)
//! (multi-model Rust database for relational, graph, document, and vector AI agent memory):
//! seed and snapshot a warm SurrealDB RocksDB/SurrealKV store once inside an isolated
//! bare-metal AMD Zen 5 Linux 6.12 KVM microVM on ChronoVM, fan out parallel isolated
//! SurrealQL migration/graph/vector evals via Merkle CoW forks up to 32 vCPU without
//! mutating the baseline DB, and freeze warm DB workspaces at `$0/hr`.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create, exec
//!   (sentinel-framed exit codes), base64 file R/W, Merkle CoW checkpoint,
//!   fork, sleep, wake, idempotent destroy, and destroy-all teardown.
//! - **[`ChronoVmClient`]**: the thin Bearer-auth HTTP transport wrapper
//!   (zero OpenSSL via `rustls-tls`).
//! - **[`SurrealKvmWorker`] trait / [`ChronoVmSurrealWorker`]**: the workspace
//!   & query lifecycle — `provision_workspace`, `sync_surql_file`,
//!   `read_workspace_file`, `run_query` (POSIX `export` env + cwd +
//!   `surreal sql` rendering), `snapshot_db_workspace`,
//!   `fanout_queries_cow` (N parallel CoW branches from isolated engine
//!   clones, each registered on BOTH the parent engine and the parent domain
//!   tracker map), `freeze_workspace` at `$0/hr`, `wake_workspace`,
//!   `destroy_workspace`, `destroy_all`.
//! - **[`SurrealWorkspaceSpec`] / [`SurrealQuerySpec`] / [`build_surreal_command`] /
//!   [`SurrealQueryOutcome`] / [`SurrealFanoutReport`] / [`SurrealWorkspace`] /
//!   [`SurrealWorkspaceSnapshot`] / [`SurrealStorageMode`] / [`SurrealEnvReason`] /
//!   [`derive_cache_key`]**: structured workspace, query, snapshot, and
//!   fanout data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use surrealdb_chronovm_worker::{
//!     build_surreal_command, ChronoVmSurrealWorker, SurrealQuerySpec, SurrealKvmWorker,
//!     SurrealStorageMode, SurrealWorkspaceSpec,
//! };
//!
//! # async fn example() -> Result<(), surrealdb_chronovm_worker::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"surrealdb-queries","purpose":"migration-evals"}'
//! let worker = ChronoVmSurrealWorker::from_api_key("cvm_trk_demo_key")?;
//!
//! // Provision a hardware-isolated warm DB workspace microVM.
//! let ws = worker
//!     .provision_workspace(
//!         &SurrealWorkspaceSpec::new("surreal-dev-1", "test-ns", "test-db", "/workspace")
//!             .with_storage_mode(SurrealStorageMode::Memory)
//!             .with_env("CI", "true"),
//!     )
//!     .await?;
//! assert!(!ws.sandbox_id.is_empty());
//!
//! // Sync a SurrealQL query file into the microVM.
//! worker
//!     .sync_surql_file(
//!         "surreal-dev-1",
//!         "/workspace/seed.surql",
//!         "DEFINE TABLE agent;\nCREATE agent SET name = 'demo';",
//!     )
//!     .await?;
//!
//! // Run a query (POSIX env + cwd honored).
//! let outcome = worker
//!     .run_query(
//!         "surreal-dev-1",
//!         &SurrealQuerySpec::new("seed-0", "surreal", "mem://", "test-ns", "test-db", "/workspace/seed.surql")
//!             .with_json_output(true)
//!             .with_timeout(900),
//!     )
//!     .await?;
//! assert!(outcome.is_success());
//!
//! // Read a result file back out.
//! let bytes = worker
//!     .read_workspace_file("surreal-dev-1", "/workspace/output.json")
//!     .await?;
//! assert!(!bytes.is_empty());
//!
//! // Snapshot the warm DB workspace (Merkle CoW) with a dedup cache key.
//! let snap = worker
//!     .snapshot_db_workspace("surreal-dev-1", "after-seed")
//!     .await?;
//!
//! // Fan out parallel CoW branches across the query matrix.
//! let report = worker
//!     .fanout_queries_cow(
//!         "surreal-dev-1",
//!         &snap,
//!         &[
//!             SurrealQuerySpec::new("migration-0", "surreal", "mem://", "test-ns", "test-db", "/workspace/migrate.surql"),
//!             SurrealQuerySpec::new("graph-eval-0", "surreal", "mem://", "test-ns", "test-db", "/workspace/graph.surql"),
//!         ],
//!     )
//!     .await?;
//! assert_eq!(report.outcomes.len(), 2);
//!
//! // Freeze the idle workspace at $0/hr, then wake it.
//! worker.freeze_workspace("surreal-dev-1").await?;
//! worker.wake_workspace("surreal-dev-1").await?;
//!
//! // Tear everything down idempotently.
//! worker.destroy_workspace("surreal-dev-1").await?;
//! worker.destroy_all().await?;
//!
//! // The query CLI rendering is safe for POSIX sh (every token quoted).
//! let cmd = build_surreal_command(
//!     &SurrealQuerySpec::new("render-check", "surreal", "mem://", "ns", "db", "/tmp/q.surql"),
//! )?;
//! assert!(cmd.contains("--namespace 'ns'") || cmd.contains("--namespace ns"));
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod surrealdb;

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

pub use surrealdb::{
    build_surreal_command, derive_cache_key, ChronoVmSurrealWorker, SurrealEnvReason,
    SurrealFanoutReport, SurrealKvmWorker, SurrealQueryOutcome, SurrealQuerySpec,
    SurrealStorageMode, SurrealWorkspace, SurrealWorkspaceSnapshot, SurrealWorkspaceSpec,
    DEFAULT_SURREAL_WORKDIR,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> SurrealEnvReason = || SurrealEnvReason::IdleCostFreeze;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_env_reason_variants() {
        assert_eq!(SurrealEnvReason::ParallelCoWFanout.as_str(), "parallel_cow_fanout");
        assert_eq!(SurrealEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
        assert_eq!(
            SurrealEnvReason::UntrustedAgentWorkloads.as_str(),
            "untrusted_agent_workloads"
        );
        assert_eq!(
            SurrealEnvReason::NativeStorageRequired.as_str(),
            "native_storage_required"
        );
        assert_eq!(
            SurrealEnvReason::ExplicitPolicyOverride.as_str(),
            "explicit_policy_override"
        );
    }

    #[test]
    fn test_storage_mode_variants() {
        assert_eq!(SurrealStorageMode::Memory.as_str(), "memory");
        assert_eq!(SurrealStorageMode::RocksDb.as_str(), "rocksdb");
        assert_eq!(SurrealStorageMode::SurrealKv.as_str(), "surrealkv");
        assert_eq!(SurrealStorageMode::Memory.cli_flag(), "memory");
        assert_eq!(SurrealStorageMode::RocksDb.cli_flag(), "rocksdb");
        assert_eq!(SurrealStorageMode::SurrealKv.cli_flag(), "surrealkv");
    }

    #[test]
    fn test_workspace_spec_defaults() {
        let spec = SurrealWorkspaceSpec::new("env-1", "ns-1", "db-1", "/workspace");
        assert_eq!(spec.template, DEFAULT_TEMPLATE);
        assert_eq!(spec.vcpus, DEFAULT_VCPUS);
        assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn test_query_spec_defaults() {
        let query = SurrealQuerySpec::new("q0", "surreal", "mem://", "ns", "db", "/tmp/q.surql");
        assert!(!query.json_output);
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
        let k1 = derive_cache_key(&[("query.surql", b"CREATE x;".as_slice())]);
        let k2 = derive_cache_key(&[("query.surql", b"CREATE x;".as_slice())]);
        let k3 = derive_cache_key(&[("query.surql", b"CREATE y;".as_slice())]);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
    }
}