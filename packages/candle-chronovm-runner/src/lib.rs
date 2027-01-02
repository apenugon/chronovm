//! Pure-Rust community adapter crate for [huggingface/candle](https://github.com/huggingface/candle)
//! (minimalist ML framework for Rust): cache model weights/tokenizers once
//! inside an isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVM on ChronoVM,
//! snapshot the warm model workspace once via Merkle CoW, fan out parallel
//! CPU/AVX-512 inference & eval shards up to 32 vCPU via CoW forks, and freeze
//! warm model VMs at `$0/hr` between eval batches.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create, exec
//!   (sentinel-framed exit codes), base64 file R/W, Merkle CoW checkpoint,
//!   fork, sleep, wake, idempotent destroy, and destroy-all teardown.
//! - **[`ChronoVmClient`]**: the thin Bearer-auth HTTP transport wrapper
//!   (zero OpenSSL via `rustls-tls`).
//! - **[`CandleKvmRunner`] trait / [`ChronoVmCandleRunner`]**: the workspace &
//!   job lifecycle — `provision_workspace`, `sync_manifest`,
//!   `read_workspace_file`, `run_job` (POSIX `export` env + cwd +
//!   `candle-infer` rendering), `snapshot_model_workspace`,
//!   `fanout_eval_cow` (N parallel CoW branches from isolated engine clones,
//!   each registered on BOTH the parent engine and the parent domain tracker
//!   map), `freeze_workspace` at `$0/hr`, `wake_workspace`, `destroy_workspace`,
//!   `destroy_all`.
//! - **[`CandleWorkspaceSpec`] / [`CandleJobSpec`] / [`build_candle_command`] /
//!   [`CandleJobOutcome`] / [`CandleEvalReport`] / [`CandleWorkspace`] /
//!   [`CandleWorkspaceSnapshot`] / [`CandleDtype`] / [`CandleEnvReason`]**:
//!   structured workspace, inference/eval job, snapshot, and report data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use candle_chronovm_runner::{
//!     CandleDtype, CandleJobSpec, CandleKvmRunner, CandleWorkspaceSpec,
//!     ChronoVmCandleRunner,
//! };
//!
//! # async fn example() -> Result<(), candle_chronovm_runner::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"candle-runner","purpose":"inference"}'
//! let runner = ChronoVmCandleRunner::from_api_key("cvm_trk_demo_key")?;
//!
//! // Provision a hardware-isolated warm model workspace microVM.
//! let ws = runner
//!     .provision_workspace(
//!         &CandleWorkspaceSpec::new("candle-dev-1", "/workspace")
//!             .with_env("HF_HUB_OFFLINE", "0"),
//!     )
//!     .await?;
//! assert!(!ws.sandbox_id.is_empty());
//!
//! // Sync a model manifest (weights/tokenizer cache list) into the microVM.
//! runner
//!     .sync_manifest(
//!         "candle-dev-1",
//!         r#"{"models":[{"id":"hf-internal-testing/tiny-random-gpt2"}]}"#,
//!     )
//!     .await?;
//!
//! // Run a real inference/eval job (POSIX env + cwd honored).
//! let outcome = runner
//!     .run_job(
//!         "candle-dev-1",
//!         &CandleJobSpec::new(
//!             "infer-0",
//!             "/usr/local/bin/candle-infer",
//!             "hf-internal-testing/tiny-random-gpt2",
//!             "The capital of France is",
//!         )
//!         .with_dtype(CandleDtype::F16)
//!         .with_seed(7)
//!         .with_timeout(300),
//!     )
//!     .await?;
//! assert!(outcome.is_success());
//!
//! // Read a workspace file back out.
//! let bytes = runner
//!     .read_workspace_file("candle-dev-1", "/workspace/models.json")
//!     .await?;
//! assert!(!bytes.is_empty());
//!
//! // Snapshot the warm model workspace (Merkle CoW) with a dedup cache key.
//! let snap = runner
//!     .snapshot_model_workspace("candle-dev-1", "after-cache")
//!     .await?;
//!
//! // Fan out two parallel CoW branches running Candle concurrently.
//! let report = runner
//!     .fanout_eval_cow(
//!         "candle-dev-1",
//!         &snap,
//!         &[
//!             CandleJobSpec::new(
//!                 "eval-gsm8k",
//!                 "/usr/local/bin/candle-infer",
//!                 "hf-internal-testing/tiny-random-gpt2",
//!                 "Question: 2 + 2?",
//!             )
//!             .with_dtype(CandleDtype::Q8_0),
//!             CandleJobSpec::new(
//!                 "eval-hellaswag",
//!                 "/usr/local/bin/candle-infer",
//!                 "hf-internal-testing/tiny-random-gpt2",
//!                 "The team scored a goal when",
//!             ),
//!         ],
//!     )
//!     .await?;
//! assert_eq!(report.outcomes.len(), 2);
//!
//! // Freeze the idle workspace at $0/hr, then wake it.
//! runner.freeze_workspace("candle-dev-1").await?;
//! runner.wake_workspace("candle-dev-1").await?;
//!
//! // Tear everything down idempotently.
//! runner.destroy_workspace("candle-dev-1").await?;
//! runner.destroy_all().await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod candle;
pub mod client;
pub mod engine;
pub mod error;

pub use candle::{
    derive_cache_key, CandleDtype, CandleEnvReason, CandleEvalReport, CandleJobOutcome,
    CandleJobSpec, CandleKvmRunner, CandleWorkspace, CandleWorkspaceSnapshot,
    CandleWorkspaceSpec, ChronoVmCandleRunner, DEFAULT_CANDLE_WORKDIR, MODEL_MANIFEST_RELATIVE,
};

pub use client::{
    build_candle_command, build_command_with_timeout, build_env_and_cwd_command,
    build_env_export, build_mkdir_script, build_read_file_script, build_wrapped_command,
    build_write_file_script, decode_base64_lenient, encode_base64, extract_checkpoint_id,
    extract_exit_code, is_timeout_exit, map_status_error, map_transport_error, shell_quote,
    ChronoVmClient, ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DaemonCreate,
    DaemonExec, ExecOutcome, ExecRequestPayload, ExecResponse, API_KEY_ENV, BASE_URL_ENV,
    CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
    DEFAULT_WORKDIR, EXIT_SENTINEL_PREFIX, MAX_FANOUT_WIDTH, UNKNOWN_EXIT_CODE, WORKDIR_ENV,
};

pub use engine::ChronoVmEngine;

pub use error::{Error, ErrorKind};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> CandleEnvReason = || CandleEnvReason::IdleCostFreeze;
        let _: fn() -> CandleDtype = || CandleDtype::Bf16;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_env_reason_variants() {
        assert_eq!(
            CandleEnvReason::ParallelCoWFanout.as_str(),
            "parallel_cow_fanout"
        );
        assert_eq!(CandleEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
        assert_eq!(
            CandleEnvReason::WeightCacheReuse.as_str(),
            "weight_cache_reuse"
        );
        assert_eq!(
            CandleEnvReason::NativeAvx512Required.as_str(),
            "native_avx512_required"
        );
        assert_eq!(
            CandleEnvReason::ExplicitPolicyOverride.as_str(),
            "explicit_policy_override"
        );
    }

    #[test]
    fn test_dtype_variants() {
        assert_eq!(CandleDtype::F32.as_str(), "F32");
        assert_eq!(CandleDtype::F16.as_str(), "F16");
        assert_eq!(CandleDtype::Bf16.as_str(), "Bf16");
        assert_eq!(CandleDtype::Q4K.as_str(), "Q4K");
        assert_eq!(CandleDtype::Q8_0.as_str(), "Q8_0");
    }

    #[test]
    fn test_workspace_spec_defaults() {
        let spec = CandleWorkspaceSpec::new("env-1", "/workspace");
        assert_eq!(spec.template, DEFAULT_TEMPLATE);
        assert_eq!(spec.vcpus, DEFAULT_VCPUS);
        assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn test_job_spec_defaults() {
        let job = CandleJobSpec::new(
            "j0",
            "/usr/local/bin/candle-infer",
            "hf-internal-testing/tiny-random-gpt2",
            "hi",
        );
        assert_eq!(job.dtype, CandleDtype::F32);
        assert_eq!(job.max_tokens, 32);
        assert!(job.temperature.is_none());
        assert!(job.seed.is_none());
        assert!(job.extra_args.is_empty());
        assert!(job.cwd.is_none());
        assert!(job.env.is_empty());
        assert!(job.timeout_secs.is_none());
        assert!(job.validate().is_ok());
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
        let k1 = derive_cache_key(&[("models.json", b"x".as_slice())]);
        let k2 = derive_cache_key(&[("models.json", b"x".as_slice())]);
        let k3 = derive_cache_key(&[("models.json", b"y".as_slice())]);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
    }
}