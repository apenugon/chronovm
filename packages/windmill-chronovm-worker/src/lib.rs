//! Pure-Rust community adapter crate for
//! [Windmill](https://github.com/windmill-labs/windmill)
//! (Apache-2.0): run untrusted Windmill scripts and parallel AI-agent flow
//! steps inside isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVMs on
//! ChronoVM — hardware-isolated script execution, Merkle CoW flow-state
//! checkpoints with parallel N-way branch fanout (up to 32 vCPU), and `$0/hr`
//! human-approval suspension.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create, exec
//!   (sentinel-framed exit codes), base64 file R/W, Merkle CoW checkpoint,
//!   fork, sleep, wake, idempotent destroy, and destroy-all teardown.
//! - **[`ChronoVmClient`]**: the thin Bearer-auth HTTP transport wrapper
//!   (zero OpenSSL via `rustls-tls`).
//! - **[`WindmillKvmWorker`] trait / [`ChronoVmWindmillWorker`]**: the script
//!   & AI-agent flow lifecycle — `provision_worker`, `put_script`,
//!   `get_artifact`, `execute_job` (POSIX `export` env + cwd, language-aware
//!   interpreter invocation), `snapshot_flow_state`, `fanout_flow_branches`
//!   (N parallel CoW branches from isolated engine clones, each registered on
//!   BOTH the parent engine and the parent domain tracker map),
//!   `suspend_for_approval` at `$0/hr`, `resume_after_approval`,
//!   `teardown_worker`, `teardown_all`.
//! - **[`WindmillScriptLanguage`] / [`WindmillWorkerSpec`] / [`WindmillJobSpec`]
//!   / [`WindmillJobResult`] / [`FlowCheckpoint`] / [`FlowBranchReport`] /
//!   [`WindmillWorker`]**: structured job, checkpoint, and fanout data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use windmill_chronovm_worker::{
//!     ChronoVmWindmillWorker, WindmillKvmWorker, WindmillWorkerSpec,
//!     WindmillWorkerReason, WindmillJobSpec, WindmillScriptLanguage,
//!     FlowCheckpoint,
//! };
//!
//! # async fn example() -> Result<(), windmill_chronovm_worker::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"windmill-worker","purpose":"workflows"}'
//! let worker = ChronoVmWindmillWorker::from_api_key("cvm_trk_demo_key")?;
//!
//! // Provision a hardware-isolated Windmill script worker.
//! let w = worker
//!     .provision_worker(
//!         &WindmillWorkerSpec::new("windmill-scripts-1", "/workspace")
//!             .with_reason(WindmillWorkerReason::UntrustedScript)
//!             .with_env("WINDMILL_WORKSPACE", "main"),
//!     )
//!     .await?;
//! assert!(!w.sandbox_id.is_empty());
//!
//! // Put a Python script into the microVM (base64 transport).
//! let script_path = worker
//!     .put_script(
//!         "windmill-scripts-1",
//!         Some("/workspace/report.py"),
//!         b"print('windmill-ok')\n",
//!     )
//!     .await?;
//!
//! // Execute a job (POSIX env + cwd honored).
//! let result = worker
//!     .execute_job(
//!         "windmill-scripts-1",
//!         &WindmillJobSpec::new("report", WindmillScriptLanguage::Python, "echo windmill-ok")
//!             .with_cwd("/workspace")
//!             .with_env("WINDMILL_JOB", "remote-kvm")
//!             .with_timeout(120),
//!     )
//!     .await?;
//! assert!(result.is_success());
//! let _ = script_path;
//!
//! // Get an artifact back out.
//! worker
//!     .put_script("windmill-scripts-1", Some("/workspace/out.txt"), b"done")
//!     .await?;
//! let bytes = worker
//!     .get_artifact("windmill-scripts-1", "/workspace/out.txt")
//!     .await?;
//! assert_eq!(bytes, b"done");
//!
//! // Flow-state snapshot (Merkle CoW) with a dedup cache key.
//! let ckpt: FlowCheckpoint = worker
//!     .snapshot_flow_state("windmill-scripts-1", "after-report")
//!     .await?;
//!
//! // Fan out two parallel CoW flow branches.
//! let report = worker
//!     .fanout_flow_branches(
//!         "windmill-scripts-1",
//!         &ckpt,
//!         &[
//!             WindmillJobSpec::new("branch-a", WindmillScriptLanguage::Bash, "echo branch-a-ok"),
//!             WindmillJobSpec::new("branch-b", WindmillScriptLanguage::Bash, "echo branch-b-ok"),
//!         ],
//!     )
//!     .await?;
//! assert_eq!(report.results.len(), 2);
//!
//! // Suspend awaiting human approval at $0/hr, then resume.
//! worker.suspend_for_approval("windmill-scripts-1").await?;
//! worker.resume_after_approval("windmill-scripts-1").await?;
//!
//! // Tear everything down idempotently.
//! worker.teardown_worker("windmill-scripts-1").await?;
//! worker.teardown_all().await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod worker;

pub use client::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export,
    build_mkdir_script, build_read_file_script, build_wrapped_command, build_write_file_script,
    decode_base64_lenient, encode_base64, extract_checkpoint_id, extract_exit_code,
    is_timeout_exit, map_status_error, map_transport_error, shell_quote, ChronoVmClient,
    ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DaemonCreate, DaemonExec,
    ExecOutcome, ExecRequestPayload, ExecResponse, API_KEY_ENV, BASE_URL_ENV, CMD_DONE_PREFIX,
    DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, DEFAULT_WORKDIR,
    EXIT_SENTINEL_PREFIX, MAX_FANOUT_WIDTH, UNKNOWN_EXIT_CODE, WORKDIR_ENV,
};

pub use engine::ChronoVmEngine;

pub use error::{Error, ErrorKind};

pub use worker::{
    derive_cache_key, ChronoVmWindmillWorker, FlowBranchReport, FlowCheckpoint,
    WindmillJobResult, WindmillJobSpec, WindmillKvmWorker, WindmillScriptLanguage,
    WindmillWorker, WindmillWorkerReason, WindmillWorkerSpec, DEFAULT_WINDMILL_WORKDIR,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> WindmillWorkerReason = || WindmillWorkerReason::IdleCostFreeze;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_worker_reason_variants() {
        assert_eq!(
            WindmillWorkerReason::ParallelCoWFanout.as_str(),
            "parallel_cow_fanout"
        );
        assert_eq!(WindmillWorkerReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
    }

    #[test]
    fn test_worker_spec_defaults() {
        let spec = WindmillWorkerSpec::new("worker-1", "/workspace");
        assert_eq!(spec.base_template, DEFAULT_TEMPLATE);
        assert_eq!(spec.vcpus, DEFAULT_VCPUS);
        assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn test_job_spec_defaults() {
        let job = WindmillJobSpec::new("report", WindmillScriptLanguage::Python, "echo hi");
        assert_eq!(job.workspace, "main");
        assert!(job.cwd.is_none());
        assert!(job.env.is_empty());
        assert_eq!(job.timeout_secs, 300);
        assert!(job.validate().is_ok());
    }

    #[test]
    fn test_default_template_is_coding_agent() {
        assert_eq!(DEFAULT_TEMPLATE, "coding-agent");
    }

    #[test]
    fn test_max_fanout_width() {
        assert_eq!(MAX_FANOUT_WIDTH, 32);
    }

    #[test]
    fn test_derive_cache_key_deterministic() {
        let k1 = derive_cache_key(&[("a.py", b"x".as_slice())]);
        let k2 = derive_cache_key(&[("a.py", b"x".as_slice())]);
        let k3 = derive_cache_key(&[("a.py", b"y".as_slice())]);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
    }
}