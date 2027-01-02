//! Pure-Rust community adapter crate for [biomejs/biome](https://github.com/biomejs/biome)
//! (fast Rust toolchain for JS/TS/JSX/JSON/CSS formatting & linting): sync a
//! `biome.json` + repo snapshot into an isolated bare-metal AMD Zen 5 Linux
//! 6.12 KVM microVM on ChronoVM, snapshot the warm workspace once, fan out
//! parallel `biome check`/`lint`/`format` sharded checks across monorepo
//! packages via Merkle CoW (up to 32 vCPU), and freeze warm workspaces at
//! `$0/hr` between runs.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create, exec
//!   (sentinel-framed exit codes), base64 file R/W, Merkle CoW checkpoint,
//!   fork, sleep, wake, idempotent destroy, and destroy-all teardown.
//! - **[`ChronoVmClient`]**: the thin Bearer-auth HTTP transport wrapper
//!   (zero OpenSSL via `rustls-tls`).
//! - **[`BiomeKvmRunner`] trait / [`ChronoVmBiomeRunner`]**: the workspace &
//!   check lifecycle — `provision_workspace`, `sync_biome_config`,
//!   `read_workspace_file`, `run_check` (POSIX `export` env + cwd +
//!   `biome check/lint/format/ci` rendering), `snapshot_workspace`,
//!   `fanout_shards_cow` (N parallel CoW branches from isolated engine clones,
//!   each registered on BOTH the parent engine and the parent domain tracker
//!   map), `freeze_workspace` at `$0/hr`, `wake_workspace`, `destroy_workspace`,
//!   `destroy_all`.
//! - **[`BiomeWorkspaceSpec`] / [`BiomeCheckSpec`] / [`build_biome_command`] /
//!   [`BiomeCheckOutcome`] / [`BiomeFanoutReport`] / [`BiomeWorkspace`] /
//!   [`BiomeWorkspaceSnapshot`] / [`BiomeMode`]**: structured workspace, shard
//!   check, snapshot, and fanout data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use biome_chronovm_check::{
//!     BiomeCheckSpec, BiomeKvmRunner, BiomeMode, BiomeWorkspaceSpec,
//!     ChronoVmBiomeRunner,
//! };
//!
//! # async fn example() -> Result<(), biome_chronovm_check::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"biome-check","purpose":"linting"}'
//! let runner = ChronoVmBiomeRunner::from_api_key("cvm_trk_demo_key")?;
//!
//! // Provision a hardware-isolated warm workspace microVM.
//! let ws = runner
//!     .provision_workspace(
//!         &BiomeWorkspaceSpec::new("biome-dev-1", "/workspace")
//!             .with_env("CI", "true"),
//!     )
//!     .await?;
//! assert!(!ws.sandbox_id.is_empty());
//!
//! // Sync a biome.json into the microVM.
//! runner
//!     .sync_biome_config(
//!         "biome-dev-1",
//!         r#"{"linter":{"enabled":true},"formatter":{"enabled":true}}"#,
//!     )
//!     .await?;
//!
//! // Run a sharded `biome check` (POSIX env + cwd honored).
//! let outcome = runner
//!     .run_check(
//!         "biome-dev-1",
//!         &BiomeCheckSpec::new("shard-0", BiomeMode::Check, vec!["src".into()])
//!             .with_reporter_json()
//!             .with_timeout(300),
//!     )
//!     .await?;
//! assert!(outcome.is_success());
//!
//! // Read a workspace file back out.
//! let bytes = runner
//!     .read_workspace_file("biome-dev-1", "/workspace/biome.json")
//!     .await?;
//! assert!(!bytes.is_empty());
//!
//! // Snapshot the warm workspace (Merkle CoW) with a dedup cache key.
//! let snap = runner
//!     .snapshot_workspace("biome-dev-1", "after-sync")
//!     .await?;
//!
//! // Fan out two parallel CoW branches running Biome concurrently.
//! let report = runner
//!     .fanout_shards_cow(
//!         "biome-dev-1",
//!         &snap,
//!         &[
//!             BiomeCheckSpec::new("lint-core", BiomeMode::Lint, vec!["packages/core".into()]),
//!             BiomeCheckSpec::new("fmt-web", BiomeMode::Format, vec!["packages/web".into()]),
//!         ],
//!     )
//!     .await?;
//! assert_eq!(report.outcomes.len(), 2);
//!
//! // Freeze the idle workspace at $0/hr, then wake it.
//! runner.freeze_workspace("biome-dev-1").await?;
//! runner.wake_workspace("biome-dev-1").await?;
//!
//! // Tear everything down idempotently.
//! runner.destroy_workspace("biome-dev-1").await?;
//! runner.destroy_all().await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod biome;
pub mod client;
pub mod engine;
pub mod error;

pub use biome::{
    derive_cache_key, BiomeCheckOutcome, BiomeCheckSpec, BiomeEnvReason,
    BiomeFanoutReport, BiomeKvmRunner, BiomeMode, BiomeWorkspace, BiomeWorkspaceSnapshot,
    BiomeWorkspaceSpec, ChronoVmBiomeRunner, DEFAULT_BIOME_WORKDIR,
};

pub use client::{
    build_biome_command, build_command_with_timeout, build_env_and_cwd_command,
    build_env_export,
    build_mkdir_script, build_read_file_script, build_wrapped_command, build_write_file_script,
    decode_base64_lenient, encode_base64, extract_checkpoint_id, extract_exit_code,
    is_timeout_exit, map_status_error, map_transport_error, shell_quote, ChronoVmClient,
    ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DaemonCreate, DaemonExec,
    ExecOutcome, ExecRequestPayload, ExecResponse, API_KEY_ENV, BASE_URL_ENV, CMD_DONE_PREFIX,
    DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, DEFAULT_WORKDIR,
    EXIT_SENTINEL_PREFIX, MAX_FANOUT_WIDTH, UNKNOWN_EXIT_CODE, WORKDIR_ENV,
};

pub use engine::ChronoVmEngine;

pub use error::{Error, ErrorKind};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> BiomeEnvReason = || BiomeEnvReason::IdleCostFreeze;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_env_reason_variants() {
        assert_eq!(
            BiomeEnvReason::ParallelCoWFanout.as_str(),
            "parallel_cow_fanout"
        );
        assert_eq!(BiomeEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
        assert_eq!(
            BiomeEnvReason::UntrustedRepoSnapshots.as_str(),
            "untrusted_repo_snapshots"
        );
        assert_eq!(
            BiomeEnvReason::NativeToolchainRequired.as_str(),
            "native_toolchain_required"
        );
        assert_eq!(
            BiomeEnvReason::ExplicitPolicyOverride.as_str(),
            "explicit_policy_override"
        );
    }

    #[test]
    fn test_mode_variants() {
        assert_eq!(BiomeMode::Check.as_str(), "check");
        assert_eq!(BiomeMode::Lint.as_str(), "lint");
        assert_eq!(BiomeMode::Format.as_str(), "format");
        assert_eq!(BiomeMode::Ci.as_str(), "ci");
    }

    #[test]
    fn test_workspace_spec_defaults() {
        let spec = BiomeWorkspaceSpec::new("env-1", "/workspace");
        assert_eq!(spec.template, DEFAULT_TEMPLATE);
        assert_eq!(spec.vcpus, DEFAULT_VCPUS);
        assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn test_check_spec_defaults() {
        let check = BiomeCheckSpec::new("s0", BiomeMode::Check, vec!["src".into()]);
        assert!(!check.write);
        assert!(!check.unsafe_fixes);
        assert!(!check.reporter_json);
        assert!(check.config_path.is_none());
        assert!(check.cwd.is_none());
        assert!(check.env.is_empty());
        assert!(check.timeout_secs.is_none());
        assert!(check.validate().is_ok());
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
        let k1 = derive_cache_key(&[("biome.json", b"x".as_slice())]);
        let k2 = derive_cache_key(&[("biome.json", b"x".as_slice())]);
        let k3 = derive_cache_key(&[("biome.json", b"y".as_slice())]);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
    }
}