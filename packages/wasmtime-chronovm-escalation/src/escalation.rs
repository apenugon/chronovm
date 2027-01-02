//! Wasi-capability routing, escalation policy, and the Wasmtime bridge.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use crate::client::{build_env_and_cwd_command, DEFAULT_MEM_MIB, DEFAULT_VCPUS};
use crate::engine::ChronoVmEngine;
use crate::error::Error;

/// Which runtime a WASI Preview 2 step runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WasiRouteTarget {
    /// Run locally inside the Wasmtime WASI Preview 2 runtime.
    RunInWasmtimeWasi,
    /// Escalate into an isolated ChronoVM Linux 6.12 KVM microVM.
    EscalateToChronoVmKvm,
}

impl WasiRouteTarget {
    /// True when the target runs on a KVM microVM.
    #[must_use]
    pub const fn is_kvm(self) -> bool {
        matches!(self, Self::EscalateToChronoVmKvm)
    }

    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RunInWasmtimeWasi => "run_in_wasmtime_wasi",
            Self::EscalateToChronoVmKvm => "escalate_to_chronovm_kvm",
        }
    }
}

/// Why a step was escalated out of Wasmtime WASI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WasiEscalationReason {
    /// Full Linux syscalls beyond WASI Preview 2 are required.
    FullSyscallsRequired,
    /// A native C/Python/Rust toolchain must execute.
    NativeToolchainRequired,
    /// A nested `cargo`/`make`-style build must run.
    NestedBuildRequired,
    /// Headless Chromium (or other real browser) is required.
    BrowserAutomationRequired,
    /// Outbound network access beyond the WASI sockets policy.
    OutboundNetworkRequired,
    /// vCPU demand beyond the local Wasmtime budget.
    VcpuBudgetExceeded,
    /// Memory demand beyond the local Wasmtime budget.
    MemoryBudgetExceeded,
    /// Explicit policy override by the operator.
    ExplicitPolicyOverride,
}

impl WasiEscalationReason {
    /// Coerce into a static string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FullSyscallsRequired => "full_syscalls_required",
            Self::NativeToolchainRequired => "native_toolchain_required",
            Self::NestedBuildRequired => "nested_build_required",
            Self::BrowserAutomationRequired => "browser_automation_required",
            Self::OutboundNetworkRequired => "outbound_network_required",
            Self::VcpuBudgetExceeded => "vcpu_budget_exceeded",
            Self::MemoryBudgetExceeded => "memory_budget_exceeded",
            Self::ExplicitPolicyOverride => "explicit_policy_override",
        }
    }
}

/// Capability demands declared by a WASI Preview 2 execution step.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WasiCapabilityRequest {
    /// Step needs full Linux syscalls beyond WASI Preview 2.
    pub needs_full_syscalls: bool,
    /// Step needs a native C/Python/Rust toolchain.
    pub needs_native_toolchain: bool,
    /// Step needs outbound network access.
    pub needs_outbound_network: bool,
    /// Step drives headless Chromium.
    pub needs_browser: bool,
    /// vCPU count the step wants (local Wasmtime is single-threaded by default).
    pub requested_vcpus: u32,
    /// Memory (MiB) the step wants.
    pub requested_mem_mib: u32,
}

impl WasiCapabilityRequest {
    /// Build a minimal request that fits inside Wasmtime WASI Preview 2.
    #[must_use]
    pub fn wasm_only() -> Self {
        Self {
            needs_full_syscalls: false,
            needs_native_toolchain: false,
            needs_outbound_network: false,
            needs_browser: false,
            requested_vcpus: 1,
            requested_mem_mib: 512,
        }
    }

    /// True when any escalation-triggering demand is present, ignoring budgets.
    #[must_use]
    pub fn has_hard_demand(&self) -> bool {
        self.needs_full_syscalls
            || self.needs_native_toolchain
            || self.needs_outbound_network
            || self.needs_browser
    }
}

/// Deterministic policy for routing WASI steps between Wasmtime and ChronoVM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WasiEscalationPolicy {
    /// Escalate steps demanding full Linux syscalls.
    pub escalate_full_syscalls: bool,
    /// Escalate steps demanding a native C/Python/Rust toolchain.
    pub escalate_native_toolchain: bool,
    /// Escalate steps driving headless Chromium.
    pub escalate_browser: bool,
    /// Escalate steps demanding outbound network.
    pub escalate_outbound_network: bool,
    /// Hard ceiling on local vCPUs (0 disables the check).
    pub max_local_vcpus: u32,
    /// Hard ceiling on local memory in MiB (0 disables the check).
    pub max_local_mem_mib: u32,
    /// Always escalate, ignoring capability inspection.
    pub always_escalate: bool,
}

impl Default for WasiEscalationPolicy {
    /// Conservative default: escalate syscalls, toolchains, browsers, and
    /// network demands; keep 1 vCPU / 4 GiB local budgets.
    fn default() -> Self {
        Self {
            escalate_full_syscalls: true,
            escalate_native_toolchain: true,
            escalate_browser: true,
            escalate_outbound_network: true,
            max_local_vcpus: 2,
            max_local_mem_mib: 4096,
            always_escalate: false,
        }
    }
}

impl WasiEscalationPolicy {
    /// Policy that keeps every step inside Wasmtime WASI.
    #[must_use]
    pub const fn never_escalate() -> Self {
        Self {
            escalate_full_syscalls: false,
            escalate_native_toolchain: false,
            escalate_browser: false,
            escalate_outbound_network: false,
            max_local_vcpus: 0,
            max_local_mem_mib: 0,
            always_escalate: false,
        }
    }

    /// Policy that escalates every step to KVM.
    #[must_use]
    pub const fn always_escalate() -> Self {
        Self {
            escalate_full_syscalls: true,
            escalate_native_toolchain: true,
            escalate_browser: true,
            escalate_outbound_network: true,
            max_local_vcpus: 0,
            max_local_mem_mib: 0,
            always_escalate: true,
        }
    }

    /// Pure deterministic router: decide where a step runs, with exact reason.
    ///
    /// Priority (first match wins):
    /// 1. `always_escalate` override
    /// 2. native toolchain demand
    /// 3. headless browser demand
    /// 4. full Linux syscalls demand
    /// 5. outbound network demand
    /// 6. vCPU demand beyond `max_local_vcpus` (when nonzero)
    /// 7. memory demand beyond `max_local_mem_mib` (when nonzero)
    #[must_use]
    pub fn decide(&self, request: &WasiCapabilityRequest) -> WasiRouteDecision {
        if self.always_escalate {
            return WasiRouteDecision::escalate(WasiEscalationReason::ExplicitPolicyOverride, request);
        }
        if self.escalate_native_toolchain && request.needs_native_toolchain {
            return WasiRouteDecision::escalate(WasiEscalationReason::NativeToolchainRequired, request);
        }
        if self.escalate_browser && request.needs_browser {
            return WasiRouteDecision::escalate(WasiEscalationReason::BrowserAutomationRequired, request);
        }
        if self.escalate_full_syscalls && request.needs_full_syscalls {
            return WasiRouteDecision::escalate(WasiEscalationReason::FullSyscallsRequired, request);
        }
        if self.escalate_outbound_network && request.needs_outbound_network {
            return WasiRouteDecision::escalate(WasiEscalationReason::OutboundNetworkRequired, request);
        }
        if self.max_local_vcpus > 0 && request.requested_vcpus > self.max_local_vcpus {
            return WasiRouteDecision::escalate(WasiEscalationReason::VcpuBudgetExceeded, request);
        }
        if self.max_local_mem_mib > 0 && request.requested_mem_mib > self.max_local_mem_mib {
            return WasiRouteDecision::escalate(WasiEscalationReason::MemoryBudgetExceeded, request);
        }
        WasiRouteDecision::local(request)
    }
}

/// Clamp capability-declared resource demands into sane KVM sizing.
fn sizing_for(request: &WasiCapabilityRequest) -> (u32, u32) {
    let vcpus = request.requested_vcpus.max(1);
    let mem_mib = request.requested_mem_mib.max(512);
    (vcpus, mem_mib)
}

/// Outcome of routing a capability request through a policy.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WasiRouteDecision {
    /// Chosen route.
    pub target: WasiRouteTarget,
    /// Why the route was chosen (`None` when staying in Wasmtime WASI).
    pub reason: Option<WasiEscalationReason>,
    /// vCPUs to request when escalating.
    pub vcpus: u32,
    /// Memory (MiB) to request when escalating.
    pub mem_mib: u32,
}

impl WasiRouteDecision {
    fn escalate(reason: WasiEscalationReason, request: &WasiCapabilityRequest) -> Self {
        let (vcpus, mem_mib) = sizing_for(request);
        Self {
            target: WasiRouteTarget::EscalateToChronoVmKvm,
            reason: Some(reason),
            vcpus,
            mem_mib,
        }
    }

    fn local(request: &WasiCapabilityRequest) -> Self {
        let (vcpus, mem_mib) = sizing_for(request);
        Self {
            target: WasiRouteTarget::RunInWasmtimeWasi,
            reason: None,
            vcpus,
            mem_mib,
        }
    }

    /// True when the step should run on ChronoVM.
    #[must_use]
    pub fn should_escalate(&self) -> bool {
        self.target.is_kvm()
    }
}

/// A provisioned Wasmtime escalation session on ChronoVM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WasmtimeSession {
    /// Logical session name.
    pub session_id: String,
    /// Concrete ChronoVM sandbox id.
    pub sandbox_id: String,
    /// Template or checkpoint id the session was created from.
    pub template: String,
    /// Why the session was escalated.
    pub escalation_reason: WasiEscalationReason,
    /// Whether the session is currently asleep at `$0/hr`.
    pub sleeping: bool,
}

impl WasmtimeSession {
    /// True when the session is live and ready for exec or snapshot.
    #[must_use]
    pub fn is_ready(&self) -> bool {
        !self.sleeping
    }
}

/// Result of running one escalated step inside a session.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WasmtimeStepResult {
    /// Logical session name.
    pub session_id: String,
    /// Concrete sandbox id.
    pub sandbox_id: String,
    /// Why the session was escalated.
    pub escalation_reason: WasiEscalationReason,
    /// Process exit code.
    pub exit_code: i32,
    /// Clean stdout (sentinel stripped).
    pub stdout: String,
    /// Raw stderr.
    pub stderr: String,
}

impl WasmtimeStepResult {
    /// True when the step exited successfully.
    #[must_use]
    pub fn is_success(&self) -> bool {
        self.exit_code == 0
    }
}

/// Parameters for one escalated execution step.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WasmtimeStepRequest {
    /// Logical session name.
    pub session_id: String,
    /// Shell command to run.
    pub command: String,
    /// Optional working directory inside the microVM.
    pub cwd: Option<String>,
    /// Optional POSIX environment variables (`export KEY='value'`).
    pub env_vars: Vec<(String, String)>,
    /// Optional wall-clock timeout in seconds.
    pub timeout_secs: Option<u64>,
}

impl WasmtimeStepRequest {
    /// Build a minimal step request.
    #[must_use]
    pub fn new(session_id: impl Into<String>, command: impl Into<String>) -> Self {
        Self {
            session_id: session_id.into(),
            command: command.into(),
            cwd: None,
            env_vars: Vec::new(),
            timeout_secs: None,
        }
    }

    /// Attach a working directory.
    #[must_use]
    pub fn with_cwd(mut self, cwd: impl Into<String>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    /// Attach POSIX environment variables.
    #[must_use]
    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env_vars.push((key.into(), value.into()));
        self
    }

    /// Attach a wall-clock timeout.
    #[must_use]
    pub fn with_timeout(mut self, secs: u64) -> Self {
        self.timeout_secs = Some(secs);
        self
    }

    /// Validate step fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.session_id.trim().is_empty() {
            return Err(Error::Invalid("session_id must not be empty".to_string()));
        }
        if self.command.trim().is_empty() {
            return Err(Error::Invalid("command must not be empty".to_string()));
        }
        Ok(())
    }
}

/// Resource sizing for a KVM escalation session.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EscalationSizing {
    /// vCPU count.
    pub vcpus: u32,
    /// Memory (MiB).
    pub mem_mib: u32,
}

impl EscalationSizing {
    /// Derive sizing from a capability request (clamped to sane minimums).
    #[must_use]
    pub fn from_request(request: &WasiCapabilityRequest) -> Self {
        let (vcpus, mem_mib) = sizing_for(request);
        Self { vcpus, mem_mib }
    }

    /// Conservative default sizing (2 vCPUs, 2 GiB).
    #[must_use]
    pub fn standard() -> Self {
        Self::default()
    }

    /// Validate sizing fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.vcpus == 0 {
            return Err(Error::Invalid("vcpus must be > 0".to_string()));
        }
        if self.mem_mib == 0 {
            return Err(Error::Invalid("mem_mib must be > 0".to_string()));
        }
        Ok(())
    }
}

impl Default for EscalationSizing {
    /// Conservative default: 2 vCPUs, 2 GiB.
    fn default() -> Self {
        Self {
            vcpus: DEFAULT_VCPUS,
            mem_mib: DEFAULT_MEM_MIB,
        }
    }
}

/// Parameters for provisioning one escalation session.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProvisionRequest {
    /// Logical session name.
    pub session_id: String,
    /// Sandbox template id.
    pub template: String,
    /// Resource sizing for the microVM.
    pub sizing: EscalationSizing,
    /// Why the session is being escalated.
    pub escalation_reason: WasiEscalationReason,
}

impl ProvisionRequest {
    /// Build a provisioning request with default template and sizing.
    #[must_use]
    pub fn new(
        session_id: impl Into<String>,
        escalation_reason: WasiEscalationReason,
    ) -> Self {
        Self {
            session_id: session_id.into(),
            template: crate::client::DEFAULT_TEMPLATE.to_string(),
            sizing: EscalationSizing::default(),
            escalation_reason,
        }
    }

    /// Validate provisioning fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.session_id.trim().is_empty() {
            return Err(Error::Invalid("session_id must not be empty".to_string()));
        }
        if self.template.trim().is_empty() {
            return Err(Error::Invalid("template must not be empty".to_string()));
        }
        self.sizing.validate()
    }
}

/// Parameters for forking N parallel sessions from a checkpoint.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ForkRequest {
    /// Merkle CoW checkpoint id.
    pub ckpt_id: String,
    /// Logical names for the forked sessions.
    pub session_ids: Vec<String>,
    /// Per-session resource sizing.
    pub sizing: EscalationSizing,
}

impl ForkRequest {
    /// Validate fork fields.
    ///
    /// # Errors
    /// Returns [`Error::Invalid`] on bad fields.
    pub fn validate(&self) -> Result<(), Error> {
        if self.ckpt_id.trim().is_empty() {
            return Err(Error::Invalid("checkpoint id must not be empty".to_string()));
        }
        if self.session_ids.is_empty() {
            return Err(Error::Invalid("session_ids must not be empty".to_string()));
        }
        for id in &self.session_ids {
            if id.trim().is_empty() {
                return Err(Error::Invalid("session ids must not be empty".to_string()));
            }
        }
        self.sizing.validate()
    }
}

/// The Wasmtime WASI-to-KVM escalation bridge.
#[async_trait]
pub trait WasmtimeBridge: Send + Sync {
    /// Provision an isolated KVM microVM escalation session.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn provision_session(&self, req: &ProvisionRequest) -> Result<WasmtimeSession, Error>;

    /// Run one escalated step with POSIX `export` env handling and cwd support.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn run_step(&self, req: &WasmtimeStepRequest) -> Result<WasmtimeStepResult, Error>;

    /// Sync a WASI preopen file into the session's microVM (base64 transport).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn sync_preopen_file(
        &self,
        session_id: &str,
        guest_path: &str,
        bytes: &[u8],
    ) -> Result<(), Error>;

    /// Read a preopen file back out of the session's microVM (base64 transport).
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn read_preopen_file(&self, session_id: &str, guest_path: &str) -> Result<Vec<u8>, Error>;

    /// Snapshot the session (Merkle CoW) and return the checkpoint id.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn snapshot_session(&self, session_id: &str) -> Result<String, Error>;

    /// Fork N parallel sessions from a checkpoint using isolated engine clones.
    ///
    /// # Errors
    /// Propagates provider errors when no fork succeeds.
    async fn fork_parallel_sessions(&self, req: &ForkRequest) -> Result<Vec<WasmtimeSession>, Error>;

    /// Park an idle session at `$0/hr`.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn sleep_session(&self, session_id: &str) -> Result<(), Error>;

    /// Wake a sleeping session.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn wake_session(&self, session_id: &str) -> Result<(), Error>;

    /// Destroy a session idempotently.
    ///
    /// # Errors
    /// Propagates provider errors.
    async fn destroy_session(&self, session_id: &str) -> Result<(), Error>;

    /// Destroy all tracked sessions; returns the first error, if any.
    ///
    /// # Errors
    /// Returns the first destroy error encountered.
    async fn destroy_all(&self) -> Result<(), Error>;
}

/// Shared, `Arc`-able state for [`ChronoVmWasmtimeBridge`].
#[derive(Debug)]
struct BridgeState {
    engine: ChronoVmEngine,
    sessions: RwLock<HashMap<String, WasmtimeSession>>,
}

/// Concrete Wasmtime WASI-to-KVM escalation bridge backed by ChronoVM.
#[derive(Debug, Clone)]
pub struct ChronoVmWasmtimeBridge {
    state: Arc<BridgeState>,
}

impl ChronoVmWasmtimeBridge {
    /// Build from engine.
    #[must_use]
    pub fn new(engine: ChronoVmEngine) -> Self {
        Self {
            state: Arc::new(BridgeState {
                engine,
                sessions: RwLock::new(HashMap::new()),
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

    /// Track a session with a given state.
    async fn track_session(&self, session: &WasmtimeSession) {
        self.state
            .sessions
            .write()
            .await
            .insert(session.session_id.clone(), session.clone());
    }

    /// Retrieve a tracked session.
    #[must_use]
    pub async fn get_session(&self, session_id: &str) -> Option<WasmtimeSession> {
        self.state.sessions.read().await.get(session_id).cloned()
    }

    /// Number of tracked sessions.
    #[must_use]
    pub async fn tracked_session_count(&self) -> usize {
        self.state.sessions.read().await.len()
    }

    /// Mutate a tracked session's sleeping flag.
    async fn set_sleeping(&self, session_id: &str, sleeping: bool) {
        if let Some(sess) = self.state.sessions.write().await.get_mut(session_id) {
            sess.sleeping = sleeping;
        }
    }
}

#[async_trait]
impl WasmtimeBridge for ChronoVmWasmtimeBridge {
    async fn provision_session(&self, req: &ProvisionRequest) -> Result<WasmtimeSession, Error> {
        req.validate()?;
        let template = self.state.engine.config().template.clone();
        let sandbox_id = self
            .state
            .engine
            .create_registered_sandbox(
                &req.session_id,
                &template,
                req.sizing.vcpus,
                req.sizing.mem_mib,
            )
            .await?;
        let session = WasmtimeSession {
            session_id: req.session_id.clone(),
            sandbox_id,
            template: template.clone(),
            escalation_reason: req.escalation_reason,
            sleeping: false,
        };
        self.track_session(&session).await;
        tracing::info!(
            "provisioned Wasmtime escalation session {} on {} (reason: {})",
            session.session_id,
            session.sandbox_id,
            session.escalation_reason.as_str()
        );
        Ok(session)
    }

    async fn run_step(&self, req: &WasmtimeStepRequest) -> Result<WasmtimeStepResult, Error> {
        req.validate()?;
        let session = self
            .get_session(&req.session_id)
            .await
            .ok_or_else(|| Error::State(format!("unknown session {}", req.session_id)))?;

        let env_pairs: Vec<(&str, &str)> = req
            .env_vars
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let prepared = build_env_and_cwd_command(&req.command, req.cwd.as_deref(), &env_pairs);
        let out = self
            .state
            .engine
            .exec_in(
                &session.sandbox_id,
                &prepared,
                None,
                req.timeout_secs,
            )
            .await?;

        Ok(WasmtimeStepResult {
            session_id: req.session_id.clone(),
            sandbox_id: session.sandbox_id,
            escalation_reason: session.escalation_reason,
            exit_code: out.exit_code,
            stdout: out.stdout,
            stderr: out.stderr,
        })
    }

    async fn sync_preopen_file(
        &self,
        session_id: &str,
        guest_path: &str,
        bytes: &[u8],
    ) -> Result<(), Error> {
        if session_id.trim().is_empty() {
            return Err(Error::Invalid("session_id must not be empty".to_string()));
        }
        if guest_path.trim().is_empty() {
            return Err(Error::Invalid("guest_path must not be empty".to_string()));
        }
        let sandbox_id = self.state.engine.resolve_sandbox_id(session_id).await;
        self.state
            .engine
            .write_file_bytes(&sandbox_id, guest_path, bytes, None)
            .await
    }

    async fn read_preopen_file(&self, session_id: &str, guest_path: &str) -> Result<Vec<u8>, Error> {
        if session_id.trim().is_empty() {
            return Err(Error::Invalid("session_id must not be empty".to_string()));
        }
        if guest_path.trim().is_empty() {
            return Err(Error::Invalid("guest_path must not be empty".to_string()));
        }
        let sandbox_id = self.state.engine.resolve_sandbox_id(session_id).await;
        self.state.engine.read_file_bytes(&sandbox_id, guest_path, None).await
    }

    async fn snapshot_session(&self, session_id: &str) -> Result<String, Error> {
        let sandbox_id = self.state.engine.resolve_sandbox_id(session_id).await;
        let ckpt_id = self.state.engine.checkpoint_sandbox(&sandbox_id).await?;
        tracing::debug!("snapshotted session {session_id} as {ckpt_id}");
        Ok(ckpt_id)
    }

    async fn fork_parallel_sessions(&self, req: &ForkRequest) -> Result<Vec<WasmtimeSession>, Error> {
        req.validate()?;
        let template = self.state.engine.config().template.clone();
        let mut results = Vec::with_capacity(req.session_ids.len());
        let mut first_err: Option<Error> = None;

        for session_id in &req.session_ids {
            let engine = self.state.engine.clone_for_parallel();
            let sandbox_id = engine
                .fork_registered_sandbox(&req.ckpt_id, session_id, req.sizing.vcpus, req.sizing.mem_mib)
                .await;
            match sandbox_id {
                Ok(id) => {
                    self.state
                        .engine
                        .register_sandbox(session_id, id.clone())
                        .await;
                    let session = WasmtimeSession {
                        session_id: session_id.clone(),
                        sandbox_id: id,
                        template: template.clone(),
                        escalation_reason: WasiEscalationReason::ExplicitPolicyOverride,
                        sleeping: false,
                    };
                    self.track_session(&session).await;
                    results.push(session);
                }
                Err(e) => {
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
            }
        }

        match first_err {
            Some(e) if results.is_empty() => Err(e),
            _ => Ok(results),
        }
    }

    async fn sleep_session(&self, session_id: &str) -> Result<(), Error> {
        let sandbox_id = self.state.engine.resolve_sandbox_id(session_id).await;
        self.state.engine.sleep_sandbox(&sandbox_id).await?;
        self.set_sleeping(session_id, true).await;
        tracing::debug!("slept session {session_id} at $0/hr");
        Ok(())
    }

    async fn wake_session(&self, session_id: &str) -> Result<(), Error> {
        let sandbox_id = self.state.engine.resolve_sandbox_id(session_id).await;
        self.state.engine.wake_sandbox(&sandbox_id).await?;
        self.set_sleeping(session_id, false).await;
        tracing::debug!("woke session {session_id}");
        Ok(())
    }

    async fn destroy_session(&self, session_id: &str) -> Result<(), Error> {
        self.state
            .engine
            .destroy_registered_sandbox(session_id)
            .await?;
        self.state.sessions.write().await.remove(session_id);
        tracing::debug!("destroyed session {session_id}");
        Ok(())
    }

    async fn destroy_all(&self) -> Result<(), Error> {
        self.state.engine.destroy_all_sandboxes().await?;
        self.state.sessions.write().await.clear();
        Ok(())
    }
}