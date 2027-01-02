//! Pure-Rust community adapter crate for [typst/typst](https://github.com/typst/typst)
//! (modern Rust markup-based typesetting system): compile untrusted user/agent
//! `.typ` documents, packages, and font bundles inside hardware-isolated
//! bare-metal AMD Zen 5 Linux 6.12 KVM microVMs on ChronoVM, snapshot the
//! warm font/package caches once via Merkle CoW, fan out parallel batch
//! PDF/SVG/PNG document compilation up to 32 vCPU, and freeze warm compiler
//! workspaces at `$0/hr` between runs.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create, exec
//!   (sentinel-framed exit codes), base64 file R/W, Merkle CoW checkpoint,
//!   fork, sleep, wake, idempotent destroy, and destroy-all teardown.
//! - **[`ChronoVmClient`]**: the thin Bearer-auth HTTP transport wrapper
//!   (zero OpenSSL via `rustls-tls`).
//! - **[`TypstKvmCompiler`] trait / [`ChronoVmTypstCompiler`]**: the workspace
//!   & compile lifecycle — `provision_workspace`, `sync_document`,
//!   `read_artifact`, `compile_document` (POSIX `export` env + cwd +
//!   `typst compile --format` rendering), `snapshot_font_cache`,
//!   `fanout_batch_cow` (N parallel CoW branches from isolated engine clones,
//!   each registered on BOTH the parent engine and the parent domain tracker
//!   map), `freeze_workspace` at `$0/hr`, `wake_workspace`, `destroy_workspace`,
//!   `destroy_all`.
//! - **[`TypstWorkspaceSpec`] / [`TypstCompileSpec`] / [`build_typst_command`] /
//!   [`TypstCompileOutcome`] / [`TypstBatchReport`] / [`TypstWorkspace`] /
//!   [`TypstWorkspaceSnapshot`] / [`TypstFormat`] / [`TypstEnvReason`]**:
//!   structured workspace, compile job, snapshot, and fanout data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use typst_chronovm_compiler::{
//!     ChronoVmTypstCompiler, TypstCompileSpec, TypstFormat, TypstKvmCompiler,
//!     TypstWorkspaceSpec,
//! };
//!
//! # async fn example() -> Result<(), typst_chronovm_compiler::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"typst-compiler","purpose":"document compilation"}'
//! let compiler = ChronoVmTypstCompiler::from_api_key("cvm_trk_demo_key")?;
//!
//! // Provision a hardware-isolated warm workspace microVM.
//! let ws = compiler
//!     .provision_workspace(
//!         &TypstWorkspaceSpec::new("typst-docs-1", "/workspace")
//!             .with_env("TYPST_FONT", "DejaVu"),
//!     )
//!     .await?;
//! assert!(!ws.sandbox_id.is_empty());
//!
//! // Sync a `.typ` document into the microVM.
//! compiler
//!     .sync_document(
//!         "typst-docs-1",
//!         "report.typ",
//!         "= Hello World\n\nThis is a test document.",
//!     )
//!     .await?;
//!
//! // Compile a document to PDF.
//! let outcome = compiler
//!     .compile_document(
//!         "typst-docs-1",
//!         &TypstCompileSpec::new(
//!             "job-0",
//!             "/workspace/doc/report.typ",
//!             "/workspace/output/report.pdf",
//!             TypstFormat::Pdf,
//!         )
//!         .with_timeout(120),
//!     )
//!     .await?;
//! assert!(outcome.is_success());
//!
//! // Read the compiled artifact back out.
//! let bytes = compiler
//!     .read_artifact("typst-docs-1", "/workspace/output/report.pdf")
//!     .await?;
//! assert!(!bytes.is_empty());
//!
//! // Snapshot the warm workspace (Merkle CoW) with a dedup cache key.
//! let snap = compiler
//!     .snapshot_font_cache("typst-docs-1", "after-doc-sync")
//!     .await?;
//!
//! // Fan out two parallel CoW branches compiling different documents.
//! let report = compiler
//!     .fanout_batch_cow(
//!         "typst-docs-1",
//!         &snap,
//!         &[
//!             TypstCompileSpec::new(
//!                 "compile-svg",
//!                 "/workspace/doc/report.typ",
//!                 "/workspace/output/report.svg",
//!                 TypstFormat::Svg,
//!             ),
//!             TypstCompileSpec::new(
//!                 "compile-png",
//!                 "/workspace/doc/report.typ",
//!                 "/workspace/output/report.png",
//!                 TypstFormat::Png,
//!             ),
//!         ],
//!     )
//!     .await?;
//! assert_eq!(report.outcomes.len(), 2);
//!
//! // Freeze the idle workspace at $0/hr, then wake it.
//! compiler.freeze_workspace("typst-docs-1").await?;
//! compiler.wake_workspace("typst-docs-1").await?;
//!
//! // Tear everything down idempotently.
//! compiler.destroy_workspace("typst-docs-1").await?;
//! compiler.destroy_all().await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod typst;

pub use client::{
    build_command_with_timeout, build_env_and_cwd_command, build_env_export,
    build_mkdir_script, build_read_file_script, build_typst_command, build_wrapped_command,
    build_write_file_script, decode_base64_lenient, encode_base64, extract_checkpoint_id,
    extract_exit_code, is_timeout_exit, map_status_error, map_transport_error, shell_quote,
    ChronoVmClient, ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DaemonCreate,
    DaemonExec, ExecOutcome, ExecRequestPayload, ExecResponse, API_KEY_ENV, BASE_URL_ENV,
    CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
    DEFAULT_WORKDIR, EXIT_SENTINEL_PREFIX, MAX_FANOUT_WIDTH, UNKNOWN_EXIT_CODE, WORKDIR_ENV,
};

pub use engine::ChronoVmEngine;

pub use error::{Error, ErrorKind};

pub use typst::{
    derive_cache_key, ChronoVmTypstCompiler, TypstBatchReport, TypstCompileOutcome,
    TypstCompileSpec, TypstEnvReason, TypstFormat, TypstKvmCompiler, TypstWorkspace,
    TypstWorkspaceSnapshot, TypstWorkspaceSpec, DEFAULT_TYPST_WORKDIR,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> TypstEnvReason = || TypstEnvReason::IdleCostFreeze;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_env_reason_variants() {
        assert_eq!(
            TypstEnvReason::ParallelCoWFanout.as_str(),
            "parallel_cow_fanout"
        );
        assert_eq!(TypstEnvReason::IdleCostFreeze.as_str(), "idle_cost_freeze");
        assert_eq!(
            TypstEnvReason::UntrustedDocuments.as_str(),
            "untrusted_documents"
        );
        assert_eq!(
            TypstEnvReason::NativeCompilerRequired.as_str(),
            "native_compiler_required"
        );
        assert_eq!(
            TypstEnvReason::ExplicitPolicyOverride.as_str(),
            "explicit_policy_override"
        );
    }

    #[test]
    fn test_format_variants() {
        assert_eq!(TypstFormat::Pdf.as_str(), "pdf");
        assert_eq!(TypstFormat::Svg.as_str(), "svg");
        assert_eq!(TypstFormat::Png.as_str(), "png");
        assert_eq!(TypstFormat::Html.as_str(), "html");
    }

    #[test]
    fn test_workspace_spec_defaults() {
        let spec = TypstWorkspaceSpec::new("doc-1", "/workspace");
        assert_eq!(spec.template, DEFAULT_TEMPLATE);
        assert_eq!(spec.vcpus, DEFAULT_VCPUS);
        assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn test_compile_spec_defaults() {
        let job = TypstCompileSpec::new(
            "j0",
            "report.typ",
            "report.pdf",
            TypstFormat::Pdf,
        );
        assert!(job.root_dir.is_none());
        assert!(job.font_paths.is_empty());
        assert!(job.inputs.is_empty());
        assert!(job.ppi.is_none());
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
        let k1 = derive_cache_key(&[("report.typ", b"= x".as_slice())]);
        let k2 = derive_cache_key(&[("report.typ", b"= x".as_slice())]);
        let k3 = derive_cache_key(&[("report.typ", b"= y".as_slice())]);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
    }
}