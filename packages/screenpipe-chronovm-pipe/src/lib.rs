//! Pure-Rust community adapter crate for
//! [Screenpipe](https://github.com/screenpipe/screenpipe) (MIT): offload
//! untrusted Screenpipe community pipes, browser actions, and parallel agent
//! verification workflows into isolated bare-metal AMD Zen 5 Linux 6.12 KVM
//! microVMs on ChronoVM — hardware-isolated pipe execution, JSON context
//! sync, Merkle CoW pipe-state checkpoints with parallel CoW variant fanout,
//! and `$0/hr` sleep between pipe triggers.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create, exec
//!   (sentinel-framed exit codes), base64 file R/W, Merkle CoW checkpoint,
//!   fork, sleep, wake, idempotent destroy, and destroy-all teardown.
//! - **[`ChronoVmClient`]**: the thin Bearer-auth HTTP transport wrapper
//!   (zero OpenSSL via `rustls-tls`).
//! - **[`ScreenpipeKvmBackend`] trait / [`ChronoVmScreenpipeBackend`]**: the
//!   pipe lifecycle — `provision_pipe_vm`, `sync_context_json`,
//!   `read_pipe_output`, `execute_pipe` (POSIX `export` env + cwd),
//!   `snapshot_pipe_state`, `fanout_pipe_variants_cow` (N parallel CoW
//!   forks from isolated engine clones, each registered on BOTH the parent
//!   engine and the parent domain tracker map), `sleep_between_triggers` at
//!   `$0/hr`, `wake_for_trigger`, `destroy_pipe_vm`, `destroy_all`.
//! - **[`PipeTrustPolicy`] / [`PipeOffloadDecision`] / [`PipeContextPayload`]
//!   / [`PipeRunSpec`] / [`PipeRunOutcome`] / [`PipeSwarmReport`] /
//!   [`PipeCheckpoint`] / [`ScreenpipePipeVm`]**: structured policy, context,
//!   run, checkpoint, and fanout data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use screenpipe_chronovm_pipe::{
//!     ChronoVmScreenpipeBackend, ScreenpipeKvmBackend, PipeContextPayload,
//!     PipeRunSpec, PipeSwarmReport, PipeTrustPolicy,
//! };
//!
//! # async fn example() -> Result<(), screenpipe_chronovm_pipe::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"screenpipe-pipe","purpose":"pipes"}'
//! let backend = ChronoVmScreenpipeBackend::from_api_key("cvm_trk_demo_key")?;
//!
//! // Decide: should this community pipe run locally or on ChronoVM?
//! let policy = PipeTrustPolicy::default_for_community_pipes();
//! let decision = policy.decide(
//!     true,           // untrusted community pipe
//!     false,          // no network actions
//!     false,          // no browser actions
//!     0,              // burst frame count
//! );
//! assert!(decision.should_offload());
//!
//! // Provision a hardware-isolated pipe VM.
//! let vm = backend
//!     .provision_pipe_vm("community-pipe-1", "/workspace", &policy)
//!     .await?;
//! assert!(!vm.sandbox_id.is_empty());
//!
//! // Sync a JSON context payload (OCR frames, transcripts, app info).
//! let context = PipeContextPayload::new()
//!     .with_ocr_frames(vec!["Hello world".to_string()])
//!     .with_transcript_chunks(vec!["discussion about APIs".to_string()])
//!     .with_app_name("Firefox")
//!     .with_window_title("docs.rs");
//! backend
//!     .sync_context_json("community-pipe-1", &context)
//!     .await?;
//!
//! // Execute a pipe command (POSIX env + cwd honored).
//! let outcome = backend
//!     .execute_pipe(
//!         "community-pipe-1",
//!         &PipeRunSpec::new("extract-text", "echo hello-from-pipe")
//!             .with_timeout(60),
//!     )
//!     .await?;
//! assert_eq!(outcome.exit_code, 0);
//!
//! // Read output files back.
//! backend
//!     .execute_pipe(
//!         "community-pipe-1",
//!         &PipeRunSpec::new("write-out", "echo done > /workspace/output.txt"),
//!     )
//!     .await?;
//! let bytes = backend
//!     .read_pipe_output("community-pipe-1", "/workspace/output.txt")
//!     .await?;
//! assert_eq!(bytes, b"done\n");
//!
//! // Snapshot the pipe state (Merkle CoW).
//! let ckpt = backend
//!     .snapshot_pipe_state("community-pipe-1", "after-init")
//!     .await?;
//!
//! // Fan out two parallel CoW variants.
//! let report: PipeSwarmReport = backend
//!     .fanout_pipe_variants_cow(
//!         "community-pipe-1",
//!         &ckpt,
//!         &[
//!             PipeRunSpec::new("variant-a", "echo variant-a-ok"),
//!             PipeRunSpec::new("variant-b", "echo variant-b-ok"),
//!         ],
//!     )
//!     .await?;
//! assert_eq!(report.outcomes.len(), 2);
//!
//! // Sleep between pipe triggers at $0/hr, then wake for the next trigger.
//! backend.sleep_between_triggers("community-pipe-1").await?;
//! backend.wake_for_trigger("community-pipe-1").await?;
//!
//! // Tear everything down idempotently.
//! backend.destroy_all().await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod pipe;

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

pub use pipe::{
    derive_context_hash, ChronoVmScreenpipeBackend, PipeCheckpoint, PipeContextPayload,
    PipeOffloadDecision, PipeRunOutcome, PipeRunSpec, PipeSwarmReport, PipeTrustPolicy,
    ScreenpipeKvmBackend, ScreenpipePipeVm, DEFAULT_SCREENPIPE_WORKDIR,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> PipeOffloadDecision = || PipeOffloadDecision::RunLocal;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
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
    fn test_derive_context_hash_deterministic() {
        let p1 = PipeContextPayload::new().with_app_name("Firefox");
        let p2 = PipeContextPayload::new().with_app_name("Firefox");
        let p3 = PipeContextPayload::new().with_app_name("Chrome");
        assert_eq!(derive_context_hash(&p1), derive_context_hash(&p2));
        assert_ne!(derive_context_hash(&p1), derive_context_hash(&p3));
    }

    #[test]
    fn test_screenpipe_workdir_default() {
        assert_eq!(DEFAULT_SCREENPIPE_WORKDIR, "/workspace");
    }
}