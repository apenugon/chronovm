//! Pure-Rust community adapter crate for [oxc-project/oxc](https://github.com/oxc-project/oxc)
//! (MIT): sync `.oxlintrc.json` and source files into an isolated bare-metal AMD Zen 5 Linux 6.12
//! KVM microVM on ChronoVM, snapshot the warm workspace once, fan out parallel
//! `oxlint` rule-category / package-shard sweeps via Merkle CoW (up to 32 vCPU), and freeze idle
//! workspaces at `$0/hr` between runs.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create, exec
//!   (sentinel-framed exit codes), base64 file R/W, Merkle CoW checkpoint,
//!   fork, sleep, wake, idempotent destroy, and destroy-all teardown.
//! - **[`ChronoVmClient`]**: the thin Bearer-auth HTTP transport wrapper
//!   (zero OpenSSL via `rustls-tls`).
//! - **[`OxlintKvmRunner`] trait / [`ChronoVmOxlintRunner`]**: the workspace &
//!   sweep lifecycle — `provision_workspace`, `sync_oxlint_config`,
//!   `read_workspace_file`, `run_sweep` (POSIX `export` env + cwd +
//!   rule-severity rendering), `snapshot_workspace`, `fanout_sweeps_cow`
//!   (N parallel CoW branches from isolated engine clones, each registered on
//!   BOTH the parent engine and the parent domain tracker map),
//!   `freeze_workspace` at `$0/hr`, `wake_workspace`, `destroy_workspace`,
//!   `destroy_all`.
//! - **[`OxlintWorkspaceSpec`] / [`OxlintSweepSpec`] / [`build_oxlint_command`] /
//!   [`OxlintSweepOutcome`] / [`OxlintFanoutReport`] / [`OxlintWorkspace`] /
//!   [`OxlintWorkspaceSnapshot`]**: structured workspace, sweep, snapshot,
//!   and fanout data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use oxc_chronovm_linter::{
//!     ChronoVmOxlintRunner, OxlintKvmRunner, OxlintSweepSpec, OxlintWorkspaceSpec,
//!     OxlintSeverity,
//! };
//!
//! # async fn example() -> Result<(), oxc_chronovm_linter::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"oxc-linter","purpose":"linting"}'
//! let runner = ChronoVmOxlintRunner::from_api_key("cvm_trk_demo_key")?;
//!
//! // Provision a hardware-isolated warm workspace microVM.
//! let ws = runner
//!     .provision_workspace(
//!         &OxlintWorkspaceSpec::new("oxc-dev-1", "/workspace")
//!             .with_env("CI", "true"),
//!     )
//!     .await?;
//! assert!(!ws.sandbox_id.is_empty());
//!
//! // Sync a .oxlintrc.json into the microVM.
//! runner
//!     .sync_oxlint_config(
//!         "oxc-dev-1",
//!         r#"{"rules": {"no-unused-vars": "error", "eqeqeq": "warn"}}"#,
//!     )
//!     .await?;
//!
//! // Run an `oxlint` sweep (POSIX env + cwd + rule severities honored).
//! let outcome = runner
//!     .run_sweep(
//!         "oxc-dev-1",
//!         &OxlintSweepSpec::new("lint-main", vec!["src/".to_string()])
//!             .with_rules([(OxlintSeverity::Deny, "no-unused-vars".to_string())])
//!             .with_env("OXLINT_ENV", "remote-kvm")
//!             .with_timeout(300),
//!     )
//!     .await?;
//! assert!(outcome.is_success());
//!
//! // Read a workspace file back out.
//! let bytes = runner
//!     .read_workspace_file("oxc-dev-1", "/workspace/.oxlintrc.json")
//!     .await?;
//! assert!(!bytes.is_empty());
//!
//! // Snapshot the warm workspace (Merkle CoW) with a dedup cache key.
//! let snap = runner.snapshot_workspace("oxc-dev-1", "after-sync").await?;
//!
//! // Fan out two parallel CoW branches running `oxlint` concurrently.
//! let report = runner
//!     .fanout_sweeps_cow(
//!         "oxc-dev-1",
//!         &snap,
//!         &[
//!             OxlintSweepSpec::new("lint-category-a", vec!["src/".to_string()]),
//!             OxlintSweepSpec::new("lint-category-b", vec!["tests/".to_string()]),
//!         ],
//!     )
//!     .await?;
//! assert_eq!(report.outcomes.len(), 2);
//!
//! // Freeze the idle workspace at $0/hr, then wake it.
//! runner.freeze_workspace("oxc-dev-1").await?;
//! runner.wake_workspace("oxc-dev-1").await?;
//!
//! // Tear everything down idempotently.
//! runner.destroy_workspace("oxc-dev-1").await?;
//! runner.destroy_all().await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod linter;

pub use client::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export,
    build_oxlint_command, build_mkdir_script, build_read_file_script, build_wrapped_command,
    build_write_file_script, decode_base64_lenient, encode_base64, extract_checkpoint_id,
    extract_exit_code, is_timeout_exit, map_status_error, map_transport_error, shell_quote,
    ChronoVmClient, ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DaemonCreate,
    DaemonExec, ExecOutcome, ExecRequestPayload, ExecResponse, OxlintSeverity, OxlintSweepSpec,
    API_KEY_ENV, BASE_URL_ENV, CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_MEM_MIB,
    DEFAULT_TEMPLATE, DEFAULT_VCPUS, DEFAULT_WORKDIR, EXIT_SENTINEL_PREFIX, MAX_FANOUT_WIDTH,
    UNKNOWN_EXIT_CODE, WORKDIR_ENV,
};

pub use engine::ChronoVmEngine;

pub use error::{Error, ErrorKind};

pub use linter::{
    derive_cache_key, ChronoVmOxlintRunner, OxlintEnvReason, OxlintFanoutReport,
    OxlintKvmRunner, OxlintSweepOutcome, OxlintWorkspace, OxlintWorkspaceSnapshot,
    OxlintWorkspaceSpec, DEFAULT_OXLINT_WORKDIR,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> OxlintEnvReason = || OxlintEnvReason::IdleCostFreeze;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_env_reason_variants() {
        assert_eq!(
            OxlintEnvReason::ParallelCoWFanout.as_str(),
            "parallel_cow_fanout"
        );
        assert_eq!(OxlintEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
        assert_eq!(
            OxlintEnvReason::UntrustedSourceFiles.as_str(),
            "untrusted_source_files"
        );
        assert_eq!(
            OxlintEnvReason::NativeToolchainRequired.as_str(),
            "native_toolchain_required"
        );
        assert_eq!(
            OxlintEnvReason::ExplicitPolicyOverride.as_str(),
            "explicit_policy_override"
        );
    }

    #[test]
    fn test_workspace_spec_defaults() {
        let spec = OxlintWorkspaceSpec::new("env-1", "/workspace");
        assert_eq!(spec.template, DEFAULT_TEMPLATE);
        assert_eq!(spec.vcpus, DEFAULT_VCPUS);
        assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn test_sweep_spec_defaults() {
        let sweep = OxlintSweepSpec::new("lint-1", vec!["src/".to_string()]);
        assert!(sweep.cwd.is_none());
        assert!(sweep.env.is_empty());
        assert!(sweep.rules.is_empty());
        assert!(!sweep.fix);
        assert!(!sweep.format_json);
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
        let k1 = derive_cache_key(&[(".oxlintrc.json", b"{}".as_slice())]);
        let k2 = derive_cache_key(&[(".oxlintrc.json", b"{}".as_slice())]);
        let k3 = derive_cache_key(&[(".oxlintrc.json", b"{\"rules\":{}}".as_slice())]);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
    }
}