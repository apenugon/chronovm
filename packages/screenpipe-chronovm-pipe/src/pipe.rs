//! Screenpipe pipe abstractions and the ChronoVM backend.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use crate::client::{
    build_env_and_cwd_command, DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS,
    DEFAULT_WORKDIR, MAX_FANOUT_WIDTH,
};
use crate::engine::ChronoVmEngine;
use crate::error::Error;

// ---------------------------------------------------------------------------
// PipeTrustPolicy & PipeOffloadDecision
// ---------------------------------------------------------------------------

/// Policy for deciding whether a Screenpipe pipe runs locally or offloads to
/// a ChronoVM KVM microVM.
///
/// The policy evaluates four criteria:
/// 1. **Trust level**: untrusted community pipes should be hardware-isolated.
/// 2. **Network/browser actions**: pipes that hit the network or drive a browser
///    benefit from isolation.
/// 3. **Burst compute**: pipes processing large frame counts or heavy OCR can
///    saturate the local CPU.
/// 4. **Explicit override**: the operator can force a decision.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PipeTrustPolicy {
    /// If true, untrusted community pipes offload to ChronoVM.
    pub offload_untrusted: bool,
    /// If true, pipes with network/browser actions offload.
    pub offload_network_actions: bool,
    /// If true, pipes with burst compute (large OCR batches) offload.
    pub offload_burst_compute: bool,
    /// Frame count above which a pipe is considered "burst compute".
    pub burst_threshold_frames: u64,
    /// If true, all pipes offload regardless of criteria (explicit override).
    pub force_offload_all: bool,
    /// If true, no pipes offload (local-only mode).
    pub force_local_only: bool,
}

impl PipeTrustPolicy {
    /// Build a policy with sensible defaults for community pipes:
    /// offload untrusted, offload network actions, offload burst compute.
    #[must_use]
    pub fn default_for_community_pipes() -> Self {
        Self {
            offload_untrusted: true,
            offload_network_actions: true,
            offload_burst_compute: true,
            burst_threshold_frames: 100,
            force_offload_all: false,
            force_local_only: false,
        }
    }

    /// Build a local-only policy (never offload).
    #[must_use]
    pub fn local_only() -> Self {
        Self {
            offload_untrusted: false,
            offload_network_actions: false,
            offload_burst_compute: false,
            burst_threshold_frames: u64::MAX,
            force_offload_all: false,
            force_local_only: true,
        }
    }

    /// Build an offload-all policy.
    #[must_use]
    pub fn offload_all() -> Self {
        Self {
            offload_untrusted: true,
            offload_network_actions: true,
            offload_burst_compute: true,
            burst_threshold_frames: 0,
            force_offload_all: true,
            force_local_only: false,
        }
    }

    /// Set the burst threshold.
    #[must_use]
    pub fn with_burst_threshold(mut self, frames: u64) -> Self {
        self.burst_threshold_frames = frames;
        self
    }

    /// Evaluate the offload decision for a pipe.
    #[must_use]
    pub fn decide(
        &self,
        is_untrusted: bool,
        has_network_actions: bool,
        has_browser_actions: bool,
        burst_frame_count: u64,
    ) -> PipeOffloadDecision {
        if self.force_local_only {
            return PipeOffloadDecision::RunLocal;
        }
        if self.force_offload_all {
            return PipeOffloadDecision::OffloadToKvm(
                "force_offload_all policy override".to_string(),
            );
        }
        if self.offload_untrusted && is_untrusted {
            return PipeOffloadDecision::OffloadToKvm(
                "untrusted community pipe".to_string(),
            );
        }
        if self.offload_network_actions && (has_network_actions || has_browser_actions) {
            return PipeOffloadDecision::OffloadToKvm(
                "network or browser actions".to_string(),
            );
        }
        if self.offload_burst_compute && burst_frame_count >= self.burst_threshold_frames {
            return PipeOffloadDecision::OffloadToKvm(format!(
                "burst compute: {burst_frame_count} frames >= threshold {}",
                self.burst_threshold_frames
            ));
        }
        PipeOffloadDecision::RunLocal
    }
}

/// Decision from the trust policy: run locally or offload to a ChronoVM KVM
/// microVM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PipeOffloadDecision {
    /// Run the pipe on the local machine.
    RunLocal,
    /// Offload the pipe to a ChronoVM KVM microVM with the given reason.
    OffloadToKvm(String),
}

impl PipeOffloadDecision {
    /// True when the pipe should offload to ChronoVM.
    #[must_use]
    pub fn should_offload(&self) -> bool {
        matches!(self, Self::OffloadToKvm(_))
    }

    /// Extract the offload reason if offloading.
    #[must_use]
    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::OffloadToKvm(r) => Some(r.as_str()),
            Self::RunLocal => None,
        }
    }
}

impl std::fmt::Display for PipeOffloadDecision {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RunLocal => f.write_str("run_local"),
            Self::OffloadToKvm(r) => write!(f, "offload_to_kvm({r})"),
        }
    }
}

// ---------------------------------------------------------------------------
// PipeContextPayload
// ---------------------------------------------------------------------------

/// JSON context payload synced into the pipe microVM.
///
/// Carries OCR frames, transcript chunks, app name, window title, and custom
/// key-value metadata. Serialized as JSON and written to the microVM's
/// workdir for the pipe to read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipeContextPayload {
    /// OCR frames captured by Screenpipe.
    #[serde(default)]
    pub ocr_frames: Vec<String>,
    /// Transcript chunks from audio capture.
    #[serde(default)]
    pub transcript_chunks: Vec<String>,
    /// Application name that triggered the pipe.
    #[serde(default)]
    pub app_name: Option<String>,
    /// Window title that triggered the pipe.
    #[serde(default)]
    pub window_title: Option<String>,
    /// Custom metadata key-value pairs.
    #[serde(default)]
    pub metadata: HashMap<String, String>,
}

impl PipeContextPayload {
    /// Build an empty context.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Attach OCR frames.
    #[must_use]
    pub fn with_ocr_frames(mut self, frames: Vec<String>) -> Self {
        self.ocr_frames = frames;
        self
    }

    /// Attach transcript chunks.
    #[must_use]
    pub fn with_transcript_chunks(mut self, chunks: Vec<String>) -> Self {
        self.transcript_chunks = chunks;
        self
    }

    /// Attach app name.
    #[must_use]
    pub fn with_app_name(mut self, name: impl Into<String>) -> Self {
        self.app_name = Some(name.into());
        self
    }

    /// Attach window title.
    #[must_use]
    pub fn with_window_title(mut self, title: impl Into<String>) -> Self {
        self.window_title = Some(title.into());
        self
    }

    /// Attach a metadata key-value pair.
    #[must_use]
    pub fn with_metadata(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.metadata.insert(key.into(), value.into());
        self
    }

    /// Serialize to JSON bytes.
    ///
    /// # Errors
    /// Returns [`Error::Buffer`] on serialization failure.
    pub fn to_json(&self) -> Result<Vec<u8>, Error> {
        serde_json::to_vec(self).map_err(|e| Error::Buffer(format!("context serialize: {e}")))
    }

    /// Deserialize from JSON bytes.
    ///
    /// # Errors
    /// Returns [`Error::Buffer`] on deserialization failure.
    pub fn from_json(bytes: &[u8]) -> Result<Self, Error> {
        serde_json::from_slice(bytes).map_err(|e| Error::Buffer(format!("context deserialize: {e}")))
    }

    /// Validate context fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        for frame in &self.ocr_frames {
            if frame.len() > 1_000_000 {
                return Err(Error::Invalid("OCR frame exceeds 1MB limit".to_string()));
            }
        }
        for chunk in &self.transcript_chunks {
            if chunk.len() > 1_000_000 {
                return Err(Error::Invalid("transcript chunk exceeds 1MB limit".to_string()));
            }
        }
        Ok(())
    }
}

/// Derive a deterministic hash of a context payload for cache-key dedup.
#[must_use]
pub fn derive_context_hash(payload: &PipeContextPayload) -> String {
    let json = serde_json::to_string(payload).unwrap_or_else(|_| format!("{:?}", payload));
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in json.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("fnv1a:{hash:016x}")
}

// ---------------------------------------------------------------------------
// PipeRunSpec
// ---------------------------------------------------------------------------

/// Specification of one pipe command to run inside a pipe VM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PipeRunSpec {
    /// Logical pipe id.
    pub pipe_id: String,
    /// Shell command to run.
    pub command: String,
    /// Optional working directory (defaults to the pipe VM workdir).
    pub cwd: Option<String>,
    /// POSIX environment variables for this pipe run.
    pub env: Vec<(String, String)>,
    /// Wall-clock timeout in seconds.
    pub timeout_secs: u64,
}

impl PipeRunSpec {
    /// Build a run spec with defaults from a pipe id and command.
    ///
    /// Defaults: no cwd, no env, 300 s timeout.
    #[must_use]
    pub fn new(pipe_id: impl Into<String>, command: impl Into<String>) -> Self {
        Self {
            pipe_id: pipe_id.into(),
            command: command.into(),
            cwd: None,
            env: Vec::new(),
            timeout_secs: 300,
        }
    }

    /// Attach a working directory.
    #[must_use]
    pub fn with_cwd(mut self, cwd: impl Into<String>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    /// Attach a POSIX env var.
    #[must_use]
    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// Attach a wall-clock timeout.
    #[must_use]
    pub fn with_timeout(mut self, secs: u64) -> Self {
        self.timeout_secs = secs;
        self
    }

    /// Validate spec fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.pipe_id.trim().is_empty() {
            return Err(Error::Invalid("pipe_id must not be empty".to_string()));
        }
        if self.command.trim().is_empty() {
            return Err(Error::Invalid("command must not be empty".to_string()));
        }
        for (k, _) in &self.env {
            if k.trim().is_empty() {
                return Err(Error::Invalid("env keys must not be empty".to_string()));
            }
        }
        if self.timeout_secs == 0 {
            return Err(Error::Invalid("timeout_secs must be > 0".to_string()));
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// PipeRunOutcome
// ---------------------------------------------------------------------------

/// Result of one pipe command execution.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PipeRunOutcome {
    /// Logical pipe id.
    pub pipe_id: String,
    /// Concrete sandbox id the pipe ran in.
    pub sandbox_id: String,
    /// Process exit code.
    pub exit_code: i32,
    /// Clean stdout (sentinel stripped).
    pub stdout: String,
    /// Raw stderr.
    pub stderr: String,
    /// Wall-clock duration in milliseconds.
    pub duration_ms: u64,
}

impl PipeRunOutcome {
    /// True when the pipe exited successfully.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

// ---------------------------------------------------------------------------
// PipeCheckpoint
// ---------------------------------------------------------------------------

/// A Merkle CoW pipe-state checkpoint captured from a pipe VM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PipeCheckpoint {
    /// Logical pipe id the checkpoint was captured from.
    pub pipe_id: String,
    /// ChronoVM Merkle CoW checkpoint id.
    pub checkpoint_id: String,
    /// Deterministic content/cache key for deduplication.
    pub cache_key: String,
}

impl PipeCheckpoint {
    /// Build a checkpoint record.
    #[must_use]
    pub fn new(
        pipe_id: impl Into<String>,
        checkpoint_id: impl Into<String>,
        cache_key: impl Into<String>,
    ) -> Self {
        Self {
            pipe_id: pipe_id.into(),
            checkpoint_id: checkpoint_id.into(),
            cache_key: cache_key.into(),
        }
    }

    /// Validate checkpoint fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.pipe_id.trim().is_empty() {
            return Err(Error::Invalid("pipe_id must not be empty".to_string()));
        }
        if self.checkpoint_id.trim().is_empty() {
            return Err(Error::Invalid("checkpoint_id must not be empty".to_string()));
        }
        if self.cache_key.trim().is_empty() {
            return Err(Error::Invalid("cache_key must not be empty".to_string()));
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// PipeSwarmReport
// ---------------------------------------------------------------------------

/// Aggregated report of an N-way parallel CoW pipe-variant fanout.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PipeSwarmReport {
    /// Merkle CoW checkpoint id every variant was forked from.
    pub checkpoint_id: String,
    /// Per-variant outcomes (sorted by variant order).
    pub outcomes: Vec<PipeRunOutcome>,
    /// Count of variants with exit code 0.
    pub passed: usize,
    /// Count of variants with non-zero exit code.
    pub failed: usize,
}

impl PipeSwarmReport {
    /// True when every variant passed.
    #[must_use]
    pub fn all_passed(&self) -> bool {
        self.failed == 0 && !self.outcomes.is_empty()
    }

    /// Re-tally `passed`/`failed` from the outcome list.
    pub fn retally(&mut self) {
        self.passed = self.outcomes.iter().filter(|r| r.is_success()).count();
        self.failed = self.outcomes.len() - self.passed;
    }
}

// ---------------------------------------------------------------------------
// ScreenpipePipeVm handle
// ---------------------------------------------------------------------------

/// Handle for one open Screenpipe pipe VM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ScreenpipePipeVm {
    /// Logical pipe id.
    pub pipe_id: String,
    /// Concrete ChronoVM sandbox id.
    pub sandbox_id: String,
    /// Template the VM was created from.
    pub base_template: String,
    /// Working directory inside the microVM.
    pub workdir: String,
    /// vCPU count the VM was created with.
    pub vcpus: u32,
    /// Memory (MiB) the VM was created with.
    pub mem_mib: u32,
    /// Whether the VM is currently sleeping at `$0/hr`.
    pub sleeping: bool,
}

impl ScreenpipePipeVm {
    /// True when the VM is live and ready for exec or checkpoint.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        !self.sleeping
    }
}

// ---------------------------------------------------------------------------
// ScreenpipeKvmBackend trait
// ---------------------------------------------------------------------------

/// The Screenpipe pipe backend.
#[async_trait]
pub trait ScreenpipeKvmBackend: Send + Sync {
    /// Stable identifier for this backend implementation.
    fn backend_name(&self) -> &'static str;

    /// Provision an isolated KVM pipe VM.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn provision_pipe_vm(
        &self,
        pipe_id: &str,
        workdir: &str,
        policy: &PipeTrustPolicy,
    ) -> Result<ScreenpipePipeVm, Error>;

    /// Sync a JSON context payload into the pipe VM (base64 transport).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn sync_context_json(
        &self,
        pipe_id: &str,
        context: &PipeContextPayload,
    ) -> Result<(), Error>;

    /// Read pipe output bytes (base64 transport).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn read_pipe_output(&self, pipe_id: &str, guest_path: &str) -> Result<Vec<u8>, Error>;

    /// Execute a pipe command honoring cwd and POSIX `export` env.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn execute_pipe(
        &self,
        pipe_id: &str,
        spec: &PipeRunSpec,
    ) -> Result<PipeRunOutcome, Error>;

    /// Snapshot the pipe state (Merkle CoW) with a dedup cache key.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn snapshot_pipe_state(
        &self,
        pipe_id: &str,
        cache_key: &str,
    ) -> Result<PipeCheckpoint, Error>;

    /// Fan out N-way parallel CoW pipe variants from a checkpoint using
    /// isolated engine clones, registering each variant on the parent engine
    /// AND the parent domain tracker map.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] when the fanout width exceeds
    /// [`MAX_FANOUT_WIDTH`] or no variant can be forked.
    async fn fanout_pipe_variants_cow(
        &self,
        pipe_id: &str,
        ckpt: &PipeCheckpoint,
        variants: &[PipeRunSpec],
    ) -> Result<PipeSwarmReport, Error>;

    /// Sleep a pipe VM between triggers at `$0/hr`.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn sleep_between_triggers(&self, pipe_id: &str) -> Result<(), Error>;

    /// Wake a sleeping pipe VM for the next trigger.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn wake_for_trigger(&self, pipe_id: &str) -> Result<(), Error>;

    /// Destroy a pipe VM idempotently.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn destroy_pipe_vm(&self, pipe_id: &str) -> Result<(), Error>;

    /// Destroy all tracked pipe VMs; returns the first error, if any.
    ///
    /// # Errors
    /// Returns the first destroy error encountered.
    async fn destroy_all(&self) -> Result<(), Error>;
}

// ---------------------------------------------------------------------------
// ChronoVmScreenpipeBackend
// ---------------------------------------------------------------------------

/// Shared, `Arc`-able state for [`ChronoVmScreenpipeBackend`].
#[derive(Debug)]
struct BackendState {
    engine: ChronoVmEngine,
    vms: RwLock<HashMap<String, ScreenpipePipeVm>>,
    checkpoints: RwLock<HashMap<String, PipeCheckpoint>>,
}

/// Concrete Screenpipe pipe backend backed by ChronoVM.
#[derive(Debug, Clone)]
pub struct ChronoVmScreenpipeBackend {
    state: Arc<BackendState>,
}

impl ChronoVmScreenpipeBackend {
    /// Build from engine.
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self {
            state: Arc::new(BackendState {
                engine,
                vms: RwLock::new(HashMap::new()),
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

    /// Track a pipe VM.
    async fn track_vm(&self, vm: &ScreenpipePipeVm) {
        self.state
            .vms
            .write()
            .await
            .insert(vm.pipe_id.clone(), vm.clone());
    }

    /// Retrieve a tracked pipe VM.
    #[must_use]
    pub async fn get_vm(&self, pipe_id: &str) -> Option<ScreenpipePipeVm> {
        self.state.vms.read().await.get(pipe_id).cloned()
    }

    /// Number of tracked pipe VMs.
    #[must_use]
    pub async fn tracked_vm_count(&self) -> usize {
        self.state.vms.read().await.len()
    }

    /// Store a pipe checkpoint in the domain tracker.
    pub async fn track_checkpoint(&self, ckpt: &PipeCheckpoint) {
        self.state
            .checkpoints
            .write()
            .await
            .insert(ckpt.cache_key.clone(), ckpt.clone());
    }

    /// Retrieve a tracked pipe checkpoint by cache key.
    #[must_use]
    pub async fn get_checkpoint(&self, cache_key: &str) -> Option<PipeCheckpoint> {
        self.state.checkpoints.read().await.get(cache_key).cloned()
    }

    /// Number of tracked checkpoints.
    #[must_use]
    pub async fn tracked_checkpoint_count(&self) -> usize {
        self.state.checkpoints.read().await.len()
    }

    /// Look up a tracked pipe VM or fail with a state error.
    async fn require_vm(&self, pipe_id: &str) -> Result<ScreenpipePipeVm, Error> {
        self.get_vm(pipe_id).await.ok_or_else(|| {
            Error::State(format!(
                "unknown pipe {} (create it with provision_pipe_vm first)",
                pipe_id
            ))
        })
    }

    /// Mutate a tracked pipe VM's sleeping flag.
    async fn set_sleeping(&self, pipe_id: &str, sleeping: bool) {
        if let Some(vm) = self.state.vms.write().await.get_mut(pipe_id) {
            vm.sleeping = sleeping;
        }
    }

    /// Resolve the sandbox id backing a pipe or logical name.
    async fn resolve_sandbox(&self, pipe_id: &str) -> Result<String, Error> {
        let vm = self.get_vm(pipe_id).await;
        match vm {
            Some(vm) => Ok(vm.sandbox_id),
            None => {
                let resolved = self.state.engine.resolve_sandbox_id(pipe_id).await;
                if resolved == pipe_id {
                    Err(Error::State(format!(
                        "unknown pipe {} (create it with provision_pipe_vm first)",
                        pipe_id
                    )))
                } else {
                    Ok(resolved)
                }
            }
        }
    }

    /// Render and exec a prepared pipe command against a sandbox.
    async fn exec_pipe_in_sandbox(
        engine: &ChronoVmEngine,
        sandbox_id: &str,
        spec: &PipeRunSpec,
        default_workdir: &str,
    ) -> Result<PipeRunOutcome, Error> {
        let env_pairs: Vec<(&str, &str)> = spec
            .env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();

        // Default cwd to the pipe VM workdir when unset.
        let default_cwd = default_workdir.trim();
        let cwd = spec
            .cwd
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| (!default_cwd.is_empty()).then_some(default_cwd));
        let cwd = cwd.filter(|s| !s.is_empty());

        let prepared = build_env_and_cwd_command(&spec.command, cwd, &env_pairs);

        let started = Instant::now();
        let out = engine
            .exec_in(sandbox_id, &prepared, None, Some(spec.timeout_secs))
            .await?;
        Ok(PipeRunOutcome {
            pipe_id: spec.pipe_id.clone(),
            sandbox_id: sandbox_id.to_string(),
            exit_code: out.exit_code,
            stdout: out.stdout,
            stderr: out.stderr,
            duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        })
    }
}

#[async_trait]
impl ScreenpipeKvmBackend for ChronoVmScreenpipeBackend {
    fn backend_name(&self) -> &'static str {
        "chronovm-screenpipe-backend"
    }

    async fn provision_pipe_vm(
        &self,
        pipe_id: &str,
        workdir: &str,
        _policy: &PipeTrustPolicy,
    ) -> Result<ScreenpipePipeVm, Error> {
        if pipe_id.trim().is_empty() {
            return Err(Error::Invalid("pipe_id must not be empty".to_string()));
        }
        if !workdir.trim().starts_with('/') {
            return Err(Error::Invalid("workdir must be an absolute path".to_string()));
        }
        let sandbox_id = self
            .state
            .engine
            .create_registered_sandbox(
                pipe_id,
                DEFAULT_TEMPLATE,
                DEFAULT_VCPUS,
                DEFAULT_MEM_MIB,
            )
            .await?;
        let vm = ScreenpipePipeVm {
            pipe_id: pipe_id.to_string(),
            sandbox_id,
            base_template: DEFAULT_TEMPLATE.to_string(),
            workdir: workdir.to_string(),
            vcpus: DEFAULT_VCPUS,
            mem_mib: DEFAULT_MEM_MIB,
            sleeping: false,
        };
        self.track_vm(&vm).await;
        tracing::info!(
            "created Screenpipe pipe {} on {}",
            vm.pipe_id,
            vm.sandbox_id
        );
        Ok(vm)
    }

    async fn sync_context_json(
        &self,
        pipe_id: &str,
        context: &PipeContextPayload,
    ) -> Result<(), Error> {
        if pipe_id.trim().is_empty() {
            return Err(Error::Invalid("pipe_id must not be empty".to_string()));
        }
        context.validate()?;
        let sandbox_id = self.resolve_sandbox(pipe_id).await?;
        let json_bytes = context.to_json()?;
        let guest_path = format!("{}/.screenpipe/context.json", DEFAULT_WORKDIR);
        self.state
            .engine
            .write_file_bytes(&sandbox_id, &guest_path, &json_bytes, None)
            .await?;
        tracing::debug!("synced pipe context JSON to {guest_path} in {sandbox_id}");
        Ok(())
    }

    async fn read_pipe_output(&self, pipe_id: &str, guest_path: &str) -> Result<Vec<u8>, Error> {
        if pipe_id.trim().is_empty() {
            return Err(Error::Invalid("pipe_id must not be empty".to_string()));
        }
        if guest_path.trim().is_empty() {
            return Err(Error::Invalid("guest_path must not be empty".to_string()));
        }
        let sandbox_id = self.resolve_sandbox(pipe_id).await?;
        self.state
            .engine
            .read_file_bytes(&sandbox_id, guest_path, None)
            .await
    }

    async fn execute_pipe(
        &self,
        pipe_id: &str,
        spec: &PipeRunSpec,
    ) -> Result<PipeRunOutcome, Error> {
        if pipe_id.trim().is_empty() {
            return Err(Error::Invalid("pipe_id must not be empty".to_string()));
        }
        spec.validate()?;
        let vm = self.require_vm(pipe_id).await?;
        let sandbox_id = vm.sandbox_id.clone();
        Self::exec_pipe_in_sandbox(&self.state.engine, &sandbox_id, spec, &vm.workdir).await
    }

    async fn snapshot_pipe_state(
        &self,
        pipe_id: &str,
        cache_key: &str,
    ) -> Result<PipeCheckpoint, Error> {
        if pipe_id.trim().is_empty() {
            return Err(Error::Invalid("pipe_id must not be empty".to_string()));
        }
        if cache_key.trim().is_empty() {
            return Err(Error::Invalid("cache_key must not be empty".to_string()));
        }
        let full_cache_key = format!("screenpipe:{pipe_id}:{cache_key}");
        let sandbox_id = self.resolve_sandbox(pipe_id).await?;
        let checkpoint_id = self.state.engine.checkpoint_sandbox(&sandbox_id).await?;
        let ckpt = PipeCheckpoint::new(pipe_id, checkpoint_id.clone(), full_cache_key);
        ckpt.validate()?;
        self.track_checkpoint(&ckpt).await;
        tracing::debug!(
            "pipe-checkpointed {pipe_id} as {checkpoint_id} (cache_key {})",
            ckpt.cache_key
        );
        Ok(ckpt)
    }

    async fn fanout_pipe_variants_cow(
        &self,
        pipe_id: &str,
        ckpt: &PipeCheckpoint,
        variants: &[PipeRunSpec],
    ) -> Result<PipeSwarmReport, Error> {
        if pipe_id.trim().is_empty() {
            return Err(Error::Invalid("pipe_id must not be empty".to_string()));
        }
        ckpt.validate()?;
        if variants.is_empty() {
            return Err(Error::Invalid("fanout variants must not be empty".to_string()));
        }
        if variants.len() > MAX_FANOUT_WIDTH {
            return Err(Error::Invalid(format!(
                "fanout width {} exceeds max {MAX_FANOUT_WIDTH}",
                variants.len()
            )));
        }
        for v in variants {
            v.validate()?;
        }

        // Ensure the parent pipe exists; variants are registered on the
        // PARENT engine AND tracked in the parent domain map.
        let parent = self.require_vm(pipe_id).await?;
        if ckpt.pipe_id != pipe_id {
            return Err(Error::Invalid(format!(
                "checkpoint belongs to pipe {} but fanout targets {}",
                ckpt.pipe_id, pipe_id
            )));
        }

        let mut outcomes = Vec::with_capacity(variants.len());
        let mut first_err: Option<Error> = None;

        for (variant_idx, spec) in variants.iter().enumerate() {
            let variant_id = format!("{pipe_id}-fanout-{variant_idx}");
            let engine = self.state.engine.clone_for_parallel();
            let sandbox_id = engine
                .fork_registered_sandbox(
                    &ckpt.checkpoint_id,
                    &variant_id,
                    parent.vcpus,
                    parent.mem_mib,
                )
                .await;
            match sandbox_id {
                Ok(id) => {
                    // Register the forked variant on BOTH the parent engine
                    // registry and the parent domain tracker map.
                    self.state
                        .engine
                        .register_sandbox(&variant_id, id.clone())
                        .await;
                    let variant_vm = ScreenpipePipeVm {
                        pipe_id: variant_id.clone(),
                        sandbox_id: id.clone(),
                        base_template: parent.base_template.clone(),
                        workdir: parent.workdir.clone(),
                        vcpus: parent.vcpus,
                        mem_mib: parent.mem_mib,
                        sleeping: false,
                    };
                    self.track_vm(&variant_vm).await;

                    let outcome = Self::exec_pipe_in_sandbox(
                        &self.state.engine,
                        &id,
                        spec,
                        &variant_vm.workdir,
                    )
                    .await;
                    match outcome {
                        Ok(r) => outcomes.push(r),
                        Err(e) => {
                            if first_err.is_none() {
                                first_err = Some(e);
                            }
                        }
                    }
                }
                Err(e) => {
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
            }
        }

        let mut report = PipeSwarmReport {
            checkpoint_id: ckpt.checkpoint_id.clone(),
            outcomes,
            passed: 0,
            failed: 0,
        };
        report.retally();

        match first_err {
            Some(e) if report.outcomes.is_empty() => Err(e),
            _ => Ok(report),
        }
    }

    async fn sleep_between_triggers(&self, pipe_id: &str) -> Result<(), Error> {
        let sandbox_id = self.resolve_sandbox(pipe_id).await?;
        self.state.engine.sleep_sandbox(&sandbox_id).await?;
        self.set_sleeping(pipe_id, true).await;
        tracing::debug!("sleeping pipe {pipe_id} between triggers at $0/hr");
        Ok(())
    }

    async fn wake_for_trigger(&self, pipe_id: &str) -> Result<(), Error> {
        let sandbox_id = self.resolve_sandbox(pipe_id).await?;
        self.state.engine.wake_sandbox(&sandbox_id).await?;
        self.set_sleeping(pipe_id, false).await;
        tracing::debug!("waking pipe {pipe_id} for trigger");
        Ok(())
    }

    async fn destroy_pipe_vm(&self, pipe_id: &str) -> Result<(), Error> {
        self.state
            .engine
            .destroy_registered_sandbox(pipe_id)
            .await?;
        self.state.vms.write().await.remove(pipe_id);
        tracing::debug!("destroyed pipe {pipe_id}");
        Ok(())
    }

    async fn destroy_all(&self) -> Result<(), Error> {
        self.state.engine.destroy_all_sandboxes().await?;
        self.state.vms.write().await.clear();
        self.state.checkpoints.write().await.clear();
        Ok(())
    }
}

/// Default Screenpipe pipe workdir.
pub const DEFAULT_SCREENPIPE_WORKDIR: &str = "/workspace";