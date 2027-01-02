//! Pure-Rust community adapter crate for [nushell/nushell](https://github.com/nushell/nushell)
//! (MIT): the structured data shell. This plugin lets Nushell pipelines spawn,
//! execute, checkpoint, Merkle CoW fork, freeze at `$0/hr`, and orchestrate
//! parallel Linux 6.12 KVM microVM swarms on ChronoVM — returning structured
//! JSON/record rows ready for Nushell pipelines.
//!
//! # Overview
//!
//! - **[`ChronoVmEngine`]**: the ChronoVM Edge REST machinery — create,
//!   exec (sentinel-framed exit codes), base64 file R/W, Merkle CoW
//!   checkpoint, fork, sleep, wake, idempotent destroy, and destroy-all
//!   teardown.
//! - **[`NuCommandSpec`]**: command spec honoring `cwd`/`env`/`timeout_secs`
//!   at execution time via deterministic shell wrapping.
//! - **[`NuSandboxRow`] / [`NuExecRow`] / [`NuSwarmReport`]**: serializable
//!   record rows for Nushell `to json | from json` pipelines.
//! - **[`NuPluginCommand`]**: the ten plugin commands (`create`, `exec`,
//!   `upload`, `download`, `snapshot`, `fork`, `swarm_fanout`, `sleep`,
//!   `wake`, `destroy`) with parsing and argument validation.
//! - **[`ChronoVmNuPlugin`] / [`ChronoVmNu`] trait**: the async plugin surface
//!   returning structured rows.
//!
//! # Example
//!
//! ```rust,no_run
//! use nushell_chronovm_plugin::{
//!     ChronoVmNu, ChronoVmNuPlugin, NuCommandSpec,
//! };
//!
//! # async fn example() -> Result<(), nushell_chronovm_plugin::Error> {
//! // Zero-signup trial key:
//! //   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
//! //     -H "Content-Type: application/json" \
//! //     -d '{"agent_name":"nushell-pipeline","purpose":"structured-data-swarm"}'
//! let plugin = ChronoVmNuPlugin::from_api_key("cvm_trk_demo_key")?;
//!
//! // Create a microVM sandbox.
//! let row = plugin.create("pipeline-1", "coding-agent", 2, 2048).await?;
//! assert_eq!(row.state, "created");
//!
//! // Upload a script and execute it with cwd + env honored.
//! plugin
//!     .upload("pipeline-1", "/workspace/task.py", b"print('nu swarm ok')")
//!     .await?;
//! let spec = NuCommandSpec::new("python3 task.py")
//!     .with_cwd("/workspace")
//!     .with_env_var("TASK", "demo")
//!     .with_timeout(30);
//! let exec_row = plugin.exec("pipeline-1", &spec).await?;
//! assert!(exec_row.is_success());
//! let json = exec_row.to_json()?; // pipe into Nushell: from json | where ok == true
//!
//! // Checkpoint (Merkle CoW) and fan out a parallel swarm.
//! let ckpt_id = plugin.snapshot("pipeline-1").await?;
//! let names = vec![
//!     "branch-1".to_string(),
//!     "branch-2".to_string(),
//! ];
//! let report = plugin
//!     .swarm_fanout(&ckpt_id, &names, &spec, 2, 2048)
//!     .await?;
//! assert!(report.all_passed());
//!
//! // Park at $0/hr, wake, then tear down everything idempotently.
//! plugin.sleep("pipeline-1").await?;
//! plugin.wake("pipeline-1").await?;
//! plugin.destroy("pipeline-1").await?;
//! plugin.destroy("branch-1").await?;
//! plugin.destroy("branch-2").await?;
//! plugin.teardown_all().await?;
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]

pub mod client;
pub mod engine;
pub mod error;
pub mod nushell;

pub use client::{
    build_command_with_timeout, build_mkdir_script, build_read_file_script,
    build_wrapped_command, build_write_file_script, decode_base64_lenient, encode_base64,
    extract_checkpoint_id, extract_exit_code, is_timeout_exit, map_status_error,
    map_transport_error, shell_quote, ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse,
    DaemonCreate, DaemonExec, ExecOutcome, ExecRequestPayload, ExecResponse, API_KEY_ENV,
    BASE_URL_ENV, CMD_DONE_PREFIX, DEFAULT_BASE_URL, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE,
    DEFAULT_VCPUS, DEFAULT_WORKSPACE_DIR, EXIT_SENTINEL_PREFIX, UNKNOWN_EXIT_CODE,
    WORKSPACE_DIR_ENV,
};

pub use engine::ChronoVmEngine;

pub use error::{Error, ErrorKind};

pub use nushell::{
    ChronoVmNu, ChronoVmNuPlugin, NuCommandSpec, NuExecRow, NuPluginArgs, NuPluginCommand,
    NuSandboxRow, NuSwarmReport,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reexports() {
        let _: fn() -> ErrorKind = || ErrorKind::Failed;
        let _: fn() -> NuPluginCommand = || NuPluginCommand::Exec;
        let cfg = ChronoVmConfig::new("https://example.com/", "k");
        assert_eq!(cfg.base_url, "https://example.com");
    }
}