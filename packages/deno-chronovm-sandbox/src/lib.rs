//! Pure-Rust community adapter crate for [denoland/deno](https://github.com/denoland/deno)
//! (modern Rust runtime for TypeScript, JavaScript, and WebAssembly):
//! escalate untrusted Deno scripts, FFI/npm/subprocess workloads, and
//! parallel `deno test` shards into hardware-isolated bare-metal AMD Zen 5
//! Linux 6.12 KVM microVMs on ChronoVM, with warm `DENO_DIR` Merkle CoW
//! snapshots up to 32 vCPU and `$0/hr` idle freeze.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create, exec
//!   (sentinel-framed exit codes), base64 file R/W, Merkle CoW checkpoint,
//!   fork, sleep, wake, idempotent destroy, and destroy-all teardown.
//! - **[`ChronoVmClient`]**: the thin Bearer-auth HTTP transport wrapper
//!   (zero OpenSSL via `rustls-tls`).
//! - **[`DenoKvmSandbox`] trait / [`ChronoVmDenoSandbox`]**: the workspace &
//!   job lifecycle — `provision_workspace`, `sync_deno_json`,
//!   `read_workspace_file`, `run_job` (POSIX `export` env + cwd +
//!   `deno run/test/check/bench` rendering with least-privilege permission
//!   flags), `snapshot_deno_dir`, `fanout_jobs_cow` (N parallel CoW branches
//!   from isolated engine clones, each registered on BOTH the parent engine
//!   and the parent domain tracker map), `freeze_workspace` at `$0/hr`,
//!   `wake_workspace`, `destroy_workspace`, `destroy_all`.
//! - **[`DenoWorkspaceSpec`] / [`DenoJobSpec`] / [`build_deno_command`] /
//!   [`DenoJobOutcome`] / [`DenoFanoutReport`] / [`DenoWorkspace`] /
//!   [`DenoWorkspaceSnapshot`] / [`DenoSubcommand`] / [`DenoPermissionSet`] /
//!   [`DenoEnvReason`]**: structured workspace, job, snapshot, and fanout
//!   data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use deno_chronovm_sandbox::{
//!     build_deno_command, ChronoVmDenoSandbox, DenoJobSpec, DenoPermissionSet,
//!     DenoKvmSandbox, DenoSubcommand, DenoWorkspaceSpec,
//! };
//!
//! # async fn example() -> Result<(), deno_chronovm_sandbox::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"deno-jobs","purpose":"test-shards"}'
//! let sandbox = ChronoVmDenoSandbox::from_api_key("cvm_trk_demo_key")?;
//!
//! // Provision a hardware-isolated warm sandbox workspace microVM.
//! let ws = sandbox
//!     .provision_workspace(&DenoWorkspaceSpec::new("deno-dev-1", "/workspace").with_env(
//!         "CI",
//!         "true",
//!     ))
//!     .await?;
//! assert!(!ws.sandbox_id.is_empty());
//!
//! // Sync a deno.json into the microVM.
//! sandbox
//!     .sync_deno_json(
//!         "deno-dev-1",
//!         r#"{"tasks":{"test":"deno test"}}"#,
//!     )
//!     .await?;
//!
//! // Run an untrusted script with least-privilege permissions.
//! let outcome = sandbox
//!     .run_job(
//!         "deno-dev-1",
//!         &DenoJobSpec::new("run-0", DenoSubcommand::Run, "main.ts")
//!             .with_runner_cmd("/usr/local/bin/deno")
//!             .with_permissions(
//!                 DenoPermissionSet::none()
//!                     .with_read(vec!["/workspace".to_string()]),
//!             )
//!             .with_timeout(120),
//!     )
//!     .await?;
//! assert!(outcome.is_success());
//!
//! // Read a job-produced file back out.
//! let bytes = sandbox
//!     .read_workspace_file("deno-dev-1", "/workspace/output.txt")
//!     .await?;
//! assert!(!bytes.is_empty());
//!
//! // Snapshot the warm DENO_DIR cache (Merkle CoW) with a dedup cache key.
//! let snap = sandbox
//!     .snapshot_deno_dir("deno-dev-1", "after-warm")
//!     .await?;
//!
//! // Fan out two parallel CoW branches: test shards.
//! let report = sandbox
//!     .fanout_jobs_cow(
//!         "deno-dev-1",
//!         &snap,
//!         &[
//!             DenoJobSpec::new("shard-a", DenoSubcommand::Test, "test_a.ts")
//!                 .with_runner_cmd("/usr/local/bin/deno"),
//!             DenoJobSpec::new("shard-b", DenoSubcommand::Test, "test_b.ts")
//!                 .with_runner_cmd("/usr/local/bin/deno"),
//!         ],
//!     )
//!     .await?;
//! assert_eq!(report.outcomes.len(), 2);
//!
//! // Freeze the idle workspace at $0/hr, then wake it.
//! sandbox.freeze_workspace("deno-dev-1").await?;
//! sandbox.wake_workspace("deno-dev-1").await?;
//!
//! // Tear everything down idempotently.
//! sandbox.destroy_workspace("deno-dev-1").await?;
//! sandbox.destroy_all().await?;
//!
//! // The job CLI rendering is safe for POSIX sh (every token quoted).
//! let cmd = build_deno_command(
//!     &DenoJobSpec::new("render-check", DenoSubcommand::Check, "main.ts")
//!         .with_runner_cmd("/usr/local/bin/deno"),
//! )?;
//! assert!(cmd.contains("'check'") && cmd.contains("'main.ts'"));
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod deno;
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

pub use deno::{
    build_deno_command, derive_cache_key, ChronoVmDenoSandbox, DenoEnvReason, DenoFanoutReport,
    DenoJobOutcome, DenoJobSpec, DenoKvmSandbox, DenoPermissionSet, DenoSubcommand, DenoWorkspace,
    DenoWorkspaceSnapshot, DenoWorkspaceSpec, DEFAULT_DENO_WORKDIR,
};

pub use engine::ChronoVmEngine;

pub use error::{Error, ErrorKind};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> DenoEnvReason = || DenoEnvReason::IdleCostFreeze;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_env_reason_variants() {
        assert_eq!(DenoEnvReason::ParallelCoWFanout.as_str(), "parallel_cow_fanout");
        assert_eq!(DenoEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
        assert_eq!(DenoEnvReason::UntrustedPullRequests.as_str(), "untrusted_pull_requests");
        assert_eq!(
            DenoEnvReason::NativeIsolationRequired.as_str(),
            "native_isolation_required"
        );
        assert_eq!(
            DenoEnvReason::ExplicitPolicyOverride.as_str(),
            "explicit_policy_override"
        );
    }

    #[test]
    fn test_subcommand_variants() {
        assert_eq!(DenoSubcommand::Run.as_str(), "run");
        assert_eq!(DenoSubcommand::Test.as_str(), "test");
        assert_eq!(DenoSubcommand::Check.as_str(), "check");
        assert_eq!(DenoSubcommand::Bench.as_str(), "bench");
    }

    #[test]
    fn test_workspace_spec_defaults() {
        let spec = DenoWorkspaceSpec::new("env-1", "/workspace");
        assert_eq!(spec.template, DEFAULT_TEMPLATE);
        assert_eq!(spec.vcpus, DEFAULT_VCPUS);
        assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn test_job_spec_defaults() {
        let job = DenoJobSpec::new("j0", DenoSubcommand::Run, "main.ts");
        assert_eq!(job.runner_cmd, "deno");
        assert_eq!(job.subcommand, DenoSubcommand::Run);
        assert!(!job.permissions.allow_run);
        assert!(!job.permissions.allow_ffi);
        assert!(job.args.is_empty());
        assert!(job.config_path.is_none());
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
        let k1 = derive_cache_key(&[("deno.json", b"x".as_slice())]);
        let k2 = derive_cache_key(&[("deno.json", b"x".as_slice())]);
        let k3 = derive_cache_key(&[("deno.json", b"y".as_slice())]);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
    }
}