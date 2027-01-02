//! Pure-Rust community adapter crate for [astral-sh/ruff](https://github.com/astral-sh/ruff)
//! (extremely fast Python linter & formatter written in Rust): sync a
//! `ruff.toml`/`pyproject.toml` + repo snapshot into an isolated bare-metal
//! AMD Zen 5 Linux 6.12 KVM microVM on ChronoVM, snapshot the warm workspace
//! once, fan out parallel `ruff check`/`ruff format` sharded sweeps across
//! monorepo Python packages or untrusted AI agent branches via Merkle CoW
//! (up to 32 vCPU), and freeze warm workspaces at `$0/hr` between runs.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create, exec
//!   (sentinel-framed exit codes), base64 file R/W, Merkle CoW checkpoint,
//!   fork, sleep, wake, idempotent destroy, and destroy-all teardown.
//! - **[`ChronoVmClient`]**: the thin Bearer-auth HTTP transport wrapper
//!   (zero OpenSSL via `rustls-tls`).
//! - **[`RuffKvmRunner`] trait / [`ChronoVmRuffRunner`]**: the workspace &
//!   sweep lifecycle — `provision_workspace`, `sync_ruff_config`,
//!   `read_workspace_file`, `run_sweep` (POSIX `export` env + cwd +
//!   `ruff check`/`ruff format` rendering), `snapshot_workspace`,
//!   `fanout_sweeps_cow` (N parallel CoW branches from isolated engine clones,
//!   each registered on BOTH the parent engine and the parent domain tracker
//!   map), `freeze_workspace` at `$0/hr`, `wake_workspace`, `destroy_workspace`,
//!   `destroy_all`.
//! - **[`RuffWorkspaceSpec`] / [`RuffSweepSpec`] / [`build_ruff_command`] /
//!   [`RuffSweepOutcome`] / [`RuffFanoutReport`] / [`RuffWorkspace`] /
//!   [`RuffWorkspaceSnapshot`] / [`RuffMode`]**: structured workspace, sweep,
//!   snapshot, and fanout data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use ruff_chronovm_runner::{
//!     ChronoVmRuffRunner, RuffKvmRunner, RuffMode, RuffSweepSpec, RuffWorkspaceSpec,
//! };
//!
//! # async fn example() -> Result<(), ruff_chronovm_runner::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"ruff-sweeps","purpose":"linting"}'
//! let runner = ChronoVmRuffRunner::from_api_key("cvm_trk_demo_key")?;
//!
//! // Provision a hardware-isolated warm workspace microVM.
//! let ws = runner
//!     .provision_workspace(
//!         &RuffWorkspaceSpec::new("ruff-dev-1", "/workspace")
//!             .with_env("CI", "true"),
//!     )
//!     .await?;
//! assert!(!ws.sandbox_id.is_empty());
//!
//! // Sync a ruff.toml into the microVM.
//! runner
//!     .sync_ruff_config(
//!         "ruff-dev-1",
//!         "[lint]\nselect = [\"E\", \"F\"]\nline-length = 100\n",
//!     )
//!     .await?;
//!
//! // Run a sharded `ruff check` (POSIX env + cwd honored).
//! let outcome = runner
//!     .run_sweep(
//!         "ruff-dev-1",
//!         &RuffSweepSpec::new("shard-0", RuffMode::Check, vec!["src".into()])
//!             .with_output_json()
//!             .with_timeout(300),
//!     )
//!     .await?;
//! assert!(outcome.is_success());
//!
//! // Read a workspace file back out.
//! let bytes = runner
//!     .read_workspace_file("ruff-dev-1", "/workspace/ruff.toml")
//!     .await?;
//! assert!(!bytes.is_empty());
//!
//! // Snapshot the warm workspace (Merkle CoW) with a dedup cache key.
//! let snap = runner
//!     .snapshot_workspace("ruff-dev-1", "after-sync")
//!     .await?;
//!
//! // Fan out two parallel CoW branches running Ruff concurrently.
//! let report = runner
//!     .fanout_sweeps_cow(
//!         "ruff-dev-1",
//!         &snap,
//!         &[
//!             RuffSweepSpec::new("lint-core", RuffMode::Check, vec!["packages/core".into()]),
//!             RuffSweepSpec::new("fmt-web", RuffMode::FormatCheck, vec!["packages/web".into()]),
//!         ],
//!     )
//!     .await?;
//! assert_eq!(report.outcomes.len(), 2);
//!
//! // Freeze the idle workspace at $0/hr, then wake it.
//! runner.freeze_workspace("ruff-dev-1").await?;
//! runner.wake_workspace("ruff-dev-1").await?;
//!
//! // Tear everything down idempotently.
//! runner.destroy_workspace("ruff-dev-1").await?;
//! runner.destroy_all().await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod ruff;

pub use client::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export, build_mkdir_script,
    build_read_file_script, build_ruff_command, build_wrapped_command, build_write_file_script,
    decode_base64_lenient, encode_base64, extract_checkpoint_id, extract_exit_code,
    is_timeout_exit, map_status_error, map_transport_error, shell_quote, ChronoVmClient,
    ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DaemonCreate, DaemonExec,
    ExecOutcome, ExecRequestPayload, ExecResponse, API_KEY_ENV, BASE_URL_ENV, CMD_DONE_PREFIX,
    DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, DEFAULT_WORKDIR,
    EXIT_SENTINEL_PREFIX, MAX_FANOUT_WIDTH, UNKNOWN_EXIT_CODE, WORKDIR_ENV,
};

pub use engine::ChronoVmEngine;

pub use error::{Error, ErrorKind};

pub use ruff::{
    derive_cache_key, ChronoVmRuffRunner, RuffEnvReason, RuffFanoutReport, RuffKvmRunner,
    RuffMode, RuffSweepOutcome, RuffSweepSpec, RuffWorkspace, RuffWorkspaceSnapshot,
    RuffWorkspaceSpec, DEFAULT_RUFF_WORKDIR,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> RuffEnvReason = || RuffEnvReason::IdleCostFreeze;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_env_reason_variants() {
        assert_eq!(RuffEnvReason::ParallelCoWFanout.as_str(), "parallel_cow_fanout");
        assert_eq!(RuffEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
        assert_eq!(
            RuffEnvReason::UntrustedRepoSnapshots.as_str(),
            "untrusted_repo_snapshots"
        );
        assert_eq!(
            RuffEnvReason::NativeToolchainRequired.as_str(),
            "native_toolchain_required"
        );
        assert_eq!(
            RuffEnvReason::ExplicitPolicyOverride.as_str(),
            "explicit_policy_override"
        );
    }

    #[test]
    fn test_mode_variants() {
        assert_eq!(RuffMode::Check.as_str(), "check");
        assert_eq!(RuffMode::FormatCheck.as_str(), "format");
        assert_eq!(RuffMode::FormatWrite.as_str(), "format");
        assert!(!RuffMode::Check.is_format());
        assert!(RuffMode::FormatCheck.is_format());
        assert!(RuffMode::FormatWrite.is_format());
    }

    #[test]
    fn test_workspace_spec_defaults() {
        let spec = RuffWorkspaceSpec::new("env-1", "/workspace");
        assert_eq!(spec.template, DEFAULT_TEMPLATE);
        assert_eq!(spec.vcpus, DEFAULT_VCPUS);
        assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn test_sweep_spec_defaults() {
        let sweep = RuffSweepSpec::new("s0", RuffMode::Check, vec!["src".into()]);
        assert!(sweep.select.is_empty());
        assert!(sweep.ignore.is_empty());
        assert!(!sweep.fix);
        assert!(!sweep.unsafe_fixes);
        assert!(!sweep.output_json);
        assert!(sweep.config_path.is_none());
        assert!(sweep.cwd.is_none());
        assert!(sweep.env.is_empty());
        assert!(sweep.timeout_secs.is_none());
        assert!(sweep.validate().is_ok());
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
        let k1 = derive_cache_key(&[("ruff.toml", b"x".as_slice())]);
        let k2 = derive_cache_key(&[("ruff.toml", b"x".as_slice())]);
        let k3 = derive_cache_key(&[("ruff.toml", b"y".as_slice())]);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
    }
}