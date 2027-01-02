//! Pure-Rust community sandbox runner crate for [Obscura](https://github.com/h4ckf0r0day/obscura)
//! (Apache-2.0): headless Rust browser rendering, CDP/V8 scripting, and web scraping
//! executed inside hardware-isolated Linux 6.12 KVM microVMs on ChronoVM with SSRF
//! preflight validation, Merkle CoW auth-state checkpoints, parallel crawl-branch fanout,
//! and `$0/hr` idle sleep.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create,
//!   exec (sentinel-framed exit codes), base64 file R/W, Merkle CoW
//!   checkpoint, fork (registered!), sleep, wake, idempotent destroy, and
//!   destroy-all teardown.
//! - **[`ObscuraSandboxRunner`] / [`ChronoVmObscuraRunner`]**: Obscura's
//!   crawl/branch lifecycle — `start_session`, `run_script`, `upload_seed`,
//!   `download_artifact`, `checkpoint_auth_state`, `fork_crawl_branch`,
//!   `sleep_session`, `wake_session`, `destroy_session`, and
//!   `run_parallel_branches` (parallel fanout from a single auth-state
//!   checkpoint using `tokio::task::JoinSet`).
//! - **[`SsrfPolicy`]**: `StrictPublicOnly` (no loopback, no RFC1918),
//!   `AllowLoopback` (loopback allowed, still no RFC1918), `CustomAllowlist`.
//! - **[`CrawlSessionSpec`]**, **[`CrawlArtifact`]**, **[`CrawlOutcome`]**:
//!   crawl lifecycle data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use obscura_chronovm_runner::{
//!     ChronoVmObscuraRunner, ChronoVmEngine, ObscuraSandboxRunner, SsrfPolicy,
//!     CrawlSessionSpec,
//! };
//!
//! # async fn example() -> Result<(), obscura_chronovm_runner::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"obscura-runner","purpose":"eval"}'
//! let engine = ChronoVmEngine::from_api_key("cvm_trk_demo_key")?;
//! let runner = ChronoVmObscuraRunner::arc(engine);
//!
//! // Provision an isolated KVM microVM crawl session.
//! let spec = CrawlSessionSpec {
//!     name: "crawl-session-1".to_string(),
//!     template: "coding-agent".to_string(),
//!     vcpus: 2,
//!     mem_mib: 2048,
//!     ssrf_policy: SsrfPolicy::StrictPublicOnly,
//! };
//! runner.start_session(&spec).await?;
//!
//! // Upload auth-state seed.
//! runner
//!     .upload_seed("crawl-session-1", "/workspace/cookies.txt", b"session=abc123\n")
//!     .await?;
//!
//! // Run a crawl script.
//! let outcome = runner
//!     .run_script(
//!         "crawl-session-1",
//!         "obscura crawl https://example.com --depth 2",
//!         Some("/workspace"),
//!         Some(300),
//!     )
//!     .await?;
//! assert!(outcome.is_success());
//!
//! // Capture a Merkle CoW auth-state checkpoint.
//! let ckpt_id = runner.checkpoint_auth_state("crawl-session-1").await?;
//!
//! // Fork a parallel crawl branch.
//! runner
//!     .fork_crawl_branch(&ckpt_id, "crawl-branch-1", "coding-agent", 2, 2048)
//!     .await?;
//!
//! // Park idle sessions at $0/hr between crawls.
//! runner.sleep_session("crawl-session-1").await?;
//! runner.wake_session("crawl-session-1").await?;
//!
//! // Tear everything down idempotently.
//! runner.destroy_session("crawl-session-1").await?;
//! runner.destroy_session("crawl-branch-1").await?;
//! runner.engine().destroy_all_sandboxes().await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod runner;

pub use client::{
    build_command_with_timeout, build_mkdir_script, build_read_file_script,
    build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error, map_transport_error,
    shell_quote, ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DaemonCreate,
    DaemonExec, ExecOutcome, ExecRequestPayload, ExecResponse, API_KEY_ENV, BASE_URL_ENV,
    CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
    DEFAULT_WORKSPACE_DIR, EXIT_SENTINEL_PREFIX, UNKNOWN_EXIT_CODE,
};

pub use engine::ChronoVmEngine;

pub use error::{Error, ErrorKind};

pub use runner::{
    ChronoVmObscuraRunner, CrawlArtifact, CrawlOutcome, CrawlSessionSpec, ObscuraSandboxRunner,
    SsrfPolicy,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> SsrfPolicy = || SsrfPolicy::StrictPublicOnly;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }
}