//! Pure-Rust community worker crate for [Fulling](https://github.com/FullAgent/fulling)
//! (MIT): untrusted document-ingestion, spreadsheet/SQL extraction, and
//! scheduled data-agent jobs executed inside hardware-isolated Linux 6.12
//! KVM microVMs on ChronoVM with Merkle CoW snapshot provenance and `$0/hr`
//! sleep between scheduled runs.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create,
//!   exec (sentinel-framed exit codes), base64 file R/W, Merkle CoW
//!   checkpoint, fork (registered!), sleep, wake, idempotent destroy, and
//!   destroy-all teardown.
//! - **[`FullingJobWorker`] / [`ChronoVmFullingWorker`]**: Fulling's
//!   data-agent job lifecycle — `prepare_worker`, `upload_artifact`,
//!   `download_artifact`, `run_job` (with policy enforcement and
//!   provenance checkpoint capture), `fork_from_checkpoint`,
//!   `hibernate_worker`, `resume_worker`, `cancel_and_destroy`.
//! - **[`JobPolicy`]**: `ReadOnlyQuery` (uploads rejected),
//!   `WorkspaceIngest`, `ScheduledRefresh`.
//! - **[`JobReceipt`]**: provenance receipts with `JobStatus`, exit code,
//!   clean stdout/stderr, and the optional Merkle CoW `checkpoint_id`.
//!
//! # Example
//!
//! ```rust,no_run
//! use fulling_chronovm_worker::{
//!     ChronoVmFullingWorker, ChronoVmEngine, FullingJobWorker, JobPolicy,
//!     JobSpec, JobStatus,
//! };
//!
//! # async fn example() -> Result<(), fulling_chronovm_worker::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"fulling-worker","purpose":"eval"}'
//! let engine = ChronoVmEngine::from_api_key("cvm_trk_demo_key")?;
//! let worker = ChronoVmFullingWorker::arc(engine);
//!
//! // Provision an isolated KVM microVM worker.
//! worker.prepare_worker("nightly-etl").await?;
//!
//! // Upload an ingestion artifact.
//! worker
//!     .upload_artifact("nightly-etl", "/workspace/input.csv", b"a,b\n1,2\n")
//!     .await?;
//!
//! // Run a job with provenance checkpoint capture.
//! let spec = JobSpec {
//!     job_id: "job-42".to_string(),
//!     command: "python3 ingest.py --input /workspace/input.csv".to_string(),
//!     cwd: Some("/workspace".to_string()),
//!     timeout_secs: Some(300),
//!     policy: JobPolicy::WorkspaceIngest,
//!     capture_checkpoint: true,
//! };
//! let receipt = worker.run_job("nightly-etl", &spec).await?;
//! assert!(receipt.is_success());
//! assert_eq!(receipt.status, JobStatus::Checkpointed);
//!
//! // Fork a replay worker from the provenance checkpoint.
//! if let Some(ckpt) = &receipt.checkpoint_id {
//!     worker.fork_from_checkpoint(ckpt, "nightly-etl-replay").await?;
//! }
//!
//! // Park idle scheduled workers at $0/hr between weekly refreshes.
//! worker.hibernate_worker("nightly-etl").await?;
//! worker.resume_worker("nightly-etl").await?;
//!
//! // Tear everything down idempotently.
//! worker.cancel_and_destroy("nightly-etl").await?;
//! worker.cancel_and_destroy("nightly-etl-replay").await?;
//! worker.engine().destroy_all_sandboxes().await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod worker;

pub use client::{
    build_command_with_timeout, build_mkdir_script, build_read_file_script,
    build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, shell_quote, ChronoVmConfig,
    CreateSandboxRequest, CreateSandboxResponse, DaemonCreate, DaemonExec, ExecOutcome,
    ExecRequestPayload, ExecResponse, API_KEY_ENV, BASE_URL_ENV, CMD_DONE_PREFIX,
    DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
    DEFAULT_WORKSPACE_DIR, EXIT_SENTINEL_PREFIX, UNKNOWN_EXIT_CODE,
};

pub use engine::ChronoVmEngine;

pub use error::{Error, ErrorKind};

pub use worker::{
    ChronoVmFullingWorker, FullingJobWorker, JobPolicy, JobReceipt, JobSpec, JobStatus,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> JobPolicy = || JobPolicy::ReadOnlyQuery;
        let _: fn() -> JobStatus = || JobStatus::Queued;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }
}