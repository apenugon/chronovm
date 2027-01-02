//! Pure-Rust community adapter crate for [tauri-apps/tauri](https://github.com/tauri-apps/tauri)
//! (build smaller, faster, more secure desktop/mobile apps with a Rust backend):
//! warm the Cargo + WebKitGTK/frontend build cache once inside an isolated
//! bare-metal AMD Zen 5 Linux 6.12 KVM microVM on ChronoVM, snapshot the warm
//! build cache via Merkle CoW, fan out parallel `cargo tauri build` /
//! WebDriver E2E / target-bundle matrix jobs (up to 32 vCPU) without
//! re-warming per leg, and freeze warm builder VMs at `$0/hr`.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create, exec
//!   (sentinel-framed exit codes), base64 file R/W, Merkle CoW checkpoint,
//!   fork, sleep, wake, idempotent destroy, and destroy-all teardown.
//! - **[`ChronoVmClient`]**: the thin Bearer-auth HTTP transport wrapper
//!   (zero OpenSSL via `rustls-tls`).
//! - **[`TauriKvmBuilder`] trait / [`ChronoVmTauriBuilder`]**: the workspace &
//!   build lifecycle — `provision_workspace`, `sync_tauri_config`,
//!   `read_artifact_file`, `run_build` (POSIX `export` env + cwd +
//!   `cargo tauri build` rendering), `snapshot_build_cache`,
//!   `fanout_matrix_cow` (N parallel CoW branches from isolated engine clones,
//!   each registered on BOTH the parent engine and the parent domain tracker
//!   map), `freeze_workspace` at `$0/hr`, `wake_workspace`, `destroy_workspace`,
//!   `destroy_all`.
//! - **[`TauriWorkspaceSpec`] / [`TauriBuildSpec`] / [`build_tauri_command`] /
//!   [`TauriBuildOutcome`] / [`TauriMatrixReport`] / [`TauriWorkspace`] /
//!   [`TauriWorkspaceSnapshot`] / [`TauriBundleTarget`] / [`TauriEnvReason`]**:
//!   structured workspace, build, snapshot, and fanout data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use tauri_chronovm_builder::{
//!     build_tauri_command, ChronoVmTauriBuilder, TauriBuildSpec, TauriBundleTarget,
//!     TauriKvmBuilder, TauriWorkspaceSpec,
//! };
//!
//! # async fn example() -> Result<(), tauri_chronovm_builder::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"tauri-builds","purpose":"bundle-matrix"}'
//! let builder = ChronoVmTauriBuilder::from_api_key("cvm_trk_demo_key")?;
//!
//! // Provision a hardware-isolated warm builder workspace microVM.
//! let ws = builder
//!     .provision_workspace(&TauriWorkspaceSpec::new("tauri-dev-1", "/workspace").with_env(
//!         "CI",
//!         "true",
//!     ))
//!     .await?;
//! assert!(!ws.sandbox_id.is_empty());
//!
//! // Sync a tauri.conf.json into the microVM.
//! builder
//!     .sync_tauri_config(
//!         "tauri-dev-1",
//!         r#"{"productName":"demo","version":"0.1.0"}"#,
//!     )
//!     .await?;
//!
//! // Run a release bundle build (POSIX env + cwd honored).
//! let outcome = builder
//!     .run_build(
//!         "tauri-dev-1",
//!         &TauriBuildSpec::new("deb-0", "/usr/local/bin/cargo")
//!             .with_bundle_target(TauriBundleTarget::Deb)
//!             .with_timeout(900),
//!     )
//!     .await?;
//! assert!(outcome.is_success());
//!
//! // Read a build artifact back out.
//! let bytes = builder
//!     .read_artifact_file("tauri-dev-1", "/workspace/target/release/bundle/deb/demo.deb")
//!     .await?;
//! assert!(!bytes.is_empty());
//!
//! // Snapshot the warm build cache (Merkle CoW) with a dedup cache key.
//! let snap = builder
//!     .snapshot_build_cache("tauri-dev-1", "after-warm")
//!     .await?;
//!
//! // Fan out two parallel CoW branches: bundle matrix + WebDriver E2E.
//! let report = builder
//!     .fanout_matrix_cow(
//!         "tauri-dev-1",
//!         &snap,
//!         &[
//!             TauriBuildSpec::new("bundle-matrix", "cargo tauri")
//!                 .with_bundle_target(
//!                 TauriBundleTarget::All,
//!             ),
//!             TauriBuildSpec::new("e2e-webdriver", "cargo tauri").with_debug(true),
//!         ],
//!     )
//!     .await?;
//! assert_eq!(report.outcomes.len(), 2);
//!
//! // Freeze the idle workspace at $0/hr, then wake it.
//! builder.freeze_workspace("tauri-dev-1").await?;
//! builder.wake_workspace("tauri-dev-1").await?;
//!
//! // Tear everything down idempotently.
//! builder.destroy_workspace("tauri-dev-1").await?;
//! builder.destroy_all().await?;
//!
//! // The build CLI rendering is safe for POSIX sh (every token quoted).
//! let cmd = build_tauri_command(
//!     &TauriBuildSpec::new("render-check", "cargo tauri")
//!         .with_bundle_target(TauriBundleTarget::Deb),
//! )?;
//! assert!(cmd.contains("--bundles 'deb'") || cmd.contains("--bundles deb"));
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod tauri;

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

pub use tauri::{
    build_tauri_command, derive_cache_key, ChronoVmTauriBuilder, TauriBuildOutcome,
    TauriBuildSpec, TauriBundleTarget, TauriEnvReason, TauriKvmBuilder, TauriMatrixReport,
    TauriWorkspace, TauriWorkspaceSnapshot, TauriWorkspaceSpec, DEFAULT_TAURI_WORKDIR,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> TauriEnvReason = || TauriEnvReason::IdleCostFreeze;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_env_reason_variants() {
        assert_eq!(TauriEnvReason::ParallelCoWFanout.as_str(), "parallel_cow_fanout");
        assert_eq!(TauriEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
        assert_eq!(TauriEnvReason::UntrustedPullRequests.as_str(), "untrusted_pull_requests");
        assert_eq!(
            TauriEnvReason::NativeToolchainRequired.as_str(),
            "native_toolchain_required"
        );
        assert_eq!(
            TauriEnvReason::ExplicitPolicyOverride.as_str(),
            "explicit_policy_override"
        );
    }

    #[test]
    fn test_bundle_target_variants() {
        assert_eq!(TauriBundleTarget::Deb.as_str(), "deb");
        assert_eq!(TauriBundleTarget::Rpm.as_str(), "rpm");
        assert_eq!(TauriBundleTarget::AppImage.as_str(), "appimage");
        assert_eq!(TauriBundleTarget::Nsis.as_str(), "nsis");
        assert_eq!(TauriBundleTarget::All.as_str(), "all");
    }

    #[test]
    fn test_workspace_spec_defaults() {
        let spec = TauriWorkspaceSpec::new("env-1", "/workspace");
        assert_eq!(spec.template, DEFAULT_TEMPLATE);
        assert_eq!(spec.vcpus, DEFAULT_VCPUS);
        assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn test_build_spec_defaults() {
        let build = TauriBuildSpec::new("b0", "cargo tauri");
        assert_eq!(build.bundle_target, TauriBundleTarget::All);
        assert!(!build.debug);
        assert!(build.features.is_empty());
        assert!(build.target_triple.is_none());
        assert!(build.config_override.is_none());
        assert!(build.cwd.is_none());
        assert!(build.env.is_empty());
        assert!(build.timeout_secs.is_none());
        assert!(build.validate().is_ok());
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
        let k1 = derive_cache_key(&[("tauri.conf.json", b"x".as_slice())]);
        let k2 = derive_cache_key(&[("tauri.conf.json", b"x".as_slice())]);
        let k3 = derive_cache_key(&[("tauri.conf.json", b"y".as_slice())]);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
    }
}