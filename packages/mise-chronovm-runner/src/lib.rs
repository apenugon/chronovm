//! Pure-Rust community adapter crate for [mise](https://github.com/jdx/mise)
//! (MIT): run `mise run <task>` jobs inside isolated bare-metal AMD Zen 5
//! Linux 6.12 KVM microVMs on ChronoVM — snapshot a warm `mise.toml` toolchain
//! microVM once, fan out parallel task jobs via Merkle CoW (up to 32 vCPU),
//! and freeze warm toolchains at `$0/hr` between runs.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create, exec
//!   (sentinel-framed exit codes), base64 file R/W, Merkle CoW checkpoint,
//!   fork, sleep, wake, idempotent destroy, and destroy-all teardown.
//! - **[`ChronoVmClient`]**: the thin Bearer-auth HTTP transport wrapper
//!   (zero OpenSSL via `rustls-tls`).
//! - **[`MiseKvmRunner`] trait / [`ChronoVmMiseRunner`]**: the toolchain &
//!   task lifecycle — `provision_toolchain`, `sync_mise_toml`,
//!   `read_workspace_file`, `run_mise_task` (POSIX `export` env + cwd),
//!   `snapshot_toolchain`, `fanout_tasks_cow` (N parallel CoW branches from
//!   isolated engine clones, each registered on BOTH the parent engine and
//!   the parent domain tracker map), `freeze_toolchain` at `$0/hr`,
//!   `wake_toolchain`, `destroy_toolchain`, `destroy_all`.
//! - **[`MiseToolchainSpec`] / [`MiseTaskSpec`] / [`MiseTaskOutcome`] /
//!   [`MiseToolchainSnapshot`] / [`MiseFanoutReport`] / [`MiseToolchain`]**:
//!   structured toolchain, task, snapshot, and fanout data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use mise_chronovm_runner::{
//!     ChronoVmMiseRunner, MiseKvmRunner, MiseToolchainSpec, MiseTaskSpec,
//! };
//!
//! # async fn example() -> Result<(), mise_chronovm_runner::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"mise-runner","purpose":"dev-tools"}'
//! let runner = ChronoVmMiseRunner::from_api_key("cvm_trk_demo_key")?;
//!
//! // Provision a hardware-isolated warm toolchain microVM.
//! let tc = runner
//!     .provision_toolchain(
//!         &MiseToolchainSpec::new("mise-dev-1", "/workspace")
//!             .with_tool("node", "22")
//!             .with_tool("python", "3.12")
//!             .with_env("CI", "true"),
//!     )
//!     .await?;
//! assert!(!tc.sandbox_id.is_empty());
//!
//! // Sync a mise.toml pinning the tools.
//! let spec = MiseToolchainSpec::new("mise-dev-1", "/workspace")
//!     .with_tool("node", "22");
//! runner.sync_mise_toml("mise-dev-1", &spec).await?;
//!
//! // Run a `mise run` task (POSIX env + cwd honored).
//! let outcome = runner
//!     .run_mise_task(
//!         "mise-dev-1",
//!         &MiseTaskSpec::new("build")
//!             .with_args(["--release"])
//!             .with_env("MISE_ENV", "remote-kvm")
//!             .with_timeout(300),
//!     )
//!     .await?;
//! assert!(outcome.is_success());
//!
//! // Read a workspace file back out.
//! let bytes = runner
//!     .read_workspace_file("mise-dev-1", "/workspace/mise.toml")
//!     .await?;
//! assert!(!bytes.is_empty());
//!
//! // Snapshot the warm toolchain (Merkle CoW) with a dedup cache key.
//! let snap = runner.snapshot_toolchain("mise-dev-1", "after-build").await?;
//!
//! // Fan out two parallel CoW branches running `mise run` concurrently.
//! let report = runner
//!     .fanout_tasks_cow(
//!         "mise-dev-1",
//!         &snap,
//!         &[
//!             MiseTaskSpec::new("test-a"),
//!             MiseTaskSpec::new("test-b"),
//!         ],
//!     )
//!     .await?;
//! assert_eq!(report.outcomes.len(), 2);
//!
//! // Freeze the warm toolchain at $0/hr, then wake it.
//! runner.freeze_toolchain("mise-dev-1").await?;
//! runner.wake_toolchain("mise-dev-1").await?;
//!
//! // Tear everything down idempotently.
//! runner.destroy_toolchain("mise-dev-1").await?;
//! runner.destroy_all().await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod mise;

pub use client::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export,
    build_mkdir_script, build_mise_run_command, build_read_file_script,
    build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error,
    map_transport_error, shell_quote, ChronoVmClient, ChronoVmConfig, CreateSandboxRequest,
    CreateSandboxResponse, DaemonCreate, DaemonExec, ExecOutcome, ExecRequestPayload,
    ExecResponse, API_KEY_ENV, BASE_URL_ENV, CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_MEM_MIB,
    DEFAULT_TEMPLATE, DEFAULT_VCPUS, DEFAULT_WORKDIR, EXIT_SENTINEL_PREFIX, MAX_FANOUT_WIDTH,
    UNKNOWN_EXIT_CODE, WORKDIR_ENV,
};

pub use engine::ChronoVmEngine;

pub use error::{Error, ErrorKind};

pub use mise::{
    derive_cache_key, ChronoVmMiseRunner, MiseEnvReason, MiseFanoutReport, MiseKvmRunner,
    MiseTaskOutcome, MiseTaskSpec, MiseToolchain, MiseToolchainSnapshot, MiseToolchainSpec,
    DEFAULT_MISE_WORKDIR,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> MiseEnvReason = || MiseEnvReason::IdleCostFreeze;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_env_reason_variants() {
        assert_eq!(
            MiseEnvReason::ParallelCoWFanout.as_str(),
            "parallel_cow_fanout"
        );
        assert_eq!(MiseEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
        assert_eq!(
            MiseEnvReason::UntrustedTaskDefinitions.as_str(),
            "untrusted_task_definitions"
        );
        assert_eq!(
            MiseEnvReason::NativeToolchainRequired.as_str(),
            "native_toolchain_required"
        );
        assert_eq!(
            MiseEnvReason::ExplicitPolicyOverride.as_str(),
            "explicit_policy_override"
        );
    }

    #[test]
    fn test_toolchain_spec_defaults() {
        let spec = MiseToolchainSpec::new("env-1", "/workspace");
        assert_eq!(spec.template, DEFAULT_TEMPLATE);
        assert_eq!(spec.vcpus, DEFAULT_VCPUS);
        assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn test_task_spec_defaults() {
        let task = MiseTaskSpec::new("build");
        assert!(task.cwd.is_none());
        assert!(task.env.is_empty());
        assert!(task.args.is_empty());
        assert!(task.timeout_secs.is_none());
        assert!(task.validate().is_ok());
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
        let k1 = derive_cache_key(&[("a.toml", b"x".as_slice())]);
        let k2 = derive_cache_key(&[("a.toml", b"x".as_slice())]);
        let k3 = derive_cache_key(&[("a.toml", b"y".as_slice())]);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
    }
}