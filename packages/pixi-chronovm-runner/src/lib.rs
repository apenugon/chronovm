//! Pure-Rust community adapter crate for [prefix-dev/pixi](https://github.com/prefix-dev/pixi)
//! (fast Rust cross-platform Conda/PyPI package & environment manager): solve
//! and warm a `pixi.toml`/`pixi.lock` environment once inside an isolated
//! bare-metal AMD Zen 5 Linux 6.12 KVM microVM on ChronoVM, snapshot the
//! solved `.pixi/` environment via Merkle CoW, fan out parallel `pixi run`
//! tasks across environment/feature matrices (up to 32 vCPU), and freeze warm
//! workspaces at `$0/hr`.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create, exec
//!   (sentinel-framed exit codes), base64 file R/W, Merkle CoW checkpoint,
//!   fork, sleep, wake, idempotent destroy, and destroy-all teardown.
//! - **[`ChronoVmClient`]**: the thin Bearer-auth HTTP transport wrapper
//!   (zero OpenSSL via `rustls-tls`).
//! - **[`PixiKvmRunner`] trait / [`ChronoVmPixiRunner`]**: the workspace
//!   & task lifecycle — `provision_workspace`, `sync_pixi_toml`,
//!   `read_workspace_file`, `run_task` (POSIX `export` env + cwd +
//!   `pixi run --environment ... --locked/--frozen ...`),
//!   `snapshot_env_workspace`, `fanout_tasks_cow` (N parallel CoW branches
//!   from isolated engine clones, each registered on BOTH the parent engine and
//!   the parent domain tracker map), `freeze_workspace` at `$0/hr`,
//!   `wake_workspace`, `destroy_workspace`, `destroy_all`.
//! - **[`PixiWorkspaceSpec`] / [`PixiTaskSpec`] / [`build_pixi_command`] /
//!   [`PixiTaskOutcome`] / [`PixiFanoutReport`] / [`PixiWorkspace`] /
//!   [`PixiWorkspaceSnapshot`] / [`PixiLockMode`] / [`PixiEnvReason`]**:
//!   structured workspace, task, snapshot, and fanout data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use pixi_chronovm_runner::{
//!     build_pixi_command, ChronoVmPixiRunner, PixiKvmRunner, PixiLockMode,
//!     PixiTaskSpec, PixiWorkspaceSpec,
//! };
//!
//! # async fn example() -> Result<(), pixi_chronovm_runner::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"pixi-tasks","purpose":"task-fanout"}'
//! let runner = ChronoVmPixiRunner::from_api_key("cvm_trk_demo_key")?;
//!
//! // Provision a hardware-isolated warm environment microVM.
//! let ws = runner
//!     .provision_workspace(&PixiWorkspaceSpec::new("pixi-dev-1", "/workspace").with_env(
//!         "CI",
//!         "true",
//!     ))
//!     .await?;
//! assert!(!ws.sandbox_id.is_empty());
//!
//! // Sync a pixi.toml into the microVM.
//! runner
//!     .sync_pixi_toml(
//!         "pixi-dev-1",
//!         r#"[workspace]
//! name = "my-project"
//! channels = ["conda-forge"]
//!
//! [tasks]
//! test = "pytest"
//! "#,
//!     )
//!     .await?;
//!
//! // Install dependencies once to warm the .pixi/ environment.
//! runner
//!     .run_task(
//!         "pixi-dev-1",
//!         &PixiTaskSpec::new("install-0", "/usr/local/bin/pixi", "install").with_timeout(900),
//!     )
//!     .await?;
//!
//! // Run a test task (POSIX env + cwd honored).
//! let outcome = runner
//!     .run_task(
//!         "pixi-dev-1",
//!         &PixiTaskSpec::new("test-0", "pixi", "test")
//!             .with_environment("default")
//!             .with_lock_mode(PixiLockMode::Frozen)
//!             .with_args(["--verbose"]),
//!     )
//!     .await?;
//! assert!(outcome.is_success());
//!
//! // Read a workspace artifact back out.
//! let bytes = runner
//!     .read_workspace_file("pixi-dev-1", "/workspace/pixi.lock")
//!     .await?;
//! assert!(!bytes.is_empty());
//!
//! // Snapshot the warm environment (Merkle CoW) with a dedup cache key.
//! let snap = runner
//!     .snapshot_env_workspace("pixi-dev-1", "after-warm")
//!     .await?;
//!
//! // Fan out parallel CoW branches across the task matrix.
//! let report = runner
//!     .fanout_tasks_cow(
//!         "pixi-dev-1",
//!         &snap,
//!         &[
//!             PixiTaskSpec::new("test-py311", "pixi", "test")
//!                 .with_environment("py311")
//!                 .with_lock_mode(PixiLockMode::Frozen),
//!             PixiTaskSpec::new("lint", "pixi", "lint"),
//!         ],
//!     )
//!     .await?;
//! assert_eq!(report.outcomes.len(), 2);
//!
//! // Freeze the idle workspace at $0/hr, then wake it.
//! runner.freeze_workspace("pixi-dev-1").await?;
//! runner.wake_workspace("pixi-dev-1").await?;
//!
//! // Tear everything down idempotently.
//! runner.destroy_workspace("pixi-dev-1").await?;
//! runner.destroy_all().await?;
//!
//! // The pixi CLI rendering is safe for POSIX sh (every token quoted).
//! let cmd = build_pixi_command(
//!     &PixiTaskSpec::new("render-check", "pixi", "test")
//!         .with_environment("default")
//!         .with_lock_mode(PixiLockMode::Frozen),
//! )?;
//! assert!(cmd.contains("--environment 'default'"));
//! assert!(cmd.contains("--frozen"));
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod pixi;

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

pub use pixi::{
    build_pixi_command, derive_cache_key, ChronoVmPixiRunner, PixiEnvReason, PixiFanoutReport,
    PixiKvmRunner, PixiLockMode, PixiTaskOutcome, PixiTaskSpec, PixiWorkspace,
    PixiWorkspaceSnapshot, PixiWorkspaceSpec, DEFAULT_PIXI_WORKDIR,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> PixiEnvReason = || PixiEnvReason::IdleCostFreeze;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_env_reason_variants() {
        assert_eq!(PixiEnvReason::ParallelCoWFanout.as_str(), "parallel_cow_fanout");
        assert_eq!(PixiEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
        assert_eq!(PixiEnvReason::UntrustedContributors.as_str(), "untrusted_contributors");
        assert_eq!(
            PixiEnvReason::CondaToolchainRequired.as_str(),
            "conda_toolchain_required"
        );
        assert_eq!(
            PixiEnvReason::PlatformIsolationRequired.as_str(),
            "platform_isolation_required"
        );
        assert_eq!(
            PixiEnvReason::ExplicitPolicyOverride.as_str(),
            "explicit_policy_override"
        );
    }

    #[test]
    fn test_lock_mode_variants() {
        assert_eq!(PixiLockMode::Unlocked.as_str(), "unlocked");
        assert_eq!(PixiLockMode::Locked.as_str(), "locked");
        assert_eq!(PixiLockMode::Frozen.as_str(), "frozen");
    }

    #[test]
    fn test_workspace_spec_defaults() {
        let spec = PixiWorkspaceSpec::new("env-1", "/workspace");
        assert_eq!(spec.template, DEFAULT_TEMPLATE);
        assert_eq!(spec.vcpus, DEFAULT_VCPUS);
        assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn test_task_spec_defaults() {
        let task = PixiTaskSpec::new("j0", "pixi", "test");
        assert_eq!(task.lock_mode, PixiLockMode::Locked);
        assert!(!task.task_name.is_empty());
        assert_eq!(task.task_name, "test");
        assert!(task.environment.is_none());
        assert!(task.manifest_path.is_none());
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
        let k1 = derive_cache_key(&[("pixi.toml", b"x".as_slice())]);
        let k2 = derive_cache_key(&[("pixi.toml", b"x".as_slice())]);
        let k3 = derive_cache_key(&[("pixi.toml", b"y".as_slice())]);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
    }
}