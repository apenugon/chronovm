//! Pure-Rust community adapter crate for [DioxusLabs/dioxus](https://github.com/DioxusLabs/dioxus)
//! (full-stack Rust framework for web, desktop, and mobile): warm the
//! Cargo/wasm32/fullstack build cache once inside an isolated bare-metal AMD
//! Zen 5 Linux 6.12 KVM microVM on ChronoVM, snapshot the warm build cache via
//! Merkle CoW, fan out parallel `dx build` / `dx check` / `dx bundle` matrix
//! targets (up to 32 vCPU) without re-warming per leg, and freeze warm builder
//! VMs at `$0/hr`.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create, exec
//!   (sentinel-framed exit codes), base64 file R/W, Merkle CoW checkpoint,
//!   fork, sleep, wake, idempotent destroy, and destroy-all teardown.
//! - **[`ChronoVmClient`]**: the thin Bearer-auth HTTP transport wrapper
//!   (zero OpenSSL via `rustls-tls`).
//! - **[`DioxusKvmBuilder`] trait / [`ChronoVmDioxusBuilder`]**: the workspace
//!   & build lifecycle — `provision_workspace`, `sync_dioxus_toml`,
//!   `read_artifact_file`, `run_build` (POSIX `export` env + cwd +
//!   `dx build --platform …` rendering), `snapshot_build_cache`,
//!   `fanout_platforms_cow` (N parallel CoW branches from isolated engine
//!   clones, each registered on BOTH the parent engine and the parent domain
//!   tracker map), `freeze_workspace` at `$0/hr`, `wake_workspace`,
//!   `destroy_workspace`, `destroy_all`.
//! - **[`DioxusWorkspaceSpec`] / [`DioxusBuildSpec`] / [`build_dioxus_command`] /
//!   [`DioxusBuildOutcome`] / [`DioxusMatrixReport`] / [`DioxusWorkspace`] /
//!   [`DioxusWorkspaceSnapshot`] / [`DioxusPlatform`] / [`DioxusEnvReason`] /
//!   [`DioxusArtifactKind`]**: structured workspace, build, snapshot, and
//!   fanout data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use dioxus_chronovm_builder::{
//!     build_dioxus_command, ChronoVmDioxusBuilder, DioxusBuildSpec, DioxusKvmBuilder,
//!     DioxusPlatform, DioxusWorkspaceSpec,
//! };
//!
//! # async fn example() -> Result<(), dioxus_chronovm_builder::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"dioxus-builds","purpose":"platform-matrix"}'
//! let builder = ChronoVmDioxusBuilder::from_api_key("cvm_trk_demo_key")?;
//!
//! // Provision a hardware-isolated warm builder workspace microVM.
//! let ws = builder
//!     .provision_workspace(&DioxusWorkspaceSpec::new("dioxus-dev-1", "/workspace").with_env(
//!         "CI",
//!         "true",
//!     ))
//!     .await?;
//! assert!(!ws.sandbox_id.is_empty());
//!
//! // Sync a Dioxus.toml into the microVM.
//! builder
//!     .sync_dioxus_toml(
//!         "dioxus-dev-1",
//!         r#"application = "dioxus-app"
//! "#,
//!     )
//!     .await?;
//!
//! // Run a release web build (POSIX env + cwd honored).
//! let outcome = builder
//!     .run_build(
//!         "dioxus-dev-1",
//!         &DioxusBuildSpec::new("web-0", "/usr/local/bin/dx")
//!             .with_platform(DioxusPlatform::Web)
//!             .with_timeout(900),
//!     )
//!     .await?;
//! assert!(outcome.is_success());
//!
//! // Read a build artifact back out.
//! let bytes = builder
//!     .read_artifact_file("dioxus-dev-1", "/workspace/target/dioxus/web/release/public/main.js")
//!     .await?;
//! assert!(!bytes.is_empty());
//!
//! // Snapshot the warm build cache (Merkle CoW) with a dedup cache key.
//! let snap = builder
//!     .snapshot_build_cache("dioxus-dev-1", "after-warm")
//!     .await?;
//!
//! // Fan out parallel CoW branches across the platform matrix.
//! let report = builder
//!     .fanout_platforms_cow(
//!         "dioxus-dev-1",
//!         &snap,
//!         &[
//!             DioxusBuildSpec::new("desktop-matrix", "dx")
//!                 .with_platform(DioxusPlatform::Desktop),
//!             DioxusBuildSpec::new("fullstack-check", "dx").with_platform(DioxusPlatform::Fullstack),
//!         ],
//!     )
//!     .await?;
//! assert_eq!(report.outcomes.len(), 2);
//!
//! // Freeze the idle workspace at $0/hr, then wake it.
//! builder.freeze_workspace("dioxus-dev-1").await?;
//! builder.wake_workspace("dioxus-dev-1").await?;
//!
//! // Tear everything down idempotently.
//! builder.destroy_workspace("dioxus-dev-1").await?;
//! builder.destroy_all().await?;
//!
//! // The build CLI rendering is safe for POSIX sh (every token quoted).
//! let cmd = build_dioxus_command(
//!     &DioxusBuildSpec::new("render-check", "dx")
//!         .with_platform(DioxusPlatform::Web),
//! )?;
//! assert!(cmd.contains("--platform 'web'") || cmd.contains("--platform web"));
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod dioxus;
pub mod engine;
pub mod error;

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

pub use dioxus::{
    build_dioxus_command, derive_cache_key, ChronoVmDioxusBuilder, DioxusArtifactKind,
    DioxusBuildOutcome, DioxusBuildSpec, DioxusEnvReason, DioxusKvmBuilder, DioxusMatrixReport,
    DioxusPlatform, DioxusWorkspace, DioxusWorkspaceSnapshot, DioxusWorkspaceSpec,
    DEFAULT_DIOXUS_WORKDIR,
};

pub use engine::ChronoVmEngine;

pub use error::{Error, ErrorKind};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> DioxusEnvReason = || DioxusEnvReason::IdleCostFreeze;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_env_reason_variants() {
        assert_eq!(DioxusEnvReason::ParallelCoWFanout.as_str(), "parallel_cow_fanout");
        assert_eq!(DioxusEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
        assert_eq!(
            DioxusEnvReason::UntrustedPullRequests.as_str(),
            "untrusted_pull_requests"
        );
        assert_eq!(
            DioxusEnvReason::WasmToolchainRequired.as_str(),
            "wasm_toolchain_required"
        );
        assert_eq!(
            DioxusEnvReason::NativeDesktopRendererRequired.as_str(),
            "native_desktop_renderer_required"
        );
        assert_eq!(
            DioxusEnvReason::ExplicitPolicyOverride.as_str(),
            "explicit_policy_override"
        );
    }

    #[test]
    fn test_platform_variants() {
        assert_eq!(DioxusPlatform::Web.as_str(), "web");
        assert_eq!(DioxusPlatform::Desktop.as_str(), "desktop");
        assert_eq!(DioxusPlatform::Fullstack.as_str(), "fullstack");
        assert_eq!(DioxusPlatform::Server.as_str(), "server");
        assert_eq!(DioxusPlatform::StaticGeneration.as_str(), "static-generation");
    }

    #[test]
    fn test_workspace_spec_defaults() {
        let spec = DioxusWorkspaceSpec::new("env-1", "/workspace");
        assert_eq!(spec.template, DEFAULT_TEMPLATE);
        assert_eq!(spec.vcpus, DEFAULT_VCPUS);
        assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn test_build_spec_defaults() {
        let build = DioxusBuildSpec::new("b0", "dx");
        assert_eq!(build.platform, DioxusPlatform::Web);
        assert!(!build.release);
        assert!(build.features.is_empty());
        assert!(build.package.is_none());
        assert!(build.out_dir.is_none());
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
        let k1 = derive_cache_key(&[("Dioxus.toml", b"x".as_slice())]);
        let k2 = derive_cache_key(&[("Dioxus.toml", b"x".as_slice())]);
        let k3 = derive_cache_key(&[("Dioxus.toml", b"y".as_slice())]);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
    }
}