//! Pure-Rust community adapter crate for [foundry-rs/foundry](https://github.com/foundry-rs/foundry)
//! (blazing-fast Rust Ethereum smart-contract toolchain): compile Solidity
//! contracts and warm `out/` + `cache/` once inside an isolated bare-metal AMD
//! Zen 5 Linux 6.12 KVM microVM on ChronoVM, snapshot the warm build cache via
//! Merkle CoW, fan out parallel `forge test` / fuzz / invariant / gas-snapshot
//! shards (up to 32 vCPU) with hardware isolation for untrusted audits and FFI
//! cheatcodes, and freeze warm workspaces at `$0/hr`.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create, exec
//!   (sentinel-framed exit codes), base64 file R/W, Merkle CoW checkpoint,
//!   fork, sleep, wake, idempotent destroy, and destroy-all teardown.
//! - **[`ChronoVmClient`]**: the thin Bearer-auth HTTP transport wrapper
//!   (zero OpenSSL via `rustls-tls`).
//! - **[`FoundryKvmRunner`] trait / [`ChronoVmFoundryRunner`]**: the workspace
//!   & job lifecycle — `provision_workspace`, `sync_foundry_toml`,
//!   `read_workspace_file`, `run_job` (POSIX `export` env + cwd +
//!   `forge test/build/coverage/snapshot` rendering), `snapshot_compiled_workspace`,
//!   `fanout_shards_cow` (N parallel CoW branches from isolated engine clones,
//!   each registered on BOTH the parent engine and the parent domain tracker
//!   map), `freeze_workspace` at `$0/hr`, `wake_workspace`, `destroy_workspace`,
//!   `destroy_all`.
//! - **[`FoundryWorkspaceSpec`] / [`ForgeJobSpec`] / [`build_forge_command`] /
//!   [`ForgeJobOutcome`] / [`ForgeFanoutReport`] / [`FoundryWorkspace`] /
//!   [`FoundryWorkspaceSnapshot`] / [`ForgeAction`] / [`ForgeArtifactKind`] /
//!   [`FoundryEnvReason`]**: structured workspace, job, snapshot, and fanout
//!   data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use foundry_chronovm_runner::{
//!     build_forge_command, ChronoVmFoundryRunner, ForgeAction, ForgeJobSpec, FoundryKvmRunner,
//!     FoundryWorkspaceSpec,
//! };
//!
//! # async fn example() -> Result<(), foundry_chronovm_runner::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"forge-tests","purpose":"shard-fanout"}'
//! let runner = ChronoVmFoundryRunner::from_api_key("cvm_trk_demo_key")?;
//!
//! // Provision a hardware-isolated warm builder workspace microVM.
//! let ws = runner
//!     .provision_workspace(&FoundryWorkspaceSpec::new("foundry-dev-1", "/workspace").with_env(
//!         "CI",
//!         "true",
//!     ))
//!     .await?;
//! assert!(!ws.sandbox_id.is_empty());
//!
//! // Sync a foundry.toml into the microVM.
//! runner
//!     .sync_foundry_toml(
//!         "foundry-dev-1",
//!         r#"[profile.default]
//! src = "src"
//! test = "test"
//! "#,
//!     )
//!     .await?;
//!
//! // Compile Solidity once to warm `out/` + `cache/`.
//! runner
//!     .run_job(
//!         "foundry-dev-1",
//!         &ForgeJobSpec::new("build-0", "/usr/local/bin/forge")
//!             .with_action(ForgeAction::Build)
//!             .with_timeout(900),
//!     )
//!     .await?;
//!
//! // Run a fuzz test shard (POSIX env + cwd honored).
//! let outcome = runner
//!     .run_job(
//!         "foundry-dev-1",
//!         &ForgeJobSpec::new("test-0", "forge")
//!             .with_action(ForgeAction::Test)
//!             .with_match_contract("TokenTest")
//!             .with_fuzz_runs(256)
//!             .with_json_output(true),
//!     )
//!     .await?;
//! assert!(outcome.is_success());
//!
//! // Read a workspace artifact back out.
//! let bytes = runner
//!     .read_workspace_file("foundry-dev-1", "/workspace/out/Token.sol/Token.json")
//!     .await?;
//! assert!(!bytes.is_empty());
//!
//! // Snapshot the warm build cache (Merkle CoW) with a dedup cache key.
//! let snap = runner
//!     .snapshot_compiled_workspace("foundry-dev-1", "after-warm")
//!     .await?;
//!
//! // Fan out parallel CoW branches across the shard matrix.
//! let report = runner
//!     .fanout_shards_cow(
//!         "foundry-dev-1",
//!         &snap,
//!         &[
//!             ForgeJobSpec::new("invariant-shard", "forge")
//!                 .with_action(ForgeAction::Test)
//!                 .with_fuzz_runs(512),
//!             ForgeJobSpec::new("gas-shard", "forge")
//!                 .with_action(ForgeAction::Snapshot),
//!         ],
//!     )
//!     .await?;
//! assert_eq!(report.outcomes.len(), 2);
//!
//! // Freeze the idle workspace at $0/hr, then wake it.
//! runner.freeze_workspace("foundry-dev-1").await?;
//! runner.wake_workspace("foundry-dev-1").await?;
//!
//! // Tear everything down idempotently.
//! runner.destroy_workspace("foundry-dev-1").await?;
//! runner.destroy_all().await?;
//!
//! // The forge CLI rendering is safe for POSIX sh (every token quoted).
//! let cmd = build_forge_command(
//!     &ForgeJobSpec::new("render-check", "forge")
//!         .with_action(ForgeAction::Test)
//!         .with_match_contract("TokenTest"),
//! )?;
//! assert!(cmd.contains("--match-contract 'TokenTest'"));
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod foundry;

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

pub use foundry::{
    build_forge_command, derive_cache_key, ChronoVmFoundryRunner, ForgeAction, ForgeArtifactKind,
    ForgeFanoutReport, ForgeJobOutcome, ForgeJobSpec, FoundryEnvReason, FoundryKvmRunner,
    FoundryWorkspace, FoundryWorkspaceSnapshot, FoundryWorkspaceSpec, DEFAULT_FOUNDRY_WORKDIR,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> FoundryEnvReason = || FoundryEnvReason::IdleCostFreeze;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_env_reason_variants() {
        assert_eq!(FoundryEnvReason::ParallelCoWFanout.as_str(), "parallel_cow_fanout");
        assert_eq!(FoundryEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
        assert_eq!(FoundryEnvReason::UntrustedAudits.as_str(), "untrusted_audits");
        assert_eq!(
            FoundryEnvReason::SolcToolchainRequired.as_str(),
            "solc_toolchain_required"
        );
        assert_eq!(
            FoundryEnvReason::FfiCheatcodeIsolation.as_str(),
            "ffi_cheatcode_isolation"
        );
        assert_eq!(
            FoundryEnvReason::ExplicitPolicyOverride.as_str(),
            "explicit_policy_override"
        );
    }

    #[test]
    fn test_forge_action_variants() {
        assert_eq!(ForgeAction::Build.as_str(), "build");
        assert_eq!(ForgeAction::Test.as_str(), "test");
        assert_eq!(ForgeAction::Coverage.as_str(), "coverage");
        assert_eq!(ForgeAction::Snapshot.as_str(), "snapshot");
    }

    #[test]
    fn test_workspace_spec_defaults() {
        let spec = FoundryWorkspaceSpec::new("env-1", "/workspace");
        assert_eq!(spec.template, DEFAULT_TEMPLATE);
        assert_eq!(spec.vcpus, DEFAULT_VCPUS);
        assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn test_job_spec_defaults() {
        let job = ForgeJobSpec::new("j0", "forge");
        assert_eq!(job.action, ForgeAction::Build);
        assert!(job.match_contract.is_none());
        assert!(job.match_test.is_none());
        assert!(job.fuzz_runs.is_none());
        assert!(job.fuzz_seed.is_none());
        assert!(!job.ffi);
        assert!(!job.json_output);
        assert!(job.profile.is_none());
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
        let k1 = derive_cache_key(&[("foundry.toml", b"x".as_slice())]);
        let k2 = derive_cache_key(&[("foundry.toml", b"x".as_slice())]);
        let k3 = derive_cache_key(&[("foundry.toml", b"y".as_slice())]);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
    }
}