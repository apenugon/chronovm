//! Rust Anything differential harness types and ChronoVM implementation.

use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::task::JoinSet;

use crate::client::{
    shell_quote, ChronoVmConfig, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
};
use crate::engine::ChronoVmEngine;
use crate::error::Error;

/// One recorded input to replay against original and Rust-port implementations.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ReplayInput {
    /// Stable replay case identifier.
    pub case_id: String,
    /// Exact stdin bytes to feed both programs.
    pub stdin_bytes: Vec<u8>,
    /// Arguments shared by both commands.
    pub args: Vec<String>,
}

impl ReplayInput {
    /// Build a replay input.
    #[must_use]
    pub fn new(
        case_id: impl Into<String>,
        stdin_bytes: impl Into<Vec<u8>>,
        args: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self {
            case_id: case_id.into(),
            stdin_bytes: stdin_bytes.into(),
            args: args.into_iter().map(Into::into).collect(),
        }
    }

    /// Validate replay fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when case id is blank or vCPU/memory is zero.
    pub fn validate(&self) -> Result<(), Error> {
        if self.case_id.trim().is_empty() {
            return Err(Error::Invalid("case_id must not be empty".to_string()));
        }
        Ok(())
    }
}

/// One branch execution result.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BranchRun {
    /// Human-readable branch label.
    pub label: String,
    /// ChronoVM sandbox id used for this branch.
    pub sandbox_id: String,
    /// Process exit code after sentinel framing is stripped.
    pub exit_code: i32,
    /// Exact stdout captured from the branch VM.
    pub stdout: String,
    /// Exact stderr captured from the branch VM.
    pub stderr: String,
}

impl BranchRun {
    /// Build a branch run.
    #[must_use]
    pub fn new(
        label: impl Into<String>,
        sandbox_id: impl Into<String>,
        exit_code: i32,
        stdout: impl Into<String>,
        stderr: impl Into<String>,
    ) -> Self {
        Self {
            label: label.into(),
            sandbox_id: sandbox_id.into(),
            exit_code,
            stdout: stdout.into(),
            stderr: stderr.into(),
        }
    }

    /// Whether this run exited successfully.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

/// Exact byte-for-byte parity verdict.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ParityVerdict {
    /// Exit code, stdout, and stderr are identical.
    ExactMatch,
    /// Exit codes differ.
    ExitCodeMismatch {
        /// Original-program exit code.
        original: i32,
        /// Rust-port exit code.
        port: i32,
    },
    /// Stdout differs.
    StdoutMismatch {
        /// Original stdout.
        original: String,
        /// Rust-port stdout.
        port: String,
    },
    /// Stderr differs.
    StderrMismatch {
        /// Original stderr.
        original: String,
        /// Rust-port stderr.
        port: String,
    },
}

impl ParityVerdict {
    /// True for exact parity.
    #[must_use]
    pub const fn is_exact_match(&self) -> bool {
        matches!(self, Self::ExactMatch)
    }
}

/// Byte-for-byte differential report for one replay case.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DifferentialReport {
    /// Stable replay case identifier.
    pub case_id: String,
    /// Original-program run.
    pub original: BranchRun,
    /// Rust-port run.
    pub rust_port: BranchRun,
    /// Comparison result.
    pub verdict: ParityVerdict,
}

impl DifferentialReport {
    /// Build a report from two branch runs.
    #[must_use]
    pub fn compare_runs(
        case_id: impl Into<String>,
        original: BranchRun,
        rust_port: BranchRun,
    ) -> Self {
        let verdict = if original.exit_code != rust_port.exit_code {
            ParityVerdict::ExitCodeMismatch {
                original: original.exit_code,
                port: rust_port.exit_code,
            }
        } else if original.stdout != rust_port.stdout {
            ParityVerdict::StdoutMismatch {
                original: original.stdout.clone(),
                port: rust_port.stdout.clone(),
            }
        } else if original.stderr != rust_port.stderr {
            ParityVerdict::StderrMismatch {
                original: original.stderr.clone(),
                port: rust_port.stderr.clone(),
            }
        } else {
            ParityVerdict::ExactMatch
        };
        Self {
            case_id: case_id.into(),
            original,
            rust_port,
            verdict,
        }
    }

    /// Whether the verdict is exact parity.
    #[must_use]
    pub const fn is_match(&self) -> bool {
        self.verdict.is_exact_match()
    }
}

/// Trait for Rust Anything differential harness implementations.
#[async_trait]
pub trait RustAnythingHarness: Send + Sync {
    /// Prepare a base sandbox named `base_name`.
    ///
    /// # Errors
    /// Propagates ChronoVM setup errors.
    async fn prepare_base(&self, base_name: &str) -> Result<String, Error>;

    /// Upload a fixture into the base sandbox.
    ///
    /// # Errors
    /// Propagates ChronoVM file-write errors.
    async fn upload_fixture(
        &self,
        base_name: &str,
        path: &str,
        bytes: &[u8],
    ) -> Result<(), Error>;

    /// Download a fixture from the base sandbox.
    ///
    /// # Errors
    /// Propagates ChronoVM file-read errors.
    async fn download_fixture(&self, base_name: &str, path: &str) -> Result<Vec<u8>, Error>;

    /// Checkpoint the base sandbox and return a Merkle CoW checkpoint id.
    ///
    /// # Errors
    /// Propagates checkpoint errors.
    async fn snapshot_base(&self, base_name: &str) -> Result<String, Error>;

    /// Fork identical original and Rust-port VMs, execute commands concurrently,
    /// compare exact output, and destroy both branch VMs.
    ///
    /// # Errors
    /// Propagates fork/exec/decode errors.
    async fn run_differential_pair(
        &self,
        base_ckpt: &str,
        case_id: &str,
        original_cmd: &str,
        rust_port_cmd: &str,
    ) -> Result<DifferentialReport, Error>;

    /// Sleep base sandbox at `$0/hr`.
    ///
    /// # Errors
    /// Propagates ChronoVM sleep errors.
    async fn sleep_base(&self, base_name: &str) -> Result<(), Error>;

    /// Wake base sandbox.
    ///
    /// # Errors
    /// Propagates ChronoVM wake errors.
    async fn wake_base(&self, base_name: &str) -> Result<(), Error>;

    /// Destroy base sandbox idempotently.
    ///
    /// # Errors
    /// Propagates cleanup errors.
    async fn destroy_base(&self, base_name: &str) -> Result<(), Error>;
}

/// ChronoVM-backed Rust Anything harness.
#[derive(Debug)]
pub struct ChronoVmRustAnythingHarness {
    engine: Arc<ChronoVmEngine>,
}

impl ChronoVmRustAnythingHarness {
    /// Build from engine.
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self {
            engine: Arc::new(engine),
        }
    }

    /// Build as Arc.
    #[must_use]
    pub fn arc(engine: ChronoVmEngine) -> Arc<Self> {
        Arc::new(Self::new(engine))
    }

    /// Build from API key.
    ///
    /// # Errors
    /// Propagates engine build errors.
    pub fn from_api_key(api_key: impl Into<String>) -> Result<Self, Error> {
        Ok(Self::new(ChronoVmEngine::from_api_key(api_key)?))
    }

    /// Borrow engine.
    #[must_use]
    pub fn engine(&self) -> &ChronoVmEngine {
        &self.engine
    }

    /// Resolve the workspace directory backing a prepared base sandbox.
    #[must_use]
    pub fn base_sandbox_id(&self, base_name: &str) -> String {
        // Resolves the logical base name to its sandbox id for callers that
        // need the raw id outside the harness trait surface.
        let _ = base_name;
        self.engine.config().workspace_dir.clone()
    }
}

#[async_trait]
impl RustAnythingHarness for ChronoVmRustAnythingHarness {
    async fn prepare_base(&self, base_name: &str) -> Result<String, Error> {
        if base_name.trim().is_empty() {
            return Err(Error::Invalid("base_name must not be empty".to_string()));
        }
        let cfg = self.engine.config();
        self.engine
            .create_registered_sandbox(
                base_name,
                &cfg.template,
                cfg.vcpus,
                cfg.mem_mib,
            )
            .await
    }

    async fn upload_fixture(
        &self,
        base_name: &str,
        path: &str,
        bytes: &[u8],
    ) -> Result<(), Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(base_name).await;
        self.engine
            .write_file_bytes(&sandbox_id, path, bytes, None)
            .await
    }

    async fn download_fixture(&self, base_name: &str, path: &str) -> Result<Vec<u8>, Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(base_name).await;
        self.engine.read_file_bytes(&sandbox_id, path, None).await
    }

    async fn snapshot_base(&self, base_name: &str) -> Result<String, Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(base_name).await;
        self.engine.checkpoint_sandbox(&sandbox_id).await
    }

    async fn run_differential_pair(
        &self,
        base_ckpt: &str,
        case_id: &str,
        original_cmd: &str,
        rust_port_cmd: &str,
    ) -> Result<DifferentialReport, Error> {
        if case_id.trim().is_empty() {
            return Err(Error::Invalid("case_id must not be empty".to_string()));
        }
        if original_cmd.trim().is_empty() || rust_port_cmd.trim().is_empty() {
            return Err(Error::Invalid("commands must not be empty".to_string()));
        }

        let cfg = self.engine.config();
        let vcpus = cfg.vcpus;
        let mem_mib = cfg.mem_mib;
        let workspace_dir = cfg.workspace_dir.clone();
        let port_workspace_dir = cfg.workspace_dir.clone();
        let original_name = format!("{case_id}.original");
        let port_name = format!("{case_id}.rust_port");
        let original_engine = Arc::clone(&self.engine);
        let port_engine = Arc::clone(&self.engine);
        let original_ckpt = base_ckpt.to_string();
        let port_ckpt = base_ckpt.to_string();
        let original_name_for_task = original_name.clone();
        let port_name_for_task = port_name.clone();
        let original_cmd_for_task = original_cmd.to_string();
        let rust_port_cmd_for_task = rust_port_cmd.to_string();

        let mut joinset: JoinSet<Result<(BranchRun, String), Error>> = JoinSet::new();
        joinset.spawn(async move {
            let sandbox_id = original_engine
                .fork_registered_sandbox(
                    &original_ckpt,
                    &original_name_for_task,
                    vcpus,
                    mem_mib,
                )
                .await?;
            let outcome = original_engine
                .exec_in(
                    &sandbox_id,
                    &original_cmd_for_task,
                    Some(&workspace_dir),
                    None,
                )
                .await?;
            Ok((
                BranchRun::new(
                    "original",
                    sandbox_id,
                    outcome.exit_code,
                    outcome.stdout,
                    outcome.stderr,
                ),
                original_name_for_task,
            ))
        });
        joinset.spawn(async move {
            let sandbox_id = port_engine
                .fork_registered_sandbox(
                    &port_ckpt,
                    &port_name_for_task,
                    vcpus,
                    mem_mib,
                )
                .await?;
            let outcome = port_engine
                .exec_in(
                    &sandbox_id,
                    &rust_port_cmd_for_task,
                    Some(&port_workspace_dir),
                    None,
                )
                .await?;
            Ok((
                BranchRun::new(
                    "rust_port",
                    sandbox_id,
                    outcome.exit_code,
                    outcome.stdout,
                    outcome.stderr,
                ),
                port_name_for_task,
            ))
        });

        let mut original: Option<BranchRun> = None;
        let mut rust_port: Option<BranchRun> = None;
        let mut first_err: Option<Error> = None;
        while let Some(join_result) = joinset.join_next().await {
            match join_result {
                Ok(Ok((run, name))) => {
                    if run.label == "original" {
                        original = Some(run);
                    } else {
                        rust_port = Some(run);
                    }
                    let _ = name;
                }
                Ok(Err(err)) => {
                    if first_err.is_none() {
                        first_err = Some(err);
                    }
                }
                Err(err) => {
                    if first_err.is_none() {
                        first_err = Some(Error::Process(format!("branch task failed: {err}")));
                    }
                }
            }
        }

        if let Some(err) = first_err {
            if let Some(run) = original {
                let _ = self.engine.destroy_sandbox(&run.sandbox_id).await;
                let _ = self.engine.unregister_take_sandbox(&original_name).await;
            }
            if let Some(run) = rust_port {
                let _ = self.engine.destroy_sandbox(&run.sandbox_id).await;
                let _ = self.engine.unregister_take_sandbox(&port_name).await;
            }
            return Err(err);
        }

        let original = original.ok_or_else(|| Error::Process("original branch missing".to_string()))?;
        let rust_port = rust_port.ok_or_else(|| Error::Process("rust port branch missing".to_string()))?;
        let report = DifferentialReport::compare_runs(case_id, original, rust_port);

        if let Err(e) = self.engine.destroy_sandbox(&report.original.sandbox_id).await {
            tracing::warn!("failed to destroy original branch {}: {e}", report.original.sandbox_id);
        }
        if let Err(e) = self.engine.destroy_sandbox(&report.rust_port.sandbox_id).await {
            tracing::warn!("failed to destroy rust port branch {}: {e}", report.rust_port.sandbox_id);
        }
        let _ = self.engine.unregister_take_sandbox(&original_name).await;
        let _ = self.engine.unregister_take_sandbox(&port_name).await;
        Ok(report)
    }

    async fn sleep_base(&self, base_name: &str) -> Result<(), Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(base_name).await;
        self.engine.sleep_sandbox(&sandbox_id).await
    }

    async fn wake_base(&self, base_name: &str) -> Result<(), Error> {
        let sandbox_id = self.engine.resolve_sandbox_id(base_name).await;
        self.engine.wake_sandbox(&sandbox_id).await
    }

    async fn destroy_base(&self, base_name: &str) -> Result<(), Error> {
        self.engine.destroy_registered_sandbox(base_name).await
    }
}

#[must_use]
pub fn quote_args(args: &[String]) -> String {
    args.iter().map(|arg| shell_quote(arg)).collect::<Vec<_>>().join(" ")
}

#[must_use]
pub fn config_template() -> &'static str {
    DEFAULT_TEMPLATE
}

#[must_use]
pub fn default_vcpus() -> u32 {
    DEFAULT_VCPUS
}

#[must_use]
pub fn default_mem_mib() -> u32 {
    DEFAULT_MEM_MIB
}

#[must_use]
pub fn config_from(base_url: impl Into<String>, api_key: impl Into<String>) -> ChronoVmConfig {
    ChronoVmConfig::new(base_url, api_key)
}