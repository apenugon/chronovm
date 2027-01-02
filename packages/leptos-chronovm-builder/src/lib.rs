//! Pure-Rust community adapter crate for [leptos-rs/leptos](https://github.com/leptos-rs/leptos)
//! (fine-grained reactive Rust web framework): warm the Cargo +
//! `wasm32-unknown-unknown` + `cargo-leptos` build cache once inside an isolated
//! bare-metal AMD Zen 5 Linux 6.12 KVM microVM on ChronoVM, snapshot via Merkle
//! CoW, fan out parallel `cargo leptos build` / `test` / `end-to-end`
//! feature-matrix checks (up to 32 vCPU) without re-warming per leg, and freeze
//! warm builder VMs at `$0/hr`.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create, exec
//!   (sentinel-framed exit codes), base64 file R/W, Merkle CoW checkpoint,
//!   fork, sleep, wake, idempotent destroy, and destroy-all teardown.
//! - **[`ChronoVmClient`]**: the thin Bearer-auth HTTP transport wrapper
//!   (zero OpenSSL via `rustls-tls`).
//! - **[`LeptosKvmBuilder`] trait / [`ChronoVmLeptosBuilder`]**: the workspace
//!   & build lifecycle — `provision_workspace`, `sync_cargo_toml`,
//!   `read_workspace_file`, `run_job` (POSIX `export` env + cwd +
//!   `cargo leptos <subcommand>` rendering), `snapshot_build_cache`,
//!   `fanout_jobs_cow` (N parallel CoW branches from isolated engine
//!   clones, each registered on BOTH the parent engine and the parent domain
//!   tracker map), `freeze_workspace` at `$0/hr`, `wake_workspace`,
//!   `destroy_workspace`, `destroy_all`.
//! - **[`LeptosWorkspaceSpec`] / [`LeptosJobSpec`] / [`build_leptos_command`] /
//!   [`LeptosJobOutcome`] / [`LeptosMatrixReport`] / [`LeptosWorkspace`] /
//!   [`LeptosWorkspaceSnapshot`] / [`LeptosSubcommand`] / [`LeptosEnvReason`]**:
//!   structured workspace, job, snapshot, and fanout data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use leptos_chronovm_builder::{
//!     build_leptos_command, ChronoVmLeptosBuilder, LeptosJobSpec, LeptosKvmBuilder,
//!     LeptosSubcommand, LeptosWorkspaceSpec,
//! };
//!
//! # async fn example() -> Result<(), leptos_chronovm_builder::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"leptos-builds","purpose":"feature-matrix"}'
//! let builder = ChronoVmLeptosBuilder::from_api_key("cvm_trk_demo_key")?;
//!
//! // Provision a hardware-isolated warm builder workspace microVM.
//! let ws = builder
//!     .provision_workspace(&LeptosWorkspaceSpec::new("leptos-dev-1", "/workspace").with_env(
//!         "CI",
//!         "true",
//!     ))
//!     .await?;
//! assert!(!ws.sandbox_id.is_empty());
//!
//! // Sync a Cargo.toml into the microVM.
//! builder
//!     .sync_cargo_toml(
//!         "leptos-dev-1",
//!         "[package]\nname = \"leptos-app\"\n",
//!     )
//!     .await?;
//!
//! // Run a release build (POSIX env + cwd honored).
//! let outcome = builder
//!     .run_job(
//!         "leptos-dev-1",
//!         &LeptosJobSpec::new("web-0", LeptosSubcommand::Build, "cargo")
//!             .with_release(true)
//!             .with_timeout(900),
//!     )
//!     .await?;
//! assert!(outcome.is_success());
//!
//! // Read a build artifact back out.
//! let bytes = builder
//!     .read_workspace_file("leptos-dev-1", "/workspace/target/site/pkg/leptos_app.js")
//!     .await?;
//! assert!(!bytes.is_empty());
//!
//! // Snapshot the warm build cache (Merkle CoW) with a dedup cache key.
//! let snap = builder
//!     .snapshot_build_cache("leptos-dev-1", "after-warm")
//!     .await?;
//!
//! // Fan out parallel CoW branches across the feature matrix.
//! let report = builder
//!     .fanout_jobs_cow(
//!         "leptos-dev-1",
//!         &snap,
//!         &[
//!             LeptosJobSpec::new("test-matrix", LeptosSubcommand::Test, "cargo"),
//!             LeptosJobSpec::new("e2e-check", LeptosSubcommand::EndToEnd, "cargo")
//!                 .with_split(true),
//!         ],
//!     )
//!     .await?;
//! assert_eq!(report.outcomes.len(), 2);
//!
//! // Freeze the idle workspace at $0/hr, then wake it.
//! builder.freeze_workspace("leptos-dev-1").await?;
//! builder.wake_workspace("leptos-dev-1").await?;
//!
//! // Tear everything down idempotently.
//! builder.destroy_workspace("leptos-dev-1").await?;
//! builder.destroy_all().await?;
//!
//! // The build CLI rendering is safe for POSIX sh (every token quoted).
//! let cmd = build_leptos_command(
//!     &LeptosJobSpec::new("render-check", LeptosSubcommand::Build, "cargo")
//!         .with_release(true),
//! )?;
//! assert!(cmd.contains("--release"));
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod leptos;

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

pub use leptos::{
    build_leptos_command, derive_cache_key, ChronoVmLeptosBuilder, LeptosEnvReason,
    LeptosJobOutcome, LeptosJobSpec, LeptosKvmBuilder, LeptosMatrixReport, LeptosSubcommand,
    LeptosWorkspace, LeptosWorkspaceSnapshot, LeptosWorkspaceSpec, DEFAULT_LEPTOS_WORKDIR,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> LeptosEnvReason = || LeptosEnvReason::IdleCostFreeze;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_env_reason_variants() {
        assert_eq!(LeptosEnvReason::ParallelCoWFanout.as_str(), "parallel_cow_fanout");
        assert_eq!(LeptosEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
        assert_eq!(
            LeptosEnvReason::UntrustedPullRequests.as_str(),
            "untrusted_pull_requests"
        );
        assert_eq!(
            LeptosEnvReason::WasmToolchainRequired.as_str(),
            "wasm_toolchain_required"
        );
        assert_eq!(
            LeptosEnvReason::HeadlessBrowserRequired.as_str(),
            "headless_browser_required"
        );
        assert_eq!(
            LeptosEnvReason::ExplicitPolicyOverride.as_str(),
            "explicit_policy_override"
        );
    }

    #[test]
    fn test_subcommand_variants() {
        assert_eq!(LeptosSubcommand::Build.as_str(), "build");
        assert_eq!(LeptosSubcommand::Test.as_str(), "test");
        assert_eq!(LeptosSubcommand::EndToEnd.as_str(), "end-to-end");
        assert_eq!(LeptosSubcommand::WatchOnce.as_str(), "watch");
    }

    #[test]
    fn test_workspace_spec_defaults() {
        let spec = LeptosWorkspaceSpec::new("env-1", "/workspace");
        assert_eq!(spec.template, DEFAULT_TEMPLATE);
        assert_eq!(spec.vcpus, DEFAULT_VCPUS);
        assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn test_job_spec_defaults() {
        let job = LeptosJobSpec::new("j0", LeptosSubcommand::Build, "cargo");
        assert_eq!(job.subcommand, LeptosSubcommand::Build);
        assert!(!job.release);
        assert!(!job.split);
        assert!(job.project.is_none());
        assert!(job.bin_features.is_empty());
        assert!(job.lib_features.is_empty());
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
        let k1 = derive_cache_key(&[("Cargo.toml", b"x".as_slice())]);
        let k2 = derive_cache_key(&[("Cargo.toml", b"x".as_slice())]);
        let k3 = derive_cache_key(&[("Cargo.toml", b"y".as_slice())]);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
    }
}