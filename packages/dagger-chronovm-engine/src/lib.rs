//! Pure-Rust community adapter crate for [Dagger](https://github.com/dagger/dagger)
//! (Apache-2.0): execute Dagger pipeline steps and parallel agent container-use
//! environments inside isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVMs on
//! ChronoVM — hardware-isolated CI/CD execution, Merkle CoW layer checkpoints
//! with parallel N-way step/agent fanout (up to 32 vCPU), and `$0/hr` idle
//! freeze.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create, exec
//!   (sentinel-framed exit codes), base64 file R/W, Merkle CoW layer
//!   checkpoint, fork, sleep, wake, idempotent destroy, and destroy-all
//!   teardown.
//! - **[`ChronoVmClient`]**: the thin Bearer-auth HTTP transport wrapper
//!   (zero OpenSSL via `rustls-tls`).
//! - **[`DaggerKvmEngine`] trait / [`ChronoVmDaggerEngine`]**: the pipeline &
//!   agent-environment lifecycle — `create_env`, `import_file`, `export_file`,
//!   `run_step` (POSIX `export` env + cwd), `checkpoint_layer`,
//!   `fanout_steps_cow` (N parallel CoW branches from isolated engine clones,
//!   each registered on BOTH the parent engine and the parent domain tracker
//!   map), `pause_env` at `$0/hr`, `resume_env`, `destroy_env`, `destroy_all`.
//! - **[`DaggerEnvSpec`] / [`PipelineStep`] / [`LayerCheckpoint`] /
//!   [`StepResult`] / [`PipelineFanoutReport`] / [`DaggerEnv`]**: structured
//!   pipeline, checkpoint, and fanout data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use dagger_chronovm_engine::{
//!     ChronoVmDaggerEngine, DaggerKvmEngine, DaggerEnvSpec, DaggerEnvReason,
//!     PipelineStep, LayerCheckpoint,
//! };
//!
//! # async fn example() -> Result<(), dagger_chronovm_engine::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"dagger-engine","purpose":"ci-cd"}'
//! let engine = ChronoVmDaggerEngine::from_api_key("cvm_trk_demo_key")?;
//!
//! // Create a hardware-isolated pipeline environment.
//! let env = engine
//!     .create_env(
//!         &DaggerEnvSpec::new("dagger-ci-1", "/workspace")
//!             .with_reason(DaggerEnvReason::ParallelCoWFanout)
//!             .with_env("CI", "true"),
//!     )
//!     .await?;
//! assert!(!env.sandbox_id.is_empty());
//!
//! // Import a file into the microVM (base64 transport).
//! engine
//!     .import_file("dagger-ci-1", "/workspace/Dagger.json", b"{\"pipeline\":\"ci\"}")
//!     .await?;
//!
//! // Run a pipeline step (POSIX env + cwd honored).
//! let result = engine
//!     .run_step(
//!         "dagger-ci-1",
//!         &PipelineStep::new("build", "cargo build --release")
//!             .with_cwd("/workspace")
//!             .with_env("CARGO_TERM_COLOR", "never")
//!             .with_timeout(300),
//!     )
//!     .await?;
//! assert!(result.is_success());
//!
//! // Export a file back out.
//! let bytes = engine
//!     .export_file("dagger-ci-1", "/workspace/Dagger.json")
//!     .await?;
//! assert_eq!(bytes, b"{\"pipeline\":\"ci\"}");
//!
//! // Layer checkpoint (Merkle CoW) with a dedup cache key.
//! let ckpt: LayerCheckpoint = engine
//!     .checkpoint_layer("dagger-ci-1", "after-build")
//!     .await?;
//!
//! // Fan out two parallel CoW branches running steps concurrently.
//! let report = engine
//!     .fanout_steps_cow(
//!         "dagger-ci-1",
//!         &ckpt,
//!         &[
//!             PipelineStep::new("test-a", "cargo test"),
//!             PipelineStep::new("test-b", "cargo clippy"),
//!         ],
//!     )
//!     .await?;
//! assert_eq!(report.results.len(), 2);
//!
//! // Pause the idle environment at $0/hr, then resume it.
//! engine.pause_env("dagger-ci-1").await?;
//! engine.resume_env("dagger-ci-1").await?;
//!
//! // Tear everything down idempotently.
//! engine.destroy_env("dagger-ci-1").await?;
//! engine.destroy_all().await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod pipeline;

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

pub use pipeline::{
    derive_cache_key, ChronoVmDaggerEngine, DaggerEnv, DaggerEnvReason, DaggerEnvSpec,
    DaggerKvmEngine, LayerCheckpoint, PipelineFanoutReport, PipelineStep, StepResult,
    DEFAULT_DAGGER_WORKDIR,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> DaggerEnvReason = || DaggerEnvReason::IdleCostFreeze;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_env_reason_variants() {
        assert_eq!(
            DaggerEnvReason::ParallelCoWFanout.as_str(),
            "parallel_cow_fanout"
        );
        assert_eq!(DaggerEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
    }

    #[test]
    fn test_env_spec_defaults() {
        let spec = DaggerEnvSpec::new("env-1", "/workspace");
        assert_eq!(spec.base_template, DEFAULT_TEMPLATE);
        assert_eq!(spec.vcpus, DEFAULT_VCPUS);
        assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn test_step_defaults() {
        let step = PipelineStep::new("build", "cargo build");
        assert!(step.cwd.is_none());
        assert!(step.env.is_empty());
        assert!(step.timeout_secs.is_none());
        assert!(step.validate().is_ok());
    }

    #[test]
    fn test_max_fanout_width() {
        assert_eq!(MAX_FANOUT_WIDTH, 32);
    }

    #[test]
    fn test_derive_cache_key_deterministic() {
        let k1 = derive_cache_key(&[("a.rs", b"x".as_slice())]);
        let k2 = derive_cache_key(&[("a.rs", b"x".as_slice())]);
        let k3 = derive_cache_key(&[("a.rs", b"y".as_slice())]);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
    }
}