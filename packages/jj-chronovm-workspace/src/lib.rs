//! Pure-Rust community adapter crate for
//! [jj-vcs/jj](https://github.com/jj-vcs/jj) (Jujutsu — Git-compatible DVCS
//! written in Rust with first-class conflicts & operation log): clone &
//! snapshot a warm `jj` repo workspace once inside an isolated bare-metal
//! AMD Zen 5 Linux 6.12 KVM microVM on ChronoVM, fan out parallel isolated
//! agent change-evaluation / test / rebase workspaces via Merkle CoW forks
//! (up to 32 vCPU) without touching the developer laptop, and freeze idle
//! workspaces at `$0/hr`.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create, exec
//!   (sentinel-framed exit codes), base64 file R/W, Merkle CoW checkpoint,
//!   fork, sleep, wake, idempotent destroy, and destroy-all teardown.
//! - **[`ChronoVmClient`]**: the thin Bearer-auth HTTP transport wrapper
//!   (zero OpenSSL via `rustls-tls`).
//! - **[`JjKvmWorkspace`] trait / [`ChronoVmJjWorkspace`]**: the workspace
//!   & task lifecycle — `provision_workspace`, `sync_jj_config`,
//!   `read_workspace_file`, `run_task` (POSIX `export` env + cwd +
//!   `jj <subcommand> [-r revset] [-d dest] [--ignore-working-copy] && verify_cmd`),
//!   `snapshot_repo_workspace`, `fanout_changes_cow` (N parallel CoW branches
//!   from isolated engine clones, each registered on BOTH the parent engine and
//!   the parent domain tracker map), `freeze_workspace` at `$0/hr`,
//!   `wake_workspace`, `destroy_workspace`, `destroy_all`.
//! - **[`JjWorkspaceSpec`] / [`JjTaskSpec`] / [`build_jj_command`] /
//!   [`JjTaskOutcome`] / [`JjFanoutReport`] / [`JjWorkspace`] /
//!   [`JjWorkspaceSnapshot`] / [`JjOperation`] / [`JjEnvReason`]**:
//!   structured workspace, task, snapshot, and fanout data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use jj_chronovm_workspace::{
//!     build_jj_command, ChronoVmJjWorkspace, JjKvmWorkspace, JjOperation,
//!     JjTaskSpec, JjWorkspaceSpec,
//! };
//!
//! # async fn example() -> Result<(), jj_chronovm_workspace::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"jj-tasks","purpose":"task-fanout"}'
//! let runner = ChronoVmJjWorkspace::from_api_key("cvm_trk_demo_key")?;
//!
//! // Provision a hardware-isolated warm repo microVM.
//! let ws = runner
//!     .provision_workspace(&JjWorkspaceSpec::new("jj-dev-1", "/workspace").with_env(
//!         "CI",
//!         "true",
//!     ))
//!     .await?;
//! assert!(!ws.sandbox_id.is_empty());
//!
//! // Sync a jj config into the microVM.
//! runner
//!     .sync_jj_config(
//!         "jj-dev-1",
//!         r#"[user]
//! name = "Test Agent"
//! email = "agent@example.com"
//! "#,
//!     )
//!     .await?;
//!
//! // Clone the repo to warm the .jj/ directory.
//! runner
//!     .run_task(
//!         "jj-dev-1",
//!         &JjTaskSpec::new("clone-0", JjOperation::Status, "jj")
//!             .with_env("JJ_REPO", "/workspace/repo")
//!             .with_timeout(120),
//!     )
//!     .await?;
//!
//! // Run a jj status check (POSIX env + cwd honored).
//! let outcome = runner
//!     .run_task(
//!         "jj-dev-1",
//!         &JjTaskSpec::new("status-0", JjOperation::Status, "jj")
//!             .with_revset("@")
//!             .with_ignore_working_copy(),
//!     )
//!     .await?;
//! assert!(outcome.is_success());
//!
//! // Read a workspace artifact back out.
//! let bytes = runner
//!     .read_workspace_file("jj-dev-1", "/workspace/.jj/repo")
//!     .await?;
//! assert!(!bytes.is_empty());
//!
//! // Snapshot the warm repo (Merkle CoW) with a dedup cache key.
//! let snap = runner
//!     .snapshot_repo_workspace("jj-dev-1", "after-warm")
//!     .await?;
//!
//! // Fan out parallel CoW branches for change evaluation.
//! let report = runner
//!     .fanout_changes_cow(
//!         "jj-dev-1",
//!         &snap,
//!         &[
//!             JjTaskSpec::new("eval-change", JjOperation::EvalChange, "jj")
//!                 .with_revset("@")
//!                 .with_verify_cmd("echo verified"),
//!             JjTaskSpec::new("rebase-test", JjOperation::Rebase, "jj")
//!                 .with_destination_rev("main"),
//!         ],
//!     )
//!     .await?;
//! assert_eq!(report.outcomes.len(), 2);
//!
//! // Freeze the idle workspace at $0/hr, then wake it.
//! runner.freeze_workspace("jj-dev-1").await?;
//! runner.wake_workspace("jj-dev-1").await?;
//!
//! // Tear everything down idempotently.
//! runner.destroy_workspace("jj-dev-1").await?;
//! runner.destroy_all().await?;
//!
//! // The jj CLI rendering is safe for POSIX sh (every token quoted).
//! let cmd = build_jj_command(
//!     &JjTaskSpec::new("render-check", JjOperation::Diff, "jj")
//!         .with_revset("@")
//!         .with_ignore_working_copy(),
//! )?;
//! assert!(cmd.contains("-r '@'"));
//! assert!(cmd.contains("--ignore-working-copy"));
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod jj;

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

pub use jj::{
    build_jj_command, derive_cache_key, ChronoVmJjWorkspace, JjEnvReason, JjFanoutReport,
    JjKvmWorkspace, JjOperation, JjTaskOutcome, JjTaskSpec, JjWorkspace, JjWorkspaceSnapshot,
    JjWorkspaceSpec, DEFAULT_JJ_WORKDIR,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> JjEnvReason = || JjEnvReason::IdleCostFreeze;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_env_reason_variants() {
        assert_eq!(JjEnvReason::ParallelCoWFanout.as_str(), "parallel_cow_fanout");
        assert_eq!(JjEnvReason::UntrustedContributors.as_str(), "untrusted_contributors");
        assert_eq!(JjEnvReason::JjToolchainRequired.as_str(), "jj_toolchain_required");
        assert_eq!(
            JjEnvReason::PlatformIsolationRequired.as_str(),
            "platform_isolation_required"
        );
        assert_eq!(JjEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
        assert_eq!(
            JjEnvReason::ExplicitPolicyOverride.as_str(),
            "explicit_policy_override"
        );
    }

    #[test]
    fn test_operation_variants() {
        assert_eq!(JjOperation::Status.as_str(), "status");
        assert_eq!(JjOperation::Diff.as_str(), "diff");
        assert_eq!(JjOperation::Log.as_str(), "log");
        assert_eq!(JjOperation::Rebase.as_str(), "rebase");
        assert_eq!(JjOperation::EvalChange.as_str(), "eval_change");
    }

    #[test]
    fn test_operation_subcommands() {
        assert_eq!(JjOperation::Status.jj_subcommand(), "status");
        assert_eq!(JjOperation::Diff.jj_subcommand(), "diff");
        assert_eq!(JjOperation::Log.jj_subcommand(), "log");
        assert_eq!(JjOperation::Rebase.jj_subcommand(), "rebase");
        assert_eq!(JjOperation::EvalChange.jj_subcommand(), "diff");
    }

    #[test]
    fn test_workspace_spec_defaults() {
        let spec = JjWorkspaceSpec::new("repo-1", "/workspace");
        assert_eq!(spec.template, DEFAULT_TEMPLATE);
        assert_eq!(spec.vcpus, DEFAULT_VCPUS);
        assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn test_task_spec_defaults() {
        let task = JjTaskSpec::new("j0", JjOperation::Status, "jj");
        assert!(!task.job_id.is_empty());
        assert_eq!(task.operation, JjOperation::Status);
        assert!(task.revset.is_none());
        assert!(task.destination_rev.is_none());
        assert!(task.verify_cmd.is_none());
        assert!(!task.ignore_working_copy);
        assert!(task.cwd.is_none());
        assert!(task.env.is_empty());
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
        let k1 = derive_cache_key(&[(".jj/config", b"x".as_slice())]);
        let k2 = derive_cache_key(&[(".jj/config", b"x".as_slice())]);
        let k3 = derive_cache_key(&[(".jj/config", b"y".as_slice())]);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
    }
}