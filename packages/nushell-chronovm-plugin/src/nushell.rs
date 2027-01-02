//! Nushell structured-data domain abstractions: command specs, serializable
//! record rows, plugin commands, and the [`ChronoVmNuPlugin`] surface that
//! returns structured rows ready for Nushell `from json` pipelines.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use crate::client::{build_command_with_timeout, build_wrapped_command, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS};
use crate::engine::ChronoVmEngine;
use crate::error::Error;

/// Command spec for one Nushell pipeline stage executed inside a microVM.
///
/// `cwd` and `env` are honored at execution time: [`NuCommandSpec::shell_command`]
/// wraps the raw command in `cd <cwd> && ...`, `env KEY=VALUE ...` prefixes,
/// and an optional `timeout` guard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct NuCommandSpec {
    /// Shell command to run inside the microVM.
    pub command: String,
    /// Working directory. Blank/absent means "stay in the default cwd".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Extra environment variables exported for the command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<HashMap<String, String>>,
    /// Wall-clock timeout in seconds (0/absent means "no timeout").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
}

impl NuCommandSpec {
    /// Build a minimal spec that just runs `command`.
    #[must_use]
    pub fn new(command: impl Into<String>) -> Self {
        Self {
            command: command.into(),
            cwd: None,
            env: None,
            timeout_secs: None,
        }
    }

    /// Set the working directory.
    #[must_use]
    pub fn with_cwd(mut self, cwd: impl Into<String>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    /// Set one environment variable.
    #[must_use]
    pub fn with_env_var(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.get_or_insert_with(HashMap::new).insert(key.into(), value.into());
        self
    }

    /// Set a wall-clock timeout in seconds.
    #[must_use]
    pub fn with_timeout(mut self, timeout_secs: u64) -> Self {
        self.timeout_secs = Some(timeout_secs);
        self
    }

    /// Validate spec fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when the command is blank.
    pub fn validate(&self) -> Result<(), Error> {
        if self.command.trim().is_empty() {
            return Err(Error::Invalid("command must not be empty".to_string()));
        }
        if self.timeout_secs == Some(0) {
            return Err(Error::Invalid("timeout_secs must be > 0".to_string()));
        }
        Ok(())
    }

    /// Render the `env KEY=VALUE ...` shell prefix, sorted for determinism.
    ///
    /// Blank env keys/values are skipped; a blank map yields an empty prefix.
    #[must_use]
    pub fn env_prefix(&self) -> String {
        let Some(map) = self.env.as_ref() else {
            return String::new();
        };
        let mut pairs: Vec<(&str, &str)> = map
            .iter()
            .filter(|(k, v)| !k.trim().is_empty() && !v.is_empty())
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        pairs.sort_unstable();
        if pairs.is_empty() {
            return String::new();
        }
        let mut out = String::from("export ");
        for (k, v) in pairs {
            out.push_str(&crate::client::shell_quote(&format!("{k}={v}")));
            out.push(' ');
        }
        out.push_str("&& ");
        out
    }

    /// Render the full shell command honoring cwd, env, and timeout.
    ///
    /// Order of wrapping (outermost first): `timeout N sh -c '<env-prefixed
    /// cd-wrapped command>'`.
    #[must_use]
    pub fn shell_command(&self) -> String {
        let cwd = self.cwd.as_deref();
        let env_prefix = self.env_prefix();
        let base = if env_prefix.is_empty() {
            build_command_with_timeout(&self.command, cwd, None)
        } else {
            let prefixed = format!("{env_prefix}{}", self.command);
            build_command_with_timeout(&prefixed, cwd, None)
        };
        match self.timeout_secs.filter(|&s| s > 0) {
            Some(secs) => format!("timeout {secs} sh -c {}", crate::client::shell_quote(&base)),
            None => base,
        }
    }

    /// Full guest command including the exit sentinel wrapper, ready for
    /// submission to the ChronoVM exec endpoint.
    #[must_use]
    pub fn wrapped_command(&self) -> String {
        build_wrapped_command(&self.shell_command())
    }
}

/// Serializable record row describing one microVM sandbox.
///
/// Designed to round-trip through `to json | from json` in Nushell.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NuSandboxRow {
    /// Logical sandbox name used by this plugin.
    pub sandbox_name: String,
    /// Concrete ChronoVM sandbox id.
    pub sandbox_id: String,
    /// Template id the sandbox was created from.
    pub template: String,
    /// vCPU count.
    pub vcpus: u32,
    /// Memory (MiB).
    pub mem_mib: u32,
    /// Current lifecycle state (`created`, `sleeping`, ...).
    pub state: String,
}

impl NuSandboxRow {
    /// Build a freshly-created row.
    #[must_use]
    pub fn created(
        sandbox_name: impl Into<String>,
        sandbox_id: impl Into<String>,
        template: impl Into<String>,
        vcpus: u32,
        mem_mib: u32,
    ) -> Self {
        Self {
            sandbox_name: sandbox_name.into(),
            sandbox_id: sandbox_id.into(),
            template: template.into(),
            vcpus,
            mem_mib,
            state: "created".to_string(),
        }
    }

    /// Return a copy with a new lifecycle state.
    #[must_use]
    pub fn with_state(mut self, state: impl Into<String>) -> Self {
        self.state = state.into();
        self
    }

    /// JSON serialization for Nushell `from json` pipelines.
    ///
    /// # Errors
    /// Propagates serde errors (never for these plain field types).
    pub fn to_json(&self) -> Result<String, Error> {
        serde_json::to_string(self).map_err(|e| e.into())
    }
}

/// Serializable record row for one executed command.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NuExecRow {
    /// Logical sandbox name the command ran in.
    pub sandbox_name: String,
    /// Process exit code.
    pub exit_code: i32,
    /// `exit_code == 0`.
    pub ok: bool,
    /// Clean stdout (sentinel lines stripped).
    pub stdout: String,
    /// Raw stderr.
    pub stderr: String,
    /// Wall-clock duration in milliseconds as measured by the guest wrapper.
    pub duration_ms: u64,
}

impl NuExecRow {
    /// True when the command exited successfully.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.ok && self.exit_code == 0
    }

    /// Non-empty stdout lines, each `.trim()`ed, joined with `\n`.
    ///
    /// Useful for pipeline assertions that never flake on trailing whitespace.
    #[must_use]
    pub fn trimmed_stdout_lines(&self) -> String {
        self.stdout
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// JSON serialization for Nushell `from json` pipelines.
    ///
    /// # Errors
    /// Propagates serde errors (never for these plain field types).
    pub fn to_json(&self) -> Result<String, Error> {
        serde_json::to_string(self).map_err(|e| e.into())
    }
}

/// Serializable swarm report: one row per executed branch plus tallies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NuSwarmReport {
    /// Merkle CoW checkpoint id the swarm forked from.
    pub checkpoint_id: String,
    /// One [`NuExecRow`] per branch.
    pub rows: Vec<NuExecRow>,
    /// Count of branches with `ok == true`.
    pub passed: usize,
    /// Count of branches that failed (non-zero exit or branch error).
    pub failed: usize,
}

impl NuSwarmReport {
    /// Build a report from rows, computing passed/failed tallies.
    #[must_use]
    pub fn from_rows(checkpoint_id: impl Into<String>, rows: Vec<NuExecRow>) -> Self {
        let passed = rows.iter().filter(|r| r.is_success()).count();
        let failed = rows.len() - passed;
        Self {
            checkpoint_id: checkpoint_id.into(),
            rows,
            passed,
            failed,
        }
    }

    /// True when every branch passed.
    #[must_use]
    pub fn all_passed(&self) -> bool {
        self.failed == 0 && !self.rows.is_empty()
    }

    /// JSON serialization for Nushell `from json` pipelines.
    ///
    /// # Errors
    /// Propagates serde errors.
    pub fn to_json(&self) -> Result<String, Error> {
        serde_json::to_string(self).map_err(|e| e.into())
    }
}

/// The ten plugin commands exposed to Nushell structured pipelines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NuPluginCommand {
    /// Create a fresh microVM sandbox.
    Create,
    /// Execute a command inside a sandbox.
    Exec,
    /// Upload bytes into a sandbox.
    Upload,
    /// Download bytes from a sandbox.
    Download,
    /// Checkpoint a sandbox (Merkle CoW).
    Snapshot,
    /// Fork a new sandbox from a checkpoint (CoW fanout).
    Fork,
    /// Fan out a parallel swarm from one checkpoint.
    SwarmFanout,
    /// Park an idle sandbox at `$0/hr`.
    Sleep,
    /// Wake a sleeping sandbox.
    Wake,
    /// Destroy a sandbox idempotently.
    Destroy,
}

impl NuPluginCommand {
    /// Every variant, in canonical order.
    #[must_use]
    pub const fn all() -> [Self; 10] {
        [
            Self::Create,
            Self::Exec,
            Self::Upload,
            Self::Download,
            Self::Snapshot,
            Self::Fork,
            Self::SwarmFanout,
            Self::Sleep,
            Self::Wake,
            Self::Destroy,
        ]
    }

    /// Canonical static string name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Exec => "exec",
            Self::Upload => "upload",
            Self::Download => "download",
            Self::Snapshot => "snapshot",
            Self::Fork => "fork",
            Self::SwarmFanout => "swarm_fanout",
            Self::Sleep => "sleep",
            Self::Wake => "wake",
            Self::Destroy => "destroy",
        }
    }

    /// Parse from a command name, case- and whitespace-insensitive.
    ///
    /// # Errors
    /// Returns [`Error::Unsupported`] listing valid names on no match.
    pub fn parse(raw: &str) -> Result<Self, Error> {
        let needle = raw.trim().to_lowercase();
        Self::all()
            .into_iter()
            .find(|c| c.as_str() == needle)
            .ok_or_else(|| {
                Error::Unsupported(format!(
                    "unknown plugin command {raw:?}; valid: {}",
                    Self::all()
                        .iter()
                        .map(|c| c.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ))
            })
    }

    /// True when this command requires a sandbox name.
    #[must_use]
    pub const fn requires_sandbox(self) -> bool {
        !matches!(self, Self::Create)
    }

    /// Validate an argument map for this command.
    ///
    /// `Create` requires `template`; `Exec`/`SwarmFanout` require `command`;
    /// `Upload`/`Download` require `path`; `Fork` requires `checkpoint_id`.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when a required argument is missing or blank.
    pub fn validate(self, args: &HashMap<String, String>) -> Result<(), Error> {
        fn has(args: &HashMap<String, String>, key: &str) -> bool {
            args.get(key)
                .map(|v| !v.trim().is_empty())
                .unwrap_or(false)
        }
        let required: &[&str] = match self {
            Self::Create => &["template"],
            Self::Exec => &["command"],
            Self::Upload | Self::Download => &["path"],
            Self::Fork => &["checkpoint_id"],
            Self::SwarmFanout => &["command"],
            Self::Snapshot | Self::Sleep | Self::Wake | Self::Destroy => &[],
        };
        for key in required {
            if !has(args, key) {
                return Err(Error::Invalid(format!(
                    "{} requires a non-blank {key:?} argument",
                    self.as_str()
                )));
            }
        }
        Ok(())
    }

    /// JSON serialization for Nushell pipelines.
    ///
    /// # Errors
    /// Propagates serde errors (never for these unit variants).
    pub fn to_json(&self) -> Result<String, Error> {
        serde_json::to_string(self).map_err(|e| e.into())
    }
}

/// Argument bundle for the [`ChronoVmNuPlugin`] surface.
#[derive(Debug, Clone, Default)]
pub struct NuPluginArgs {
    /// Sandbox name.
    pub sandbox_name: String,
    /// Free-form arguments (template, command, path, checkpoint_id, ...).
    pub args: HashMap<String, String>,
}

impl NuPluginArgs {
    /// Build empty args for a sandbox name.
    #[must_use]
    pub fn new(sandbox_name: impl Into<String>) -> Self {
        Self {
            sandbox_name: sandbox_name.into(),
            args: HashMap::new(),
        }
    }

    /// Insert one argument.
    #[must_use]
    pub fn with_arg(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.args.insert(key.into(), value.into());
        self
    }

    /// Look up an argument.
    #[must_use]
    pub fn arg(&self, key: &str) -> Option<&str> {
        self.args.get(key).map(String::as_str)
    }
}

/// Async Nushell plugin trait over ChronoVM microVM swarms.
///
/// Every method returns structured rows or values that serialize cleanly to
/// JSON for Nushell pipelines.
#[async_trait]
pub trait ChronoVmNu: Send + Sync {
    /// Create a sandbox and return a [`NuSandboxRow`].
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn create(
        &self,
        name: &str,
        template: &str,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<NuSandboxRow, Error>;

    /// Execute a [`NuCommandSpec`] and return a [`NuExecRow`].
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn exec(&self, name: &str, spec: &NuCommandSpec) -> Result<NuExecRow, Error>;

    /// Upload bytes into a sandbox.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn upload(&self, name: &str, path: &str, bytes: &[u8]) -> Result<(), Error>;

    /// Download bytes from a sandbox.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn download(&self, name: &str, path: &str) -> Result<Vec<u8>, Error>;

    /// Checkpoint a sandbox (Merkle CoW), returning the checkpoint id.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn snapshot(&self, name: &str) -> Result<String, Error>;

    /// Fork a new sandbox from a checkpoint and return a [`NuSandboxRow`].
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn fork(
        &self,
        ckpt_id: &str,
        new_name: &str,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<NuSandboxRow, Error>;

    /// Fan out N parallel branch executions from one checkpoint, returning a
    /// [`NuSwarmReport`]. Branch failures never abort the whole swarm.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn swarm_fanout(
        &self,
        ckpt_id: &str,
        names: &[String],
        spec: &NuCommandSpec,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<NuSwarmReport, Error>;

    /// Sleep an idle sandbox at `$0/hr`.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn sleep(&self, name: &str) -> Result<(), Error>;

    /// Wake a sleeping sandbox.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn wake(&self, name: &str) -> Result<(), Error>;

    /// Destroy a sandbox idempotently.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn destroy(&self, name: &str) -> Result<(), Error>;

    /// Destroy every tracked sandbox; returns the first error, if any.
    ///
    /// # Errors
    /// Propagates the first destroy error.
    async fn teardown_all(&self) -> Result<(), Error>;
}

#[derive(Debug)]
struct PluginState {
    engine: ChronoVmEngine,
    checkpoints: RwLock<HashMap<String, String>>,
}

/// Concrete Nushell plugin implementation backed by ChronoVM.
#[derive(Debug, Clone)]
pub struct ChronoVmNuPlugin {
    state: Arc<PluginState>,
}

impl ChronoVmNuPlugin {
    /// Build from engine.
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self {
            state: Arc::new(PluginState {
                engine,
                checkpoints: RwLock::new(HashMap::new()),
            }),
        }
    }

    /// Build as `Arc`.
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

    /// Borrow the underlying engine.
    #[must_use]
    pub fn engine(&self) -> &ChronoVmEngine {
        &self.state.engine
    }

    /// Most recent checkpoint id captured for a sandbox, if any.
    #[must_use]
    pub async fn last_checkpoint_id(&self, name: &str) -> Option<String> {
        self.state.checkpoints.read().await.get(name).cloned()
    }

    async fn remember_checkpoint(&self, name: &str, ckpt_id: &str) {
        self.state
            .checkpoints
            .write()
            .await
            .insert(name.to_string(), ckpt_id.to_string());
    }

    /// One branch of a parallel swarm fanout.
    async fn run_branch(
        &self,
        ckpt_id: &str,
        name: &str,
        spec: &NuCommandSpec,
        vcpus: u32,
        mem_mib: u32,
    ) -> NuExecRow {
        let plugin = ChronoVmNuPlugin::new(self.state.engine.clone_for_parallel());
        let forked = plugin.fork(ckpt_id, name, vcpus, mem_mib).await;
        let sandbox_row = match forked {
            Ok(row) => row,
            Err(e) => {
                return NuExecRow {
                    sandbox_name: name.to_string(),
                    exit_code: -1,
                    ok: false,
                    stdout: String::new(),
                    stderr: format!("fork failed: {e}"),
                    duration_ms: 0,
                };
            }
        };
        match plugin.exec(&sandbox_row.sandbox_name, spec).await {
            Ok(row) => row,
            Err(e) => NuExecRow {
                sandbox_name: sandbox_row.sandbox_name,
                exit_code: -1,
                ok: false,
                stdout: String::new(),
                stderr: format!("exec failed: {e}"),
                duration_ms: 0,
            },
        }
    }
}

#[async_trait]
impl ChronoVmNu for ChronoVmNuPlugin {
    async fn create(
        &self,
        name: &str,
        template: &str,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<NuSandboxRow, Error> {
        if name.trim().is_empty() {
            return Err(Error::Invalid("sandbox name must not be empty".to_string()));
        }
        if template.trim().is_empty() {
            return Err(Error::Invalid("template must not be empty".to_string()));
        }
        if vcpus == 0 {
            return Err(Error::Invalid("vcpus must be > 0".to_string()));
        }
        if mem_mib == 0 {
            return Err(Error::Invalid("mem_mib must be > 0".to_string()));
        }
        let template = if template.trim().is_empty() {
            DEFAULT_TEMPLATE
        } else {
            template.trim()
        };
        let sandbox_id = self
            .state
            .engine
            .create_registered_sandbox(name, template, vcpus, mem_mib)
            .await?;
        tracing::info!("provisioned nushell sandbox {sandbox_id} as {name}");
        Ok(NuSandboxRow::created(
            name, sandbox_id, template, vcpus, mem_mib,
        ))
    }

    async fn exec(&self, name: &str, spec: &NuCommandSpec) -> Result<NuExecRow, Error> {
        spec.validate()?;
        let sandbox_id = self.state.engine.resolve_sandbox_id(name).await;
        let started = std::time::Instant::now();
        let out = self
            .state
            .engine
            .exec_raw(&sandbox_id, &spec.wrapped_command())
            .await?;
        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        Ok(NuExecRow {
            sandbox_name: name.to_string(),
            exit_code: out.exit_code,
            ok: out.is_success(),
            stdout: out.stdout,
            stderr: out.stderr,
            duration_ms,
        })
    }

    async fn upload(&self, name: &str, path: &str, bytes: &[u8]) -> Result<(), Error> {
        if path.trim().is_empty() {
            return Err(Error::Invalid("upload path must not be empty".to_string()));
        }
        let sandbox_id = self.state.engine.resolve_sandbox_id(name).await;
        self.state
            .engine
            .write_file_bytes(&sandbox_id, path, bytes, None)
            .await
    }

    async fn download(&self, name: &str, path: &str) -> Result<Vec<u8>, Error> {
        if path.trim().is_empty() {
            return Err(Error::Invalid("download path must not be empty".to_string()));
        }
        let sandbox_id = self.state.engine.resolve_sandbox_id(name).await;
        self.state.engine.read_file_bytes(&sandbox_id, path, None).await
    }

    async fn snapshot(&self, name: &str) -> Result<String, Error> {
        let sandbox_id = self.state.engine.resolve_sandbox_id(name).await;
        let ckpt_id = self.state.engine.checkpoint_sandbox(&sandbox_id).await?;
        self.remember_checkpoint(name, &ckpt_id).await;
        tracing::debug!("checkpointed sandbox {name} as {ckpt_id}");
        Ok(ckpt_id)
    }

    async fn fork(
        &self,
        ckpt_id: &str,
        new_name: &str,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<NuSandboxRow, Error> {
        if ckpt_id.trim().is_empty() {
            return Err(Error::Invalid("checkpoint id must not be empty".to_string()));
        }
        if new_name.trim().is_empty() {
            return Err(Error::Invalid("new sandbox name must not be empty".to_string()));
        }
        let vcpus = if vcpus == 0 { DEFAULT_VCPUS } else { vcpus };
        let mem_mib = if mem_mib == 0 { DEFAULT_MEM_MIB } else { mem_mib };
        let sandbox_id = self
            .state
            .engine
            .fork_registered_sandbox(ckpt_id, new_name, vcpus, mem_mib)
            .await?;
        tracing::info!("forked sandbox from {ckpt_id} as {new_name}");
        Ok(NuSandboxRow::created(new_name, sandbox_id, ckpt_id, vcpus, mem_mib))
    }

    async fn swarm_fanout(
        &self,
        ckpt_id: &str,
        names: &[String],
        spec: &NuCommandSpec,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<NuSwarmReport, Error> {
        if ckpt_id.trim().is_empty() {
            return Err(Error::Invalid("checkpoint id must not be empty".to_string()));
        }
        spec.validate()?;
        if names.is_empty() {
            return Err(Error::Invalid("swarm fanout needs at least one name".to_string()));
        }
        let vcpus = if vcpus == 0 { DEFAULT_VCPUS } else { vcpus };
        let mem_mib = if mem_mib == 0 { DEFAULT_MEM_MIB } else { mem_mib };

        let mut set = tokio::task::JoinSet::new();
        for name in names {
            let plugin = self.clone();
            let ckpt = ckpt_id.to_string();
            let name = name.clone();
            let spec = spec.clone();
            set.spawn(async move {
                plugin.run_branch(&ckpt, &name, &spec, vcpus, mem_mib).await
            });
        }

        let mut rows: Vec<NuExecRow> = Vec::with_capacity(names.len());
        while let Some(joined) = set.join_next().await {
            match joined {
                Ok(row) => rows.push(row),
                Err(e) => rows.push(NuExecRow {
                    sandbox_name: "unknown".to_string(),
                    exit_code: -1,
                    ok: false,
                    stdout: String::new(),
                    stderr: format!("branch task failed: {e}"),
                    duration_ms: 0,
                }),
            }
        }
        // Stable order matching the requested names where possible.
        rows.sort_by(|a, b| a.sandbox_name.cmp(&b.sandbox_name));
        Ok(NuSwarmReport::from_rows(ckpt_id, rows))
    }

    async fn sleep(&self, name: &str) -> Result<(), Error> {
        let sandbox_id = self.state.engine.resolve_sandbox_id(name).await;
        self.state.engine.sleep_sandbox(&sandbox_id).await?;
        tracing::debug!("slept sandbox {name} at $0/hr");
        Ok(())
    }

    async fn wake(&self, name: &str) -> Result<(), Error> {
        let sandbox_id = self.state.engine.resolve_sandbox_id(name).await;
        self.state.engine.wake_sandbox(&sandbox_id).await?;
        tracing::debug!("woke sandbox {name}");
        Ok(())
    }

    async fn destroy(&self, name: &str) -> Result<(), Error> {
        self.state.engine.destroy_registered_sandbox(name).await?;
        self.state.checkpoints.write().await.remove(name);
        tracing::debug!("destroyed sandbox {name}");
        Ok(())
    }

    async fn teardown_all(&self) -> Result<(), Error> {
        self.state.engine.destroy_all_sandboxes().await
    }
}