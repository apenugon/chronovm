//! Pure-Rust community adapter crate for [casey/just](https://github.com/casey/just)
//! (MIT): sync a justfile into an isolated bare-metal AMD Zen 5 Linux 6.12
//! KVM microVM on ChronoVM, snapshot the warm workspace once, fan out parallel
//! `just <recipe>` runs via Merkle CoW (up to 32 vCPU), and freeze idle
//! workspaces at `$0/hr` between runs.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create, exec
//!   (sentinel-framed exit codes), base64 file R/W, Merkle CoW checkpoint,
//!   fork, sleep, wake, idempotent destroy, and destroy-all teardown.
//! - **[`ChronoVmClient`]**: the thin Bearer-auth HTTP transport wrapper
//!   (zero OpenSSL via `rustls-tls`).
//! - **[`JustKvmRunner`] trait / [`ChronoVmJustRunner`]**: the workspace &
//!   recipe lifecycle — `provision_workspace`, `sync_justfile`,
//!   `read_workspace_file`, `run_recipe` (POSIX `export` env + cwd +
//!   `just var=val` rendering), `snapshot_workspace`, `fanout_recipes_cow`
//!   (N parallel CoW branches from isolated engine clones, each registered on
//!   BOTH the parent engine and the parent domain tracker map),
//!   `freeze_workspace` at `$0/hr`, `wake_workspace`, `destroy_workspace`,
//!   `destroy_all`.
//! - **[`JustWorkspaceSpec`] / [`JustRecipeSpec`] / [`build_just_command`] /
//!   [`JustRecipeOutcome`] / [`JustFanoutReport`] / [`JustWorkspace`] /
//!   [`JustWorkspaceSnapshot`]**: structured workspace, recipe, snapshot,
//!   and fanout data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use just_chronovm_runner::{
//!     ChronoVmJustRunner, JustKvmRunner, JustRecipeSpec, JustWorkspaceSpec,
//! };
//!
//! # async fn example() -> Result<(), just_chronovm_runner::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"just-runner","purpose":"task-runner"}'
//! let runner = ChronoVmJustRunner::from_api_key("cvm_trk_demo_key")?;
//!
//! // Provision a hardware-isolated warm workspace microVM.
//! let ws = runner
//!     .provision_workspace(
//!         &JustWorkspaceSpec::new("just-dev-1", "/workspace")
//!             .with_env("CI", "true"),
//!     )
//!     .await?;
//! assert!(!ws.sandbox_id.is_empty());
//!
//! // Sync a justfile into the microVM.
//! runner
//!     .sync_justfile(
//!         "just-dev-1",
//!         "build:\n    cargo build --release\n",
//!     )
//!     .await?;
//!
//! // Run a `just` recipe (POSIX env + cwd + var=val honored).
//! let outcome = runner
//!     .run_recipe(
//!         "just-dev-1",
//!         &JustRecipeSpec::new("build")
//!             .with_var("target", "release")
//!             .with_env("JUST_ENV", "remote-kvm")
//!             .with_timeout(300),
//!     )
//!     .await?;
//! assert!(outcome.is_success());
//!
//! // Read a workspace file back out.
//! let bytes = runner
//!     .read_workspace_file("just-dev-1", "/workspace/justfile")
//!     .await?;
//! assert!(!bytes.is_empty());
//!
//! // Snapshot the warm workspace (Merkle CoW) with a dedup cache key.
//! let snap = runner.snapshot_workspace("just-dev-1", "after-build").await?;
//!
//! // Fan out two parallel CoW branches running `just` concurrently.
//! let report = runner
//!     .fanout_recipes_cow(
//!         "just-dev-1",
//!         &snap,
//!         &[
//!             JustRecipeSpec::new("test-a"),
//!             JustRecipeSpec::new("test-b"),
//!         ],
//!     )
//!     .await?;
//! assert_eq!(report.outcomes.len(), 2);
//!
//! // Freeze the idle workspace at $0/hr, then wake it.
//! runner.freeze_workspace("just-dev-1").await?;
//! runner.wake_workspace("just-dev-1").await?;
//!
//! // Tear everything down idempotently.
//! runner.destroy_workspace("just-dev-1").await?;
//! runner.destroy_all().await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod just;

pub use client::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export,
    build_just_command, build_mkdir_script, build_read_file_script, build_wrapped_command,
    build_write_file_script, decode_base64_lenient, encode_base64, extract_checkpoint_id,
    extract_exit_code, is_timeout_exit, map_status_error, map_transport_error, shell_quote,
    ChronoVmClient, ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DaemonCreate,
    DaemonExec, ExecOutcome, ExecRequestPayload, ExecResponse, API_KEY_ENV, BASE_URL_ENV,
    CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
    DEFAULT_WORKDIR, EXIT_SENTINEL_PREFIX, MAX_FANOUT_WIDTH, UNKNOWN_EXIT_CODE, WORKDIR_ENV,
};

pub use engine::ChronoVmEngine;

pub use error::{Error, ErrorKind};

pub use just::{
    derive_cache_key, ChronoVmJustRunner, JustEnvReason, JustFanoutReport, JustKvmRunner,
    JustRecipeOutcome, JustRecipeSpec, JustWorkspace, JustWorkspaceSnapshot, JustWorkspaceSpec,
    DEFAULT_JUST_WORKDIR,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> JustEnvReason = || JustEnvReason::IdleCostFreeze;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_env_reason_variants() {
        assert_eq!(
            JustEnvReason::ParallelCoWFanout.as_str(),
            "parallel_cow_fanout"
        );
        assert_eq!(JustEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
        assert_eq!(
            JustEnvReason::UntrustedRecipeDefinitions.as_str(),
            "untrusted_recipe_definitions"
        );
        assert_eq!(
            JustEnvReason::NativeToolchainRequired.as_str(),
            "native_toolchain_required"
        );
        assert_eq!(
            JustEnvReason::ExplicitPolicyOverride.as_str(),
            "explicit_policy_override"
        );
    }

    #[test]
    fn test_workspace_spec_defaults() {
        let spec = JustWorkspaceSpec::new("env-1", "/workspace");
        assert_eq!(spec.template, DEFAULT_TEMPLATE);
        assert_eq!(spec.vcpus, DEFAULT_VCPUS);
        assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn test_recipe_spec_defaults() {
        let recipe = JustRecipeSpec::new("build");
        assert!(recipe.cwd.is_none());
        assert!(recipe.env.is_empty());
        assert!(recipe.args.is_empty());
        assert!(recipe.vars.is_empty());
        assert!(recipe.timeout_secs.is_none());
        assert!(recipe.validate().is_ok());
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
        let k1 = derive_cache_key(&[("justfile", b"x".as_slice())]);
        let k2 = derive_cache_key(&[("justfile", b"x".as_slice())]);
        let k3 = derive_cache_key(&[("justfile", b"y".as_slice())]);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
    }
}