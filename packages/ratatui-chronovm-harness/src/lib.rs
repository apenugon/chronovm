//! Pure-Rust community adapter crate for [ratatui/ratatui](https://github.com/ratatui/ratatui)
//! (Rust library for cooking up rich terminal user interfaces): build and
//! snapshot a warm Ratatui app once inside an isolated bare-metal AMD Zen 5
//! Linux 6.12 KVM microVM on ChronoVM, fan out parallel headless PTY snapshot
//! tests across terminal sizes, color profiles, and keystroke scripts via
//! Merkle CoW forks (up to 32 vCPU), and freeze warm build caches at `$0/hr`.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create, exec
//!   (sentinel-framed exit codes), base64 file R/W, Merkle CoW checkpoint,
//!   fork, sleep, wake, idempotent destroy, and destroy-all teardown.
//! - **[`ChronoVmClient`]**: the thin Bearer-auth HTTP transport wrapper
//!   (zero OpenSSL via `rustls-tls`).
//! - **[`RatatuiKvmHarness`] trait / [`ChronoVmRatatuiHarness`]**: the
//!   workspace & snapshot lifecycle — `provision_workspace`,
//!   `sync_scenario_file`, `read_snapshot_file`, `run_scenario` (POSIX
//!   `export` env + cwd + `COLUMNS`/`LINES`/`TERM`/`COLORTERM` headless PTY
//!   rendering), `snapshot_build_workspace`, `fanout_matrix_cow` (N parallel
//!   CoW branches from isolated engine clones, each registered on BOTH the
//!   parent engine and the parent domain tracker map), `freeze_workspace` at
//!   `$0/hr`, `wake_workspace`, `destroy_workspace`, `destroy_all`.
//! - **[`RatatuiWorkspaceSpec`] / [`TuiSnapshotSpec`] /
//!   [`build_tui_snapshot_command`] / [`TuiSnapshotOutcome`] /
//!   [`TuiMatrixReport`] / [`RatatuiWorkspace`] /
//!   [`RatatuiWorkspaceSnapshot`] / [`TerminalColorProfile`]**: structured
//!   workspace, scenario, snapshot, and fanout data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use ratatui_chronovm_harness::{
//!     ChronoVmRatatuiHarness, RatatuiKvmHarness, RatatuiWorkspaceSpec,
//!     TerminalColorProfile, TuiSnapshotSpec,
//! };
//!
//! # async fn example() -> Result<(), ratatui_chronovm_harness::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"ratatui-tui-tests","purpose":"tui-snapshots"}'
//! let harness = ChronoVmRatatuiHarness::from_api_key("cvm_trk_demo_key")?;
//!
//! // Provision a hardware-isolated warm workspace microVM.
//! let ws = harness
//!     .provision_workspace(
//!         &RatatuiWorkspaceSpec::new("ratatui-dev-1", "/workspace")
//!             .with_env("CI", "true"),
//!     )
//!     .await?;
//! assert!(!ws.sandbox_id.is_empty());
//!
//! // Sync the Ratatui demo app scenario shim into the microVM.
//! harness
//!     .sync_scenario_file(
//!         "ratatui-dev-1",
//!         "/usr/local/bin/ratatui-demo",
//!         "#!/bin/sh\ncat > /workspace/snapshot.txt\n",
//!     )
//!     .await?;
//!
//! // Run one headless PTY snapshot scenario (POSIX env + cwd honored).
//! let outcome = harness
//!     .run_scenario(
//!         "ratatui-dev-1",
//!         &TuiSnapshotSpec::new(
//!             "smoke-80x24",
//!             "/usr/local/bin/ratatui-demo",
//!             "/workspace/snapshot.txt",
//!         )
//!         .with_size(80, 24)
//!         .with_color_profile(TerminalColorProfile::TrueColor)
//!         .with_keystrokes(vec!["q".into()])
//!         .with_timeout(300),
//!     )
//!     .await?;
//! assert!(outcome.is_success());
//!
//! // Read the snapshot render back out.
//! let bytes = harness
//!     .read_snapshot_file("ratatui-dev-1", "/workspace/snapshot.txt")
//!     .await?;
//! assert!(!bytes.is_empty());
//!
//! // Snapshot the warm build workspace (Merkle CoW) with a dedup cache key.
//! let snap = harness
//!     .snapshot_build_workspace("ratatui-dev-1", "after-sync")
//!     .await?;
//!
//! // Fan out two parallel CoW matrix cells running concurrently.
//! let report = harness
//!     .fanout_matrix_cow(
//!         "ratatui-dev-1",
//!         &snap,
//!         &[
//!             TuiSnapshotSpec::new("small-ansi16", "/usr/local/bin/ratatui-demo", "/workspace/a.txt")
//!                 .with_size(40, 10),
//!             TuiSnapshotSpec::new(
//!                 "large-truecolor",
//!                 "/usr/local/bin/ratatui-demo",
//!                 "/workspace/b.txt",
//!             )
//!             .with_size(200, 50)
//!             .with_color_profile(TerminalColorProfile::TrueColor)
//!             .with_keystrokes(vec!["\u{1b}".into()]),
//!         ],
//!     )
//!     .await?;
//! assert_eq!(report.outcomes.len(), 2);
//!
//! // Freeze the idle workspace at $0/hr, then wake it.
//! harness.freeze_workspace("ratatui-dev-1").await?;
//! harness.wake_workspace("ratatui-dev-1").await?;
//!
//! // Tear everything down idempotently.
//! harness.destroy_workspace("ratatui-dev-1").await?;
//! harness.destroy_all().await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod ratatui;

pub use client::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export, build_mkdir_script,
    build_read_file_script, build_tui_snapshot_command, build_wrapped_command,
    build_write_file_script, decode_base64_lenient, encode_base64, extract_checkpoint_id,
    extract_exit_code, is_timeout_exit, map_status_error, map_transport_error, shell_quote,
    ChronoVmClient, ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DaemonCreate,
    DaemonExec, ExecOutcome, ExecRequestPayload, ExecResponse, API_KEY_ENV, BASE_URL_ENV,
    CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
    DEFAULT_WORKDIR, EXIT_SENTINEL_PREFIX, MAX_FANOUT_WIDTH, UNKNOWN_EXIT_CODE, WORKDIR_ENV,
};

pub use engine::ChronoVmEngine;

pub use error::{Error, ErrorKind};

pub use ratatui::{
    derive_cache_key, ChronoVmRatatuiHarness, RatatuiEnvReason, RatatuiKvmHarness,
    RatatuiWorkspace, RatatuiWorkspaceSnapshot, RatatuiWorkspaceSpec, TerminalColorProfile,
    TuiMatrixReport, TuiSnapshotOutcome, TuiSnapshotSpec, DEFAULT_RATTUI_WORKDIR,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> RatatuiEnvReason = || RatatuiEnvReason::IdleCostFreeze;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_env_reason_variants() {
        assert_eq!(
            RatatuiEnvReason::ParallelCoWFanout.as_str(),
            "parallel_cow_fanout"
        );
        assert_eq!(RatatuiEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
        assert_eq!(
            RatatuiEnvReason::UntrustedRepoSnapshots.as_str(),
            "untrusted_repo_snapshots"
        );
        assert_eq!(
            RatatuiEnvReason::NativeToolchainRequired.as_str(),
            "native_toolchain_required"
        );
        assert_eq!(
            RatatuiEnvReason::ExplicitPolicyOverride.as_str(),
            "explicit_policy_override"
        );
    }

    #[test]
    fn test_color_profile_variants() {
        assert_eq!(TerminalColorProfile::Mono.as_str(), "mono");
        assert_eq!(TerminalColorProfile::Ansi16.as_str(), "ansi16");
        assert_eq!(TerminalColorProfile::Ansi256.as_str(), "ansi256");
        assert_eq!(TerminalColorProfile::TrueColor.as_str(), "truecolor");
        assert_eq!(TerminalColorProfile::Mono.term(), "dumb");
        assert_eq!(TerminalColorProfile::Ansi16.term(), "xterm");
        assert_eq!(TerminalColorProfile::Ansi256.term(), "xterm-256color");
        assert_eq!(TerminalColorProfile::TrueColor.term(), "xterm-256color");
        assert_eq!(
            TerminalColorProfile::TrueColor.colorterm(),
            Some("truecolor")
        );
        assert_eq!(TerminalColorProfile::Mono.colorterm(), None);
    }

    #[test]
    fn test_workspace_spec_defaults() {
        let spec = RatatuiWorkspaceSpec::new("env-1", "/workspace");
        assert_eq!(spec.template, DEFAULT_TEMPLATE);
        assert_eq!(spec.vcpus, DEFAULT_VCPUS);
        assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn test_scenario_spec_defaults() {
        let scenario = TuiSnapshotSpec::new("s0", "demo", "/workspace/snap.txt");
        assert_eq!(scenario.cols, 80);
        assert_eq!(scenario.rows, 24);
        assert_eq!(scenario.color_profile, TerminalColorProfile::Ansi16);
        assert!(scenario.keystrokes.is_empty());
        assert!(scenario.cwd.is_none());
        assert!(scenario.env.is_empty());
        assert!(scenario.timeout_secs.is_none());
        assert!(scenario.validate().is_ok());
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
        let k1 = derive_cache_key(&[("demo.rs", b"x".as_slice())]);
        let k2 = derive_cache_key(&[("demo.rs", b"x".as_slice())]);
        let k3 = derive_cache_key(&[("demo.rs", b"y".as_slice())]);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
    }
}