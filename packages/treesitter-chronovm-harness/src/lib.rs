//! Pure-Rust community adapter crate for [tree-sitter/tree-sitter](https://github.com/tree-sitter/tree-sitter)
//! (incremental parsing system written in Rust/C): compile untrusted `grammar.js`
//! and C/C++ scanner parsers inside hardware-isolated bare-metal AMD Zen 5
//! Linux 6.12 KVM microVMs on ChronoVM, snapshot warm grammar build workspaces
//! once via Merkle CoW, fan out parallel `tree-sitter test` / `parse` /
//! `highlight` / `fuzz` corpus sweeps up to 32 vCPU **without re-generating the
//! parser per leg**, and freeze warm workspaces at `$0/hr`.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create, exec
//!   (sentinel-framed exit codes), base64 file R/W, Merkle CoW checkpoint,
//!   fork, sleep, wake, idempotent destroy, and destroy-all teardown.
//! - **[`ChronoVmClient`]**: the thin Bearer-auth HTTP transport wrapper
//!   (zero OpenSSL via `rustls-tls`).
//! - **[`TreeSitterKvmHarness`] trait / [`ChronoVmTreeSitterHarness`]**: the
//!   workspace & job lifecycle — `provision_workspace`, `sync_grammar_file`,
//!   `read_workspace_file`, `run_job` (POSIX `export` env + cwd +
//!   `tree-sitter generate/test/parse/highlight/fuzz` rendering),
//!   `snapshot_grammar_workspace`, `fanout_corpus_cow` (N parallel CoW branches
//!   from isolated engine clones, each registered on BOTH the parent engine and
//!   the parent domain tracker map), `freeze_workspace` at `$0/hr`,
//!   `wake_workspace`, `destroy_workspace`, `destroy_all`.
//! - **[`TreeSitterWorkspaceSpec`] / [`TreeSitterJobSpec`] /
//!   [`build_treesitter_command`] / [`TreeSitterJobOutcome`] /
//!   [`TreeSitterFanoutReport`] / [`TreeSitterWorkspace`] /
//!   [`TreeSitterWorkspaceSnapshot`] / [`TreeSitterAction`] /
//!   [`TreeSitterEnvReason`] / [`TreeSitterArtifactKind`] / [`derive_cache_key`]**:
//!   structured workspace, job, snapshot, and fanout data types.
//!
//! # Example
//!
//! ```rust,no_run
//! use treesitter_chronovm_harness::{
//!     build_treesitter_command, ChronoVmTreeSitterHarness, TreeSitterAction,
//!     TreeSitterJobSpec, TreeSitterKvmHarness, TreeSitterWorkspaceSpec,
//! };
//!
//! # async fn example() -> Result<(), treesitter_chronovm_harness::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"treesitter-grammars","purpose":"corpus-sweeps"}'
//! let harness = ChronoVmTreeSitterHarness::from_api_key("cvm_trk_demo_key")?;
//!
//! // Provision a hardware-isolated warm grammar workspace microVM.
//! let ws = harness
//!     .provision_workspace(
//!         &TreeSitterWorkspaceSpec::new("tree-sitter-python", "tree-sitter-python")
//!             .with_env("CI", "true"),
//!     )
//!     .await?;
//! assert!(!ws.sandbox_id.is_empty());
//!
//! // Sync the untrusted grammar.js into the microVM.
//! harness
//!     .sync_grammar_file(
//!         "tree-sitter-python",
//!         "module.exports = grammar({ name: 'python' });\n",
//!     )
//!     .await?;
//!
//! // Warm-build the parser from the grammar (POSIX env + cwd honored).
//! harness
//!     .run_job(
//!         "tree-sitter-python",
//!         &TreeSitterJobSpec::new("generate-0", TreeSitterAction::Generate)
//!             .with_runner("/usr/local/bin/tree-sitter")
//!             .with_timeout(900),
//!     )
//!     .await?;
//!
//! // Read a generated artifact back out.
//! let bytes = harness
//!     .read_workspace_file("tree-sitter-python", "/workspace/src/parser.c")
//!     .await?;
//! assert!(!bytes.is_empty());
//!
//! // Snapshot the warm grammar workspace (Merkle CoW) with a dedup cache key.
//! let snap = harness
//!     .snapshot_grammar_workspace("tree-sitter-python", "after-generate")
//!     .await?;
//!
//! // Fan out parallel CoW corpus sweeps across the test/parse/fuzz matrix.
//! let report = harness
//!     .fanout_corpus_cow(
//!         "tree-sitter-python",
//!         &snap,
//!         &[
//!             TreeSitterJobSpec::new("suite", TreeSitterAction::Test)
//!                 .with_runner("/usr/local/bin/tree-sitter"),
//!             TreeSitterJobSpec::new("corpus", TreeSitterAction::Fuzz)
//!                 .with_runner("/usr/local/bin/tree-sitter")
//!                 .with_target("/workspace/test/corpus"),
//!         ],
//!     )
//!     .await?;
//! assert_eq!(report.outcomes.len(), 2);
//!
//! // Freeze the idle workspace at $0/hr, then wake it.
//! harness.freeze_workspace("tree-sitter-python").await?;
//! harness.wake_workspace("tree-sitter-python").await?;
//!
//! // Tear everything down idempotently.
//! harness.destroy_workspace("tree-sitter-python").await?;
//! harness.destroy_all().await?;
//!
//! // The job CLI rendering is safe for POSIX sh (every token quoted).
//! let cmd = build_treesitter_command(
//!     &TreeSitterJobSpec::new("render-check", TreeSitterAction::Test)
//!         .with_filter("basic arithmetic"),
//! )?;
//! assert!(cmd.contains("--filter 'basic arithmetic'"));
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod treesitter;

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

pub use treesitter::{
    build_treesitter_command, derive_cache_key, ChronoVmTreeSitterHarness,
    TreeSitterAction, TreeSitterArtifactKind, TreeSitterEnvReason, TreeSitterFanoutReport,
    TreeSitterJobOutcome, TreeSitterJobSpec, TreeSitterKvmHarness, TreeSitterWorkspace,
    TreeSitterWorkspaceSnapshot, TreeSitterWorkspaceSpec, DEFAULT_TREE_SITTER_BIN,
    DEFAULT_TREE_SITTER_WORKDIR,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> TreeSitterEnvReason = || TreeSitterEnvReason::IdleCostFreeze;
        let _: fn() -> TreeSitterAction = || TreeSitterAction::Test;
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }

    #[test]
    fn test_action_variants() {
        assert_eq!(TreeSitterAction::Generate.as_str(), "generate");
        assert_eq!(TreeSitterAction::Test.as_str(), "test");
        assert_eq!(TreeSitterAction::Parse.as_str(), "parse");
        assert_eq!(TreeSitterAction::Highlight.as_str(), "highlight");
        assert_eq!(TreeSitterAction::Fuzz.as_str(), "fuzz");
    }

    #[test]
    fn test_action_sweep_classification() {
        assert!(!TreeSitterAction::Generate.is_corpus_sweep());
        assert!(!TreeSitterAction::Generate.requires_generated_parser());
        assert!(TreeSitterAction::Test.is_corpus_sweep());
        assert!(TreeSitterAction::Fuzz.is_corpus_sweep());
        assert!(TreeSitterAction::Parse.is_corpus_sweep());
        assert!(TreeSitterAction::Highlight.is_corpus_sweep());
    }

    #[test]
    fn test_default_template_is_real() {
        assert_eq!(DEFAULT_TEMPLATE, "coding-agent");
    }

    #[test]
    fn test_workspace_spec_defaults() {
        let spec = TreeSitterWorkspaceSpec::new("ws-1", "tree-sitter-rust");
        assert_eq!(spec.template, DEFAULT_TEMPLATE);
        assert_eq!(spec.vcpus, DEFAULT_VCPUS);
        assert_eq!(spec.mem_mib, DEFAULT_MEM_MIB);
        assert_eq!(spec.workdir, DEFAULT_TREE_SITTER_WORKDIR);
        assert!(spec.validate().is_ok());
    }

    #[test]
    fn test_job_spec_defaults() {
        let job = TreeSitterJobSpec::new("j0", TreeSitterAction::Test);
        assert_eq!(job.action, TreeSitterAction::Test);
        assert_eq!(job.runner_cmd, DEFAULT_TREE_SITTER_BIN);
        assert!(job.filter.is_none());
        assert!(job.target_paths.is_empty());
        assert!(job.abi_version.is_none());
        assert!(!job.stat_only);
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
    fn test_derive_cache_key_deterministic() {
        let k1 = derive_cache_key(&[("grammar.js", b"x".as_slice())]);
        let k2 = derive_cache_key(&[("grammar.js", b"x".as_slice())]);
        let k3 = derive_cache_key(&[("grammar.js", b"y".as_slice())]);
        assert_eq!(k1, k2);
        assert_ne!(k1, k3);
    }
}