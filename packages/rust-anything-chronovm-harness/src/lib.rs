//! Pure-Rust community differential-testing harness for
//! [Rust Anything](https://github.com/erkamyaman/rust-anything) (MIT):
//! "Check a Rust port against the program it replaces."
//!
//! The harness runs original-program recordings and Rust-port replays
//! side-by-side in identical forked ChronoVM Linux 6.12 KVM microVMs, using
//! Merkle CoW checkpoints and `tokio::task::JoinSet`, then computes exact
//! byte-for-byte parity diffs.
//!
//! # Overview
//!
//! - [`ChronoVmEngine`]: ChronoVM Edge REST create, exec (sentinel-framed
//!   exit codes), base64 file R/W, checkpoint, fork, sleep, wake, and destroy.
//! - [`RustAnythingHarness`] / [`ChronoVmRustAnythingHarness`]: prepare a base
//!   VM, upload/download fixtures, snapshot, run parallel original vs port
//!   replays, sleep/wake, and destroy.
//! - [`ReplayInput`], [`BranchRun`], [`ParityVerdict`], and
//!   [`DifferentialReport`]: exact parity data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use rust_anything_chronovm_harness::{
//!     ChronoVmEngine, ChronoVmRustAnythingHarness, RustAnythingHarness,
//!     ReplayInput, ParityVerdict,
//! };
//!
//! # async fn example() -> Result<(), rust_anything_chronovm_harness::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"rust-anything","purpose":"differential-testing"}'
//! let engine = ChronoVmEngine::from_api_key("cvm_trk_demo_key")?;
//! let harness = ChronoVmRustAnythingHarness::arc(engine);
//!
//! // Prepare the original program + fixtures in one base microVM.
//! harness.prepare_base("rust-anything-base").await?;
//! harness
//!     .upload_fixture("rust-anything-base", "/workspace/input.txt", b"hello parity\n")
//!     .await?;
//! let fixture = harness
//!     .download_fixture("rust-anything-base", "/workspace/input.txt")
//!     .await?;
//! assert_eq!(fixture, b"hello parity\n");
//!
//! // Snapshot once, then fork both branch VMs from the same Merkle CoW checkpoint.
//! let base_ckpt = harness.snapshot_base("rust-anything-base").await?;
//! let report = harness
//!     .run_differential_pair(
//!         &base_ckpt,
//!         "case-1",
//!         "cat /workspace/input.txt",
//!         "cat /workspace/input.txt",
//!     )
//!     .await?;
//! assert!(report.is_match());
//! assert_eq!(report.verdict, ParityVerdict::ExactMatch);
//!
//! // Park the base at $0/hr between porting iterations.
//! harness.sleep_base("rust-anything-base").await?;
//! harness.wake_base("rust-anything-base").await?;
//! harness.destroy_base("rust-anything-base").await?;
//! harness.engine().destroy_all_sandboxes().await?;
//!
//! let input = ReplayInput::new("case-1", b"hello\n", ["--verbose"]);
//! input.validate()?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod harness;

pub use client::{
    build_command_with_timeout, build_mkdir_script, build_read_file_script,
    build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error,
    map_transport_error, shell_quote, ChronoVmConfig, CreateSandboxRequest,
    CreateSandboxResponse, DaemonCreate, DaemonExec, ExecOutcome, ExecRequestPayload,
    ExecResponse, API_KEY_ENV, BASE_URL_ENV, CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_MEM_MIB,
    DEFAULT_TEMPLATE, DEFAULT_VCPUS, DEFAULT_WORKSPACE_DIR, EXIT_SENTINEL_PREFIX,
    UNKNOWN_EXIT_CODE,
};
pub use engine::ChronoVmEngine;
pub use error::{Error, ErrorKind};
pub use harness::{
    config_from, config_template, default_mem_mib, default_vcpus, quote_args, BranchRun,
    ChronoVmRustAnythingHarness, DifferentialReport, ParityVerdict, ReplayInput,
    RustAnythingHarness,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reexports_compile() {
        let _: fn() -> ParityVerdict = || ParityVerdict::ExactMatch;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let _: fn() -> &'static str = || EXIT_SENTINEL_PREFIX;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
        assert_eq!(cfg.template, "coding-agent");
    }
}