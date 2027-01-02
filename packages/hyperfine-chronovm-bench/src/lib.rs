//! Pure-Rust community adapter crate for [sharkdp/hyperfine](https://github.com/sharkdp/hyperfine)
//! (command-line benchmarking tool written in Rust): stage a build/repo once
//! inside an isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVM on ChronoVM,
//! snapshot the warm workspace via Merkle CoW, fan out parallel A/B commit or
//! parameter-sweep `hyperfine` microbenchmark shards (up to 32 vCPU, hardware
//! isolation, JSON/Markdown/CSV export), and freeze warm benchmark workspaces
//! at `$0/hr`.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create, exec
//!   (sentinel-framed exit codes), base64 file R/W, Merkle CoW checkpoint,
//!   fork, sleep, wake, idempotent destroy, and destroy-all teardown.
//! - **[`ChronoVmClient`]**: the thin Bearer-auth HTTP transport wrapper
//!   (zero OpenSSL via `rustls-tls`).
//! - **[`HyperfineKvmBench`] trait / [`ChronoVmHyperfineBench`]**: the
//!   workspace & benchmark lifecycle — `provision_workspace`, `sync_bench_script`,
//!   `read_export_file`, `run_bench` (POSIX `export` env + cwd +
//!   `hyperfine --warmup ... --min-runs ... --export-json ...`),
//!   `snapshot_bench_workspace`, `fanout_benches_cow` (N parallel CoW branches
//!   from isolated engine clones, each registered on BOTH the parent engine and
//!   the parent domain tracker map), `freeze_workspace` at `$0/hr`,
//!   `wake_workspace`, `destroy_workspace`, `destroy_all`.
//! - **[`HyperfineWorkspaceSpec`] / [`HyperfineBenchSpec`] /
//!   [`build_hyperfine_command`] / [`HyperfineBenchOutcome`] /
//!   [`HyperfineFanoutReport`] / [`HyperfineWorkspace`] /
//!   [`HyperfineWorkspaceSnapshot`] / [`HyperfineExportFormat`] /
//!   [`HyperfineBenchReason`]**: structured workspace, benchmark, snapshot, and
//!   fanout data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use hyperfine_chronovm_bench::{
//!     build_hyperfine_command, ChronoVmHyperfineBench, HyperfineBenchSpec,
//!     HyperfineExportFormat, HyperfineKvmBench, HyperfineWorkspaceSpec,
//! };
//!
//! # async fn example() -> Result<(), hyperfine_chronovm_bench::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"hyperfine-bench","purpose":"bench-fanout"}'
//! let bench = ChronoVmHyperfineBench::from_api_key("cvm_trk_demo_key")?;
//!
//! // Provision a hardware-isolated benchmark microVM.
//! let ws = bench
//!     .provision_workspace(&HyperfineWorkspaceSpec::new("hyperfine-dev-1", "/workspace").with_env(
//!         "CI",
//!         "true",
//!     ))
//!     .await?;
//! assert!(!ws.sandbox_id.is_empty());
//!
//! // Stage a bench script into the microVM.
//! bench
//!     .sync_bench_script(
//!         "hyperfine-dev-1",
//!         "/workspace/run_bench.sh",
//!         "#!/bin/sh\n./target/release/microbench --iterations 1000\n",
//!     )
//!     .await?;
//!
//! // Run a hyperfine benchmark (POSIX env + cwd honored).
//! let outcome = bench
//!     .run_bench(
//!         "hyperfine-dev-1",
//!         &HyperfineBenchSpec::new("baseline", "hyperfine", "sleep 0.1")
//!             .with_warmup(2)
//!             .with_min_runs(20)
//!             .with_export_format(HyperfineExportFormat::Json),
//!     )
//!     .await?;
//! assert!(outcome.is_success());
//!
//! // Read the exported benchmark file back out.
//! let bytes = bench
//!     .read_export_file("hyperfine-dev-1", "/workspace/hyperfine-results.json")
//!     .await?;
//! assert!(!bytes.is_empty());
//!
//! // Snapshot the warm workspace (Merkle CoW) with a dedup cache key.
//! let snap = bench
//!     .snapshot_bench_workspace("hyperfine-dev-1", "after-warm")
//!     .await?;
//!
//! // Fan out parallel CoW branches across the A/B commit matrix.
//! let report = bench
//!     .fanout_benches_cow(
//!         "hyperfine-dev-1",
//!         &snap,
//!         &[
//!             HyperfineBenchSpec::new("baseline", "hyperfine", "sleep 0.1")
//!                 .with_export_format(HyperfineExportFormat::Json),
//!             HyperfineBenchSpec::new("candidate", "hyperfine", "sleep 0.05")
//!                 .with_export_format(HyperfineExportFormat::Markdown),
//!         ],
//!     )
//!     .await?;
//! assert_eq!(report.outcomes.len(), 2);
//!
//! // Freeze the idle workspace at $0/hr, then wake it.
//! bench.freeze_workspace("hyperfine-dev-1").await?;
//! bench.wake_workspace("hyperfine-dev-1").await?;
//!
//! // Tear everything down idempotently.
//! bench.destroy_workspace("hyperfine-dev-1").await?;
//! bench.destroy_all().await?;
//!
//! // The hyperfine CLI rendering is safe for POSIX sh (every token quoted).
//! let cmd = build_hyperfine_command(
//!     &HyperfineBenchSpec::new("render-check", "hyperfine", "sleep 0.1")
//!         .with_export_format(HyperfineExportFormat::Json),
//! )?;
//! assert!(cmd.contains("--export-json"));
//! assert!(cmd.contains("--warmup"));
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod hyperfine;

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

pub use hyperfine::{
    build_hyperfine_command, derive_cache_key, ChronoVmHyperfineBench, HyperfineBenchOutcome,
    HyperfineBenchReason, HyperfineBenchSpec, HyperfineExportFormat, HyperfineFanoutReport,
    HyperfineKvmBench, HyperfineWorkspace, HyperfineWorkspaceSnapshot, HyperfineWorkspaceSpec,
    DEFAULT_HYPERFINE_WORKDIR,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> HyperfineBenchReason = || HyperfineBenchReason::IdleCostFreeze;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_bench_reason_variants() {
        assert_eq!(HyperfineBenchReason::ParallelCoWFanout.as_str(), "parallel_cow_fanout");
        assert_eq!(HyperfineBenchReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
        assert_eq!(HyperfineBenchReason::UntrustedContributors.as_str(), "untrusted_contributors");
        assert_eq!(
            HyperfineBenchReason::TimingIsolationRequired.as_str(),
            "timing_isolation_required"
        );
        assert_eq!(
            HyperfineBenchReason::PlatformIsolationRequired.as_str(),
            "platform_isolation_required"
        );
        assert_eq!(
            HyperfineBenchReason::ExplicitPolicyOverride.as_str(),
            "explicit_policy_override"
        );
    }

    #[test]
    fn test_export_format_variants() {
        assert_eq!(HyperfineExportFormat::Json.as_str(), "json");
        assert_eq!(HyperfineExportFormat::Markdown.as_str(), "markdown");
        assert_eq!(HyperfineExportFormat::Csv.as_str(), "csv");
    }

    #[test]
    fn test_workspace_spec_defaults() {
        let spec = HyperfineWorkspaceSpec::new("bench-1", "/workspace");
        assert_eq!(spec.template, DEFAULT_TEMPLATE);
        assert_eq!(spec.vcpus, DEFAULT_VCPUS);
        assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn test_bench_spec_defaults() {
        let spec = HyperfineBenchSpec::new("b0", "hyperfine", "sleep 0.1");
        assert_eq!(spec.warmup_runs, 1);
        assert_eq!(spec.min_runs, 10);
        assert!(!spec.commands.is_empty());
        assert_eq!(spec.commands.len(), 1);
        assert!(spec.prepare_cmd.is_none());
        assert!(spec.cwd.is_none());
        assert!(spec.env.is_empty());
        assert!(spec.timeout_secs.is_none());
        assert!(spec.validate().is_ok());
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
        let k1 = derive_cache_key(&[("run_bench.sh", b"x".as_slice())]);
        let k2 = derive_cache_key(&[("run_bench.sh", b"x".as_slice())]);
        let k3 = derive_cache_key(&[("run_bench.sh", b"y".as_slice())]);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
    }
}