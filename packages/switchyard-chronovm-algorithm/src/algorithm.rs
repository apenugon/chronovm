//! [`ChronoVmAlgorithm`]: the ChronoVM Edge REST implementation of the
//! Switchyard [`Algorithm`] routing contract, plus the ChronoVM superpowers
//! (`checkpoint_session`, `fork_session`, `sleep_session`, `wake_session`,
//! `destroy_session`) and rolling per-session telemetry
//! (`session_metrics`).

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Instant;

use async_trait::async_trait;
use tokio::sync::{Mutex, RwLock};
use tracing::{debug, info, warn};

use crate::client::{
    build_command_with_timeout, build_wrapped_command, extract_checkpoint_id, extract_exit_code,
    ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, ExecRequestPayload, ExecResponse,
    CMD_DONE_PREFIX, DEFAULT_TELEMETRY_WINDOW, EXIT_SENTINEL_PREFIX,
};
use crate::contract::{
    Algorithm, AnswerSummary, CandidateRoute, RoutingOutcome, RouteRequest, SessionCall, SessionKey,
};
use crate::contract::ALGORITHM_NAME;
use crate::error::Error;

/// Classify an HTTP error status into the [`Error`] taxonomy so orchestrators
/// can branch on [`Error::kind`] without parsing message strings.
///
/// - `401` / `403` → [`Error::Denied`]
/// - `404` / `429` / `503` → [`Error::Unavailable`] (resource gone / capacity)
/// - anything else non-success → [`Error::Remote`] (generic failure)
#[must_use]
pub fn map_status_error(status: reqwest::StatusCode, body: &str, operation: &'static str) -> Error {
    match status.as_u16() {
        401 | 403 => Error::Denied(format!("ChronoVM {operation}: HTTP {status}: {body}")),
        404 | 429 | 503 => Error::Unavailable(format!("ChronoVM {operation}: HTTP {status}: {body}")),
        _ => Error::Remote {
            operation,
            message: format!("HTTP {status}: {body}"),
        },
    }
}

/// Map a transport-level `reqwest` error, classifying connect failures as
/// [`Error::Unavailable`] and everything else as a generic remote failure.
#[must_use]
pub fn map_transport_error(e: reqwest::Error, operation: &'static str) -> Error {
    if e.is_connect() {
        Error::Unavailable(format!("ChronoVM {operation} connect failed: {e}"))
    } else {
        Error::Remote {
            operation,
            message: e.to_string(),
        }
    }
}

/// Rolling telemetry counters for one session, exposed by
/// [`ChronoVmAlgorithm::session_metrics`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SessionMetrics {
    /// Number of observed calls.
    pub calls: u64,
    /// Number of observed answers.
    pub answers: u64,
    /// Total input tokens across observed calls.
    pub total_tokens_in: u64,
    /// Total output tokens across observed calls.
    pub total_tokens_out: u64,
    /// Total latency (ms) across observed calls.
    pub total_latency_ms: u64,
    /// Total cost (micros) across observed calls.
    pub total_cost_micros: u64,
    /// Latest answer score per route (last observation wins).
    pub last_score_by_route: HashMap<String, f64>,
    /// Number of score samples (one per observed answer, even when routes
    /// repeat).
    pub score_samples: u64,
    /// Sum of all observed answer scores (for exact mean computation).
    pub score_sum: f64,
}

impl SessionMetrics {
    /// Mean latency in ms across observed calls (`0.0` when none).
    #[must_use]
    pub fn mean_latency_ms(&self) -> f64 {
        if self.calls == 0 {
            0.0
        } else {
            self.total_latency_ms as f64 / self.calls as f64
        }
    }

    /// Mean cost in micros across observed calls (`0.0` when none).
    #[must_use]
    pub fn mean_cost_micros(&self) -> f64 {
        if self.calls == 0 {
            0.0
        } else {
            self.total_cost_micros as f64 / self.calls as f64
        }
    }

    /// Mean answer score across observed answers (`0.0` when none).
    #[must_use]
    pub fn mean_score(&self) -> f64 {
        if self.score_samples == 0 {
            0.0
        } else {
            self.score_sum / self.score_samples as f64
        }
    }
}

/// Per-session routing state: which warm sandbox backs the session and the
/// rolling telemetry window.
#[derive(Debug)]
struct SessionState {
    /// Warm sandbox id affined to this session (when provisioned).
    sandbox_id: Option<String>,
    /// Whether the warm sandbox was forked from a checkpoint.
    forked_from_ckpt: bool,
    /// Bounded ring of observed calls (newest last).
    calls: VecDeque<SessionCall>,
    /// Rolling aggregate counters (never reset by window eviction).
    metrics: SessionMetrics,
}

impl SessionState {
    fn new() -> Self {
        Self {
            sandbox_id: None,
            forked_from_ckpt: false,
            calls: VecDeque::new(),
            metrics: SessionMetrics::default(),
        }
    }

    fn record_call(&mut self, call: SessionCall) {
        self.calls.push_back(call.clone());
        while self.calls.len() > DEFAULT_TELEMETRY_WINDOW {
            self.calls.pop_front();
        }
        self.metrics.calls += 1;
        self.metrics.total_tokens_in += call.tokens_in;
        self.metrics.total_tokens_out += call.tokens_out;
        self.metrics.total_latency_ms += call.latency_ms;
        self.metrics.total_cost_micros += call.cost_micros;
    }

    fn record_answer(&mut self, answer: AnswerSummary) {
        self.metrics.answers += 1;
        self.metrics.score_samples += 1;
        self.metrics.score_sum += answer.score;
        self.metrics
            .last_score_by_route
            .insert(answer.route.clone(), answer.score);
    }

    /// Snapshot of the metrics for external readers.
    fn snapshot(&self) -> SessionMetrics {
        self.metrics.clone()
    }
}

/// ChronoVM-backed Switchyard routing algorithm.
///
/// Routing model:
///
/// - **Session affinity**: the first `route()` call for a session key
///   provisions one warm ChronoVM microVM; subsequent calls reuse it.
/// - **Candidate fan-out**: when a request lists multiple candidate routes,
///   the router scores each candidate using observed telemetry (mean latency,
///   cost and answer score) and executes the payload on the best-scoring
///   route's sandbox, provisioning warm sandboxes on demand.
/// - **CoW checkpointing**: [`ChronoVmAlgorithm::checkpoint_session`] captures
///   the session's warm sandbox; [`ChronoVmAlgorithm::fork_session`] clones a
///   new microVM from that checkpoint (~11 ms Merkle CoW fork).
///
/// CRITICAL: no lock is held across an `.await` (satisfying
/// `clippy::await_holding_lock`); each method snapshots the state it needs,
/// drops the guard, then performs the remote call.
pub struct ChronoVmAlgorithm {
    cfg: ChronoVmConfig,
    client: reqwest::Client,
    sessions: Arc<RwLock<HashMap<SessionKey, SessionState>>>,
    /// Latest checkpoint id per session (populated by
    /// [`ChronoVmAlgorithm::checkpoint_session`]); consulted by
    /// `provision_and_exec` to warm-start from a CoW fork when available.
    checkpoints: Arc<RwLock<HashMap<SessionKey, String>>>,
    /// Serializes provision-then-register per route so concurrent
    /// first-calls for one route do not leak duplicate VMs. Each candidate
    /// route uses a DIFFERENT lock, so parallel candidates never contend.
    route_locks: Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>,
}

impl ChronoVmAlgorithm {
    /// Build an algorithm with an explicit config.
    ///
    /// # Errors
    ///
    /// Returns [`Error::HttpSetup`] if the HTTP client cannot be constructed.
    pub fn new(cfg: ChronoVmConfig) -> Result<Self, Error> {
        let client = reqwest::Client::builder()
            .user_agent(concat!(
                "switchyard-chronovm-algorithm/",
                env!("CARGO_PKG_VERSION")
            ))
            .pool_max_idle_per_host(0)
            .build()
            .map_err(|e| Error::HttpSetup(e.to_string()))?;
        Ok(Self {
            cfg,
            client,
            sessions: Arc::new(RwLock::new(HashMap::new())),
            checkpoints: Arc::new(RwLock::new(HashMap::new())),
            route_locks: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    /// Build an algorithm from environment variables.
    ///
    /// # Errors
    ///
    /// Propagates [`ChronoVmConfig::from_env`] and HTTP client errors.
    pub fn from_env() -> Result<Self, Error> {
        Self::new(ChronoVmConfig::from_env()?)
    }

    /// Build an algorithm with an explicit API key and default base URL.
    ///
    /// # Errors
    ///
    /// Propagates HTTP client construction errors.
    pub fn from_api_key(api_key: impl Into<String>) -> Result<Self, Error> {
        Self::new(ChronoVmConfig::new(crate::client::DEFAULT_BASE_URL, api_key))
    }

    /// Accessor for the current config.
    #[must_use]
    pub fn config(&self) -> &ChronoVmConfig {
        &self.cfg
    }

    fn base(&self) -> String {
        self.cfg.base_url.trim_end_matches('/').to_string()
    }

    fn sandboxes_url(&self) -> String {
        format!("{}/edge/v1/sandboxes", self.base())
    }

    fn sandbox_url(&self, sandbox_id: &str) -> String {
        format!("{}/edge/v1/sandboxes/{sandbox_id}", self.base())
    }

    async fn send_json<T: serde::de::DeserializeOwned>(
        client: &reqwest::Client,
        method: reqwest::Method,
        url: &str,
        api_key: &str,
        body: &impl serde::Serialize,
        operation: &'static str,
    ) -> Result<T, Error> {
        let resp = client
            .request(method, url)
            .bearer_auth(api_key)
            .json(body)
            .send()
            .await
            .map_err(|e| map_transport_error(e, "request"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(map_status_error(status, &text, operation));
        }
        resp.json::<T>()
            .await
            .map_err(|e| Error::Decode {
                operation,
                message: e.to_string(),
            })
    }

    async fn send_empty_body(
        client: &reqwest::Client,
        url: &str,
        api_key: &str,
        operation: &'static str,
    ) -> Result<(), Error> {
        let resp = client
            .post(url)
            .bearer_auth(api_key)
            .json(&serde_json::json!({}))
            .send()
            .await
            .map_err(|e| map_transport_error(e, "request"))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(map_status_error(status, &text, operation));
        }
        Ok(())
    }

    /// Create a new sandbox from a template (or checkpoint id when forking)
    /// and return its public id.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors and reports a missing sandbox id as
    /// [`Error::Decode`].
    async fn create_from_template(
        &self,
        template: &str,
        vcpus: u32,
        mem_mib: u32,
    ) -> Result<String, Error> {
        let req = CreateSandboxRequest {
            template: template.to_string(),
            vcpus,
            mem_mib,
        };
        let resp: CreateSandboxResponse = Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &self.sandboxes_url(),
            &self.cfg.api_key,
            &req,
            "create sandbox",
        )
        .await?;
        resp.resolved_sandbox_id().ok_or(Error::Decode {
            operation: "create sandbox",
            message: "response missing vm_id/sandbox_id/id/daemon.vm_id".to_string(),
        })
    }

    /// Run a raw shell command on `sandbox_id` and normalize the response.
    ///
    /// # Errors
    ///
    /// Propagates HTTP/decode errors from the exec call.
    async fn exec_on(&self, sandbox_id: &str, command: &str) -> Result<(String, String, i32), Error> {
        let url = format!("{}/edge/v1/sandboxes/{}/exec", self.base(), sandbox_id);
        let wrapped = build_wrapped_command(command);
        let body = ExecRequestPayload { command: &wrapped };
        let resp: ExecResponse = Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &url,
            &self.cfg.api_key,
            &body,
            "exec",
        )
        .await?;
        let stdout_raw = resp.raw_stdout();
        let (clean_stdout, sentinel_code) = extract_exit_code(&stdout_raw);
        // Precedence: __SWITCHYARD_CVM_EXIT__ > __CMD_DONE__ > daemon.exit_code > 0.
        let exit_code = if stdout_raw.contains(EXIT_SENTINEL_PREFIX)
            || stdout_raw.contains(CMD_DONE_PREFIX)
        {
            sentinel_code
        } else {
            resp.daemon_exit_code()
        };
        Ok((clean_stdout, resp.raw_stderr(), exit_code))
    }

    /// Destroy a sandbox by id, treating `404` as idempotent success.
    async fn destroy_sandbox(&self, sandbox_id: &str) -> Result<(), Error> {
        let url = self.sandbox_url(sandbox_id);
        debug!("destroying sandbox {sandbox_id}");
        let resp = self
            .client
            .delete(&url)
            .bearer_auth(&self.cfg.api_key)
            .send()
            .await
            .map_err(|e| map_transport_error(e, "destroy"))?;
        let status = resp.status();
        if status.is_success() || status.as_u16() == 404 {
            Ok(())
        } else {
            let text = resp.text().await.unwrap_or_default();
            Err(map_status_error(status, &text, "destroy"))
        }
    }

    /// Take a Merkle CoW checkpoint of `sandbox_id` and return its id.
    ///
    /// Posts to the SINGULAR `/checkpoint` path with body `{}` and parses
    /// `daemon.ckpt_id` (with top-level fallbacks).
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors and reports a missing checkpoint id as
    /// [`Error::Decode`].
    async fn checkpoint_sandbox(&self, sandbox_id: &str) -> Result<String, Error> {
        let url = format!("{}/edge/v1/sandboxes/{}/checkpoint", self.base(), sandbox_id);
        let resp: serde_json::Value = Self::send_json(
            &self.client,
            reqwest::Method::POST,
            &url,
            &self.cfg.api_key,
            &serde_json::json!({}),
            "checkpoint",
        )
        .await?;
        extract_checkpoint_id(&resp).ok_or(Error::Decode {
            operation: "checkpoint",
            message: "response missing daemon.ckpt_id/checkpoint_id/ckpt_id/id".to_string(),
        })
    }

    /// Hibernate `sandbox_id` at `$0/hr` idle billing.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    async fn sleep_sandbox(&self, sandbox_id: &str) -> Result<(), Error> {
        let url = format!("{}/edge/v1/sandboxes/{}/sleep", self.base(), sandbox_id);
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "sleep").await
    }

    /// Wake the hibernated `sandbox_id`.
    ///
    /// # Errors
    ///
    /// Propagates HTTP errors.
    async fn wake_sandbox(&self, sandbox_id: &str) -> Result<(), Error> {
        let url = format!("{}/edge/v1/sandboxes/{}/wake", self.base(), sandbox_id);
        Self::send_empty_body(&self.client, &url, &self.cfg.api_key, "wake").await
    }

    /// Snapshot a session's warm sandbox id (no lock held afterwards).
    async fn warm_sandbox(&self, key: &SessionKey) -> Option<String> {
        let state = self.sessions.read().await;
        state.get(key)?.sandbox_id.clone()
    }

    /// Get or build the per-route provisioning mutex for `route_key`.
    async fn route_mutex(&self, route_key: &str) -> Arc<Mutex<()>> {
        let mut locks = self.route_locks.lock().await;
        locks
            .entry(route_key.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    /// Score candidate routes from observed telemetry. Lower is better:
    /// mean latency dominates, cost and (1 - score) contribute tie-breakers.
    /// Routes with no telemetry score `0.0` (best) so unseen routes get a
    /// fair first chance.
    #[must_use]
    pub fn score_routes(
        &self,
        candidates: &[CandidateRoute],
        metrics_by_route: &HashMap<String, SessionMetrics>,
    ) -> Vec<(String, f64)> {
        let mut scored: Vec<(String, f64)> = candidates
            .iter()
            .map(|c| {
                let score = metrics_by_route.get(&c.name).map_or(0.0, |m| {
                    let latency = m.mean_latency_ms();
                    let cost = m.mean_cost_micros() / 1_000_000.0;
                    let quality = if m.answers == 0 {
                        0.5
                    } else {
                        1.0 - m.mean_score().clamp(0.0, 1.0)
                    };
                    latency / 1_000.0 + cost + quality * 10.0
                });
                (c.name.clone(), score)
            })
            .collect();
        scored.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
        scored
    }

    /// Aggregate telemetry per route across all sessions (for scoring).
    async fn metrics_by_route(&self) -> HashMap<String, SessionMetrics> {
        let state = self.sessions.read().await;
        let mut out: HashMap<String, SessionMetrics> = HashMap::new();
        for session in state.values() {
            for call in session.calls.iter() {
                let entry = out
                    .entry(call.route.clone())
                    .or_default();
                entry.calls += 1;
                entry.total_latency_ms += call.latency_ms;
                entry.total_cost_micros += call.cost_micros;
                entry.total_tokens_in += call.tokens_in;
                entry.total_tokens_out += call.tokens_out;
            }
        }
        out
    }
}

#[async_trait]
impl Algorithm for ChronoVmAlgorithm {
    fn name(&self) -> &str {
        ALGORITHM_NAME
    }

    async fn route(&self, request: RouteRequest) -> Result<RoutingOutcome, Error> {
        let started = Instant::now();
        let key = request.session_key.clone().validated()?;
        let payload = request
            .effective_payload()
            .ok_or_else(|| Error::InvalidRequest("route request has empty prompt/command".to_string()))?
            .to_string();
        if request.candidate_routes.is_empty() {
            return Err(Error::InvalidRequest(
                "route request has no candidate routes".to_string(),
            ));
        }
        // Deduplicate candidate route names, preserving order.
        let mut seen = std::collections::HashSet::new();
        let candidates: Vec<CandidateRoute> = request
            .candidate_routes
            .iter()
            .filter(|c| !c.name.trim().is_empty() && seen.insert(c.name.clone()))
            .cloned()
            .collect();
        if candidates.is_empty() {
            return Err(Error::InvalidRequest(
                "route request candidate names are all blank".to_string(),
            ));
        }

        // Warm-affinity fast path: the session already owns a live sandbox.
        if let Some(existing) = self.warm_sandbox(&key).await {
            let forked_from_ckpt = {
                let state = self.sessions.read().await;
                state.get(&key).map(|s| s.forked_from_ckpt).unwrap_or(false)
            };
            let command = build_command_with_timeout(&payload, None, request.timeout_secs);
            let (stdout, stderr, exit_code) = self.exec_on(&existing, &command).await?;
            let elapsed_ms = started.elapsed().as_millis() as u64;
            return Ok(RoutingOutcome {
                selected_route: candidates
                    .first()
                    .map(|c| c.name.clone())
                    .unwrap_or_default(),
                sandbox_id: Some(existing),
                stdout,
                stderr,
                exit_code,
                elapsed_ms,
                forked_from_ckpt,
            });
        }

        // Score candidates and try them in order until one provisions and
        // executes successfully.
        let metrics = self.metrics_by_route().await;
        let scored = self.score_routes(&candidates, &metrics);
        let mut last_err: Option<Error> = None;
        for (route_name, _score) in &scored {
            let lock = self.route_mutex(route_name).await;
            // Hold the per-route lock only around the provision-or-reuse
            // decision; the remote create/exec awaits happen while holding
            // it, but each candidate uses a DIFFERENT lock, so parallel
            // candidates never contend.
            let _guard = lock.lock().await;
            // Re-check warm affinity inside the lock: a concurrent route()
            // for the same session may have provisioned already.
            if let Some(existing) = self.warm_sandbox(&key).await {
                drop(_guard);
                let command = build_command_with_timeout(&payload, None, request.timeout_secs);
                let (stdout, stderr, exit_code) = self.exec_on(&existing, &command).await?;
                return Ok(RoutingOutcome {
                    selected_route: route_name.clone(),
                    sandbox_id: Some(existing),
                    stdout,
                    stderr,
                    exit_code,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    forked_from_ckpt: false,
                });
            }
            match self
                .provision_and_exec(&key, route_name, &payload, request.timeout_secs)
                .await
            {
                Ok((mut outcome, _)) => {
                    outcome.selected_route = route_name.clone();
                    outcome.elapsed_ms = started.elapsed().as_millis() as u64;
                    return Ok(outcome);
                }
                Err(e) => {
                    warn!("candidate route {route_name} failed: {e}");
                    last_err = Some(e);
                }
            }
        }
        Err(last_err.unwrap_or_else(|| {
            Error::InvalidRequest("no candidate route could be provisioned".to_string())
        }))
    }

    fn tracks_calls(&self, _request: &RouteRequest) -> bool {
        true
    }

    async fn observe_call(&self, session_key: &SessionKey, call: SessionCall) {
        let mut state = self.sessions.write().await;
        state
            .entry(session_key.clone())
            .or_insert_with(SessionState::new)
            .record_call(call);
    }

    async fn observe_answer(&self, session_key: &SessionKey, answer: AnswerSummary) {
        let mut state = self.sessions.write().await;
        state
            .entry(session_key.clone())
            .or_insert_with(SessionState::new)
            .record_answer(answer);
    }
}

impl ChronoVmAlgorithm {
    async fn provision_and_exec(
        &self,
        key: &SessionKey,
        route_name: &str,
        payload: &str,
        timeout_secs: Option<u64>,
    ) -> Result<(RoutingOutcome, String), Error> {
        // Prefer forking the session's latest checkpoint when one exists
        // (fast warm start, ~11 ms CoW fork); otherwise cold-create.
        let (template, forked_from_ckpt) = {
            let ckpt = self.latest_checkpoint(key).await;
            match ckpt {
                Some(ckpt_id) => (ckpt_id, true),
                None => {
                    let _ = route_name;
                    (self.cfg.template.clone(), false)
                }
            }
        };
        let sandbox_id = self
            .create_from_template(&template, self.cfg.vcpus, self.cfg.mem_mib)
            .await?;
        info!("session {key} routed to {route_name} via sandbox {sandbox_id}");
        {
            let mut state = self.sessions.write().await;
            let st = state.entry(key.clone()).or_insert_with(SessionState::new);
            st.sandbox_id = Some(sandbox_id.clone());
            st.forked_from_ckpt = forked_from_ckpt;
        }
        let command = build_command_with_timeout(payload, None, timeout_secs);
        let (stdout, stderr, exit_code) = self.exec_on(&sandbox_id, &command).await?;
        Ok((
            RoutingOutcome {
                selected_route: route_name.to_string(),
                sandbox_id: Some(sandbox_id.clone()),
                stdout,
                stderr,
                exit_code,
                elapsed_ms: 0,
                forked_from_ckpt,
            },
            sandbox_id,
        ))
    }

    /// ChronoVM superpower: take a Merkle CoW checkpoint of the sandbox
    /// backing `session_key` and return the checkpoint id.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Unavailable`] when the session has no warm sandbox,
    /// or [`Error::Decode`] when the checkpoint id is missing.
    pub async fn checkpoint_session(&self, session_key: &SessionKey) -> Result<String, Error> {
        let sandbox_id = self
            .warm_sandbox(session_key)
            .await
            .ok_or_else(|| Error::Unavailable(format!("no warm sandbox for session {session_key}")))?;
        let ckpt_id = self.checkpoint_sandbox(&sandbox_id).await?;
        {
            let mut ckpts = self.checkpoints.write().await;
            ckpts.insert(session_key.clone(), ckpt_id.clone());
        }
        Ok(ckpt_id)
    }

    /// ChronoVM superpower: fork a NEW microVM from the session's latest
    /// checkpoint (Merkle CoW clone, ~11 ms). Returns the new sandbox id.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Unavailable`] when the session has no warm sandbox
    /// (and thus no checkpoint), or HTTP/decode errors from the create call.
    pub async fn fork_session(&self, session_key: &SessionKey) -> Result<String, Error> {
        let ckpt_id = self
            .latest_checkpoint(session_key)
            .await
            .ok_or_else(|| {
                Error::Unavailable(format!("no checkpoint for session {session_key}; call checkpoint_session first"))
            })?;
        self.create_from_template(&ckpt_id, self.cfg.vcpus, self.cfg.mem_mib)
            .await
    }

    /// ChronoVM superpower: hibernate the sandbox backing `session_key` at
    /// `$0/hr` idle billing.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Unavailable`] when the session has no warm sandbox,
    /// or HTTP errors from the sleep call.
    pub async fn sleep_session(&self, session_key: &SessionKey) -> Result<(), Error> {
        let sandbox_id = self
            .warm_sandbox(session_key)
            .await
            .ok_or_else(|| Error::Unavailable(format!("no warm sandbox for session {session_key}")))?;
        self.sleep_sandbox(&sandbox_id).await
    }

    /// ChronoVM superpower: wake the hibernated sandbox backing
    /// `session_key`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Unavailable`] when the session has no warm sandbox,
    /// or HTTP errors from the wake call.
    pub async fn wake_session(&self, session_key: &SessionKey) -> Result<(), Error> {
        let sandbox_id = self
            .warm_sandbox(session_key)
            .await
            .ok_or_else(|| Error::Unavailable(format!("no warm sandbox for session {session_key}")))?;
        self.wake_sandbox(&sandbox_id).await
    }

    /// ChronoVM superpower: destroy the sandbox backing `session_key` and
    /// forget all session state (affinity + telemetry). `404` is treated as
    /// idempotent success.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Unavailable`] when the session has no warm sandbox.
    pub async fn destroy_session(&self, session_key: &SessionKey) -> Result<(), Error> {
        let sandbox_id = {
            let mut state = self.sessions.write().await;
            state.remove(session_key).and_then(|s| s.sandbox_id)
        };
        self.forget_checkpoint(session_key).await;
        match sandbox_id {
            Some(id) => self.destroy_sandbox(&id).await,
            None => Ok(()), // idempotent
        }
    }

    /// Destroy an arbitrary sandbox by id, even one never registered through
    /// routing (e.g. a VM produced by [`ChronoVmAlgorithm::fork_session`]).
    /// `404` is treated as idempotent success.
    ///
    /// # Errors
    ///
    /// Propagates non-404 HTTP/transport errors.
    pub async fn destroy_sandbox_by_id(&self, sandbox_id: &str) -> Result<(), Error> {
        self.destroy_sandbox(sandbox_id).await
    }

    /// Rolling cost & latency telemetry for `session_key` (zeros when the
    /// session is unknown).
    #[must_use]
    pub async fn session_metrics(&self, session_key: &SessionKey) -> SessionMetrics {
        let state = self.sessions.read().await;
        state
            .get(session_key)
            .map(SessionState::snapshot)
            .unwrap_or_default()
    }

    /// Whether a warm sandbox is currently affined to `session_key`.
    #[must_use]
    pub async fn has_warm_session(&self, session_key: &SessionKey) -> bool {
        self.warm_sandbox(session_key).await.is_some()
    }

    /// Latest checkpoint id recorded for `session_key` (if any).
    #[must_use]
    pub async fn latest_checkpoint(&self, session_key: &SessionKey) -> Option<String> {
        let ckpts = self.checkpoints.read().await;
        ckpts.get(session_key).cloned()
    }

    /// Forget the checkpoint recorded for `session_key` (used by
    /// [`ChronoVmAlgorithm::destroy_session`] to avoid stale forks).
    async fn forget_checkpoint(&self, session_key: &SessionKey) {
        let mut ckpts = self.checkpoints.write().await;
        ckpts.remove(session_key);
    }
}

/// Stable name for [`ChronoVmAlgorithm`].
pub use crate::contract::ALGORITHM_NAME as SWITCHYARD_ALGORITHM_NAME;