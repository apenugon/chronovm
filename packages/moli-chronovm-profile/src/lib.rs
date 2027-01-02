//! Pure-Rust community profile/sandbox crate for [Moli Browser](https://github.com/lexmount/moli)
//! (MIT OR Apache-2.0): isolated browser profiles, cookie caches, and CDP automation fleets
//! running in hardware-isolated ChronoVM Linux 6.12 KVM microVMs with Merkle CoW profile
//! checkpoints, parallel session fanout, and `$0/hr` idle sleep.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create,
//!   exec (sentinel-framed exit codes), base64 file R/W, Merkle CoW
//!   checkpoint, fork (registered!), sleep, wake, idempotent destroy, and
//!   destroy-all teardown.
//! - **[`ChronoVmMoliHost`] / [`MoliKvmProfileHost`]**: Moli's
//!   browser/cookie/CDP lifecycle — `launch_profile`, `sync_cookies`,
//!   `read_cookies`, `run_cdp_script`, `capture_profile_checkpoint`,
//!   `fork_profile`, `sleep_profile`, `wake_profile`, `destroy_profile`, and
//!   `run_parallel_profile_fanout` (parallel fanout from a single profile
//!   checkpoint using `tokio::task::JoinSet`).
//! - **[`RenderMode`]**: `StructureFirst` (DOM/accessibility tree only),
//!   `PixelsOnDemand` (render when needed), `FullDesktop` (continuous).
//! - **[`ProfileSpec`]**, **[`CookieJarEntry`]**, **[`ProfileCheckpoint`]**,
//!   **[`CdpOutcome`]**: browser lifecycle data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use moli_chronovm_profile::{
//!     ChronoVmMoliHost, ChronoVmEngine, MoliKvmProfileHost, RenderMode,
//!     ProfileSpec, CookieJarEntry,
//! };
//!
//! # async fn example() -> Result<(), moli_chronovm_profile::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"moli-browser","purpose":"automation"}'
//! let engine = ChronoVmEngine::from_api_key("cvm_trk_demo_key")?;
//! let host = ChronoVmMoliHost::arc(engine);
//!
//! // Provision an isolated KVM microVM browser profile.
//! let spec = ProfileSpec {
//!     profile_name: "browser-session-1".to_string(),
//!     template: "coding-agent".to_string(),
//!     render_mode: RenderMode::StructureFirst,
//!     vcpus: 2,
//!     mem_mib: 2048,
//!     cdp_port: 9222,
//! };
//! host.launch_profile(&spec).await?;
//!
//! // Sync cookies into the profile's cookie cache.
//! let cookies = vec![CookieJarEntry {
//!     domain: "example.com".to_string(),
//!     name: "session".to_string(),
//!     value: "abc123".to_string(),
//!     secure: true,
//!     http_only: false,
//! }];
//! host.sync_cookies("browser-session-1", &cookies).await?;
//!
//! // Read cookies from the cache.
//! let retrieved = host.read_cookies("browser-session-1").await?;
//!
//! // Run a CDP automation script.
//! let outcome = host
//!     .run_cdp_script(
//!         "browser-session-1",
//!         "moli navigate https://example.com && moli screenshot",
//!         Some("/workspace"),
//!         Some(300),
//!     )
//!     .await?;
//! assert!(outcome.is_success());
//!
//! // Capture a Merkle CoW profile checkpoint.
//! let checkpoint = host.capture_profile_checkpoint("browser-session-1").await?;
//!
//! // Fork a parallel browser profile.
//! host.fork_profile(&checkpoint.ckpt_id, "browser-branch-1", 2, 2048)
//!     .await?;
//!
//! // Park idle profiles at $0/hr between automation runs.
//! host.sleep_profile("browser-session-1").await?;
//! host.wake_profile("browser-session-1").await?;
//!
//! // Tear everything down idempotently.
//! host.destroy_profile("browser-session-1").await?;
//! host.destroy_profile("browser-branch-1").await?;
//! host.engine().destroy_all_sandboxes().await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod profile;

pub use client::{
    build_command_with_timeout, build_mkdir_script, build_read_file_script,
    build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error, map_transport_error,
    shell_quote, ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DaemonCreate,
    DaemonExec, ExecOutcome, ExecRequestPayload, ExecResponse, API_KEY_ENV, BASE_URL_ENV,
    CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_CDP_PORT, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE,
    DEFAULT_VCPUS, DEFAULT_WORKSPACE_DIR, EXIT_SENTINEL_PREFIX, UNKNOWN_EXIT_CODE,
};

pub use engine::ChronoVmEngine;

pub use error::{Error, ErrorKind};

pub use profile::{
    ChronoVmMoliHost, CookieJarEntry, CdpOutcome, MoliKvmProfileHost, ProfileCheckpoint,
    ProfileSpec, RenderMode,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> RenderMode = || RenderMode::StructureFirst;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }
}