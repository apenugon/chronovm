//! Pure-Rust community runner crate for [vercel/turborepo](https://github.com/vercel/turborepo)
//! ("The build system for coding agents"): warm-snapshot a monorepo with
//! `node_modules` + `.turbo` cache **once** in a bare-metal AMD Zen 5 Linux 6.12
//! KVM microVM on ChronoVM, fan out parallel Turborepo package tasks or agent
//! verification branches via Merkle CoW fork up to 32 vCPU, and freeze warm
//! caches at `$0/hr` between runs.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create,
//!   exec (sentinel-framed exit codes), base64 file R/W, Merkle CoW
//!   checkpoint, fork, sleep, wake, idempotent destroy, and destroy-all
//!   teardown.
//! - **[`TurboTaskSpec`] / [`TurboCacheSnapshot`] / [`TurboTaskOutcome`] /
//!   [`TurboFanoutReport`]**: domain types for monorepo task fanout —
//!   `--filter=<pkg>` command generation, POSIX `export` env wrapping,
//!   lockfile-keyed warm caches, and pass/fail tallies.
//! - **[`TurboRunner`] trait / [`ChronoVmTurboRunner`]**: the warm-cache
//!   lifecycle — `prepare_monorepo`, `put_workspace_file`, `get_workspace_file`,
//!   `run_turbo_task`, `snapshot_warm_cache`, `fanout_tasks_cow` (isolated
//!   engine clones forked from the warm checkpoint), `freeze_warm_cache` at
//!   `$0/hr`, `wake_warm_cache`, `teardown_workspace`, `teardown_all`.
//!
//! # Example
//!
//! ```rust,no_run
//! use turborepo_chronovm_runner::{
//!     ChronoVmTurboRunner, TurboRunner, TurboTaskSpec, TurboSizing,
//!     PrepareMonorepoRequest,
//! };
//!
//! # async fn example() -> Result<(), turborepo_chronovm_runner::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"turbo-agent","purpose":"monorepo"}'
//! let runner = ChronoVmTurboRunner::from_api_key("cvm_trk_demo_key")?;
//!
//! // Warm the monorepo once: provision a microVM, install node_modules,
//! // run a full `turbo run build` to populate `.turbo` cache.
//! let snapshot = runner
//!     .prepare_monorepo(&PrepareMonorepoRequest::new("acme-monorepo", "sha256:lockfile"))
//!     .await?;
//! assert!(!snapshot.workspace_id.is_empty());
//!
//! // Sync monorepo files into the warm workspace (base64 transport).
//! runner
//!     .put_workspace_file(
//!         "acme-monorepo",
//!         "/workspace/package.json",
//!         b"{\"name\": \"acme\"}",
//!     )
//!     .await?;
//!
//! // Run one Turborepo task with POSIX env + cwd support.
//! let outcome = runner
//!     .run_turbo_task(
//!         "acme-monorepo",
//!         &TurboTaskSpec::new("build")
//!             .with_filter("@acme/web")
//!             .with_env("NODE_ENV", "production")
//!             .with_timeout(600),
//!     )
//!     .await?;
//! assert!(outcome.is_success());
//!
//! // Snapshot the warm monorepo (Merkle CoW).
//! let snapshot = runner.snapshot_warm_cache("acme-monorepo").await?;
//!
//! // Fan out two parallel CoW branches (up to 32 vCPU on Pro) running
//! // package-filtered tasks.
//! let report = runner
//!     .fanout_tasks_cow(
//!         &snapshot,
//!         &[
//!             TurboTaskSpec::new("test").with_filter("@acme/web"),
//!             TurboTaskSpec::new("lint").with_filter("@acme/api"),
//!         ],
//!         &TurboSizing { vcpus: 32, mem_mib: 8192 },
//!     )
//!     .await?;
//! assert_eq!(report.total(), 2);
//!
//! // Freeze the warm cache at $0/hr between runs, then wake it.
//! runner.freeze_warm_cache("acme-monorepo").await?;
//! runner.wake_warm_cache("acme-monorepo").await?;
//!
//! // Tear everything down idempotently.
//! runner.teardown_workspace("acme-monorepo").await?;
//! runner.teardown_all().await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod turbo;

pub use client::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export, build_mkdir_script,
    build_read_file_script, build_wrapped_command, build_write_file_script, decode_base64_lenient,
    encode_base64, extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error,
    map_transport_error, shell_quote, ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse,
    DaemonCreate, DaemonExec, ExecOutcome, ExecRequestPayload, ExecResponse, API_KEY_ENV,
    BASE_URL_ENV, CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE,
    DEFAULT_VCPUS, DEFAULT_WORKSPACE_DIR, EXIT_SENTINEL_PREFIX, UNKNOWN_EXIT_CODE,
    WORKSPACE_DIR_ENV,
};

pub use engine::ChronoVmEngine;

pub use error::{Error, ErrorKind};

pub use turbo::{
    build_turbo_command, ChronoVmTurboRunner, PrepareMonorepoRequest, TurboCacheSnapshot,
    TurboFanoutReport, TurboRunner, TurboSizing, TurboTaskOutcome, TurboTaskSpec,
    WorkspaceRecord, MAX_FANOUT_VCPUS,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
        let sizing = TurboSizing::default();
        assert!(sizing.vcpus > 0);
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
    }

    #[test]
    fn test_max_fanout_vcpus() {
        assert_eq!(MAX_FANOUT_VCPUS, 32);
    }

    #[test]
    fn test_task_spec_defaults() {
        let spec = TurboTaskSpec::new("build");
        assert_eq!(spec.task_name, "build");
        assert!(spec.package_filter.is_empty());
        assert!(spec.extra_args.is_empty());
        assert!(spec.cwd.is_none());
        assert!(spec.env.is_empty());
        assert!(spec.timeout_secs.is_none());
        assert_eq!(spec.env_len(), 0);
    }

    #[test]
    fn test_sizing_clamped_ceiling() {
        let sizing = TurboSizing { vcpus: 64, mem_mib: 1024 };
        let clamped = sizing.clamped();
        assert_eq!(clamped.vcpus, MAX_FANOUT_VCPUS);
        assert_eq!(clamped.mem_mib, 1024);
    }
}