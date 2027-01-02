//! Pure-Rust community adapter crate for [helix-editor/helix](https://github.com/helix-editor/helix)
//! (post-modern modal text editor written in Rust): provision a remote
//! bare-metal AMD Zen 5 Linux 6.12 KVM microVM with Helix `languages.toml` +
//! LSP servers, snapshot the warm LSP/index workspace once via Merkle CoW,
//! fan out parallel isolated formatter/LSP-check/refactor tasks across
//! branches (up to 32 vCPU), and freeze idle dev workspaces at `$0/hr`.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create, exec
//!   (sentinel-framed exit codes), base64 file R/W, Merkle CoW checkpoint,
//!   fork, sleep, wake, idempotent destroy, and destroy-all teardown.
//! - **[`ChronoVmClient`]**: the thin Bearer-auth HTTP transport wrapper
//!   (zero OpenSSL via `rustls-tls`).
//! - **[`HelixKvmWorkspace`] trait / [`ChronoVmHelixWorkspace`]**: the
//!   workspace & task lifecycle — `provision_workspace`,
//!   `sync_languages_toml`, `read_workspace_file`, `run_task` (POSIX
//!   `export` env + cwd + `hx` rendering), `snapshot_lsp_workspace`,
//!   `fanout_tasks_cow` (N parallel CoW branches from isolated engine clones,
//!   each registered on BOTH the parent engine and the parent domain tracker
//!   map), `freeze_workspace` at `$0/hr`, `wake_workspace`,
//!   `destroy_workspace`, `destroy_all`.
//! - **[`HelixWorkspaceSpec`] / [`HelixTaskSpec`] / [`build_helix_command`] /
//!   [`HelixTaskOutcome`] / [`HelixFanoutReport`] / [`HelixWorkspace`] /
//!   [`HelixWorkspaceSnapshot`] / [`HelixTaskKind`] / [`HelixEnvReason`]**:
//!   structured workspace, task, snapshot, and fanout data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use helix_chronovm_workspace::{
//!     build_helix_command, ChronoVmHelixWorkspace, HelixKvmWorkspace, HelixTaskKind,
//!     HelixTaskSpec, HelixWorkspaceSpec,
//! };
//!
//! # async fn example() -> Result<(), helix_chronovm_workspace::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"helix-workspaces","purpose":"lsp-check"}'
//! let worker = ChronoVmHelixWorkspace::from_api_key("cvm_trk_demo_key")?;
//!
//! // Provision a hardware-isolated Helix dev workspace microVM.
//! let ws = worker
//!     .provision_workspace(
//!         &HelixWorkspaceSpec::new("helix-dev-1", "/workspace")
//!             .with_env("CI", "true"),
//!     )
//!     .await?;
//! assert!(!ws.sandbox_id.is_empty());
//!
//! // Sync a Helix languages.toml (with LSP server config) into the microVM.
//! worker
//!     .sync_languages_toml(
//!         "helix-dev-1",
//!         r#"[language]
//! name = "rust"
//!
//! [language-server.rust-analyzer]
//! command = "rust-analyzer""#,
//!     )
//!     .await?;
//!
//! // Run an LSP diagnostics check (POSIX env + cwd honored).
//! let outcome = worker
//!     .run_task(
//!         "helix-dev-1",
//!         &HelixTaskSpec::new("lsp-0", HelixTaskKind::LspCheck, "/usr/local/bin/hx")
//!             .with_language("rust")
//!             .with_args(&["--health"])
//!             .with_env("HELIX_ENV", "remote-kvm")
//!             .with_timeout(300),
//!     )
//!     .await?;
//! assert!(outcome.is_success());
//!
//! // Read a workspace file back out.
//! let bytes = worker
//!     .read_workspace_file("helix-dev-1", "/workspace/languages.toml")
//!     .await?;
//! assert!(!bytes.is_empty());
//!
//! // Snapshot the warm LSP/index workspace (Merkle CoW) with a dedup key.
//! let snap = worker
//!     .snapshot_lsp_workspace("helix-dev-1", "after-sync")
//!     .await?;
//!
//! // Fan out two parallel CoW branches: formatter + refactor tasks.
//! let report = worker
//!     .fanout_tasks_cow(
//!         "helix-dev-1",
//!         &snap,
//!         &[
//!             HelixTaskSpec::new("fmt", HelixTaskKind::Custom, "hx")
//!                 .with_args(&["--", "-f"]),
//!             HelixTaskSpec::new("lsp", HelixTaskKind::LspCheck, "hx")
//!                 .with_language("rust"),
//!         ],
//!     )
//!     .await?;
//! assert_eq!(report.outcomes.len(), 2);
//!
//! // Freeze the idle workspace at $0/hr, then wake it.
//! worker.freeze_workspace("helix-dev-1").await?;
//! worker.wake_workspace("helix-dev-1").await?;
//!
//! // Tear everything down idempotently.
//! worker.destroy_workspace("helix-dev-1").await?;
//! worker.destroy_all().await?;
//!
//! // The hx CLI rendering is safe for POSIX sh (every token quoted).
//! let cmd = build_helix_command(
//!     &HelixTaskSpec::new("render-check", HelixTaskKind::Custom, "hx")
//!         .with_language("rust"),
//! )?;
//! assert!(cmd.contains("--lang 'rust'"));
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod helix;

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

pub use helix::{
    build_helix_command, derive_cache_key, ChronoVmHelixWorkspace, HelixEnvReason,
    HelixFanoutReport, HelixKvmWorkspace, HelixTaskKind, HelixTaskOutcome, HelixTaskSpec,
    HelixWorkspace, HelixWorkspaceSnapshot, HelixWorkspaceSpec, DEFAULT_HELIX_WORKDIR,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> HelixEnvReason = || HelixEnvReason::IdleCostFreeze;
        let _: fn() -> HelixTaskKind = || HelixTaskKind::LspCheck;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_env_reason_variants() {
        assert_eq!(HelixEnvReason::ParallelCoWFanout.as_str(), "parallel_cow_fanout");
        assert_eq!(HelixEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
        assert_eq!(HelixEnvReason::UntrustedProjects.as_str(), "untrusted_projects");
        assert_eq!(
            HelixEnvReason::NativeToolchainRequired.as_str(),
            "native_toolchain_required"
        );
        assert_eq!(
            HelixEnvReason::ExplicitPolicyOverride.as_str(),
            "explicit_policy_override"
        );
    }

    #[test]
    fn test_task_kind_variants() {
        assert_eq!(HelixTaskKind::HealthCheck.as_str(), "health_check");
        assert_eq!(HelixTaskKind::GrammarBuild.as_str(), "grammar_build");
        assert_eq!(HelixTaskKind::LspCheck.as_str(), "lsp_check");
        assert_eq!(HelixTaskKind::Custom.as_str(), "custom");
    }

    #[test]
    fn test_workspace_spec_defaults() {
        let spec = HelixWorkspaceSpec::new("env-1", "/workspace");
        assert_eq!(spec.template, DEFAULT_TEMPLATE);
        assert_eq!(spec.vcpus, DEFAULT_VCPUS);
        assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn test_task_spec_defaults() {
        let task = HelixTaskSpec::new("t0", HelixTaskKind::HealthCheck, "hx");
        assert!(task.language.is_none());
        assert!(task.args.is_empty());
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
        let k1 = derive_cache_key(&[("languages.toml", b"x".as_slice())]);
        let k2 = derive_cache_key(&[("languages.toml", b"x".as_slice())]);
        let k3 = derive_cache_key(&[("languages.toml", b"y".as_slice())]);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
    }
}