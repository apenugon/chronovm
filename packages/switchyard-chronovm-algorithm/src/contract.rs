//! The Switchyard `Algorithm` contract: a minimal, self-contained mirror of
//! the upstream types declared in `crates/libsy/src/core/algorithm.rs`
//! (`NVIDIA-NeMo/Switchyard`), plus the [`Algorithm`] trait itself.
//!
//! Downstream code can depend on this single crate without pulling in the
//! whole Switchyard workspace.

use std::collections::BTreeMap;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::error::Error;

/// Stable name for [`ChronoVmAlgorithm`](crate::ChronoVmAlgorithm): matches
/// the upstream libsy algorithm registry naming convention.
pub const ALGORITHM_NAME: &str = "chronovm-switchyard";

/// A session / sticky-routing identifier. Mirrors upstream `SessionKey`.
///
/// Sessions are keyed by a stable string (typically a conversation id) so
/// repeated requests within one session can reuse a warm microVM.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SessionKey(pub String);

impl SessionKey {
    /// Build a session key from anything string-like.
    #[must_use]
    pub fn new(key: impl Into<String>) -> Self {
        Self(key.into())
    }

    /// Borrow the inner key string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Reject empty / whitespace-only keys.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidRequest`] when the key is blank.
    pub fn validated(self) -> Result<Self, Error> {
        if self.0.trim().is_empty() {
            return Err(Error::InvalidRequest("session key must not be empty".to_string()));
        }
        Ok(self)
    }
}

impl std::fmt::Display for SessionKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// A single candidate route the router may dispatch to. Mirrors the upstream
/// candidate-route notion: a named destination (model / engine / worker)
/// identified by a string handle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CandidateRoute {
    /// Human-readable route name, e.g. `"model-a"`, `"cpu-worker"`.
    pub name: String,
    /// Optional free-form weight hint used by scoring algorithms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<f64>,
    /// Optional per-route metadata (model id, tier, ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<BTreeMap<String, String>>,
}

impl CandidateRoute {
    /// Build a minimal candidate route with just a name.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            weight: None,
            metadata: None,
        }
    }

    /// Builder: attach a weight hint.
    #[must_use]
    pub fn with_weight(mut self, weight: f64) -> Self {
        self.weight = Some(weight);
        self
    }

    /// Builder: attach a metadata entry.
    #[must_use]
    pub fn with_metadata(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.metadata
            .get_or_insert_with(BTreeMap::new)
            .insert(key.into(), value.into());
        self
    }
}

/// The per-request input to the routing algorithm. Mirrors upstream
/// `RouteRequest`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RouteRequest {
    /// The session this request belongs to.
    pub session_key: SessionKey,
    /// The prompt text to route (mutually exclusive with `command` in
    /// spirit, but both are accepted; `command` wins for exec-style routing).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// An exec-style command to run inside the chosen route's microVM.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Candidate routes the router may dispatch to. Must be non-empty for
    /// [`Algorithm::route`] to succeed.
    #[serde(default)]
    pub candidate_routes: Vec<CandidateRoute>,
    /// Optional per-request timeout in whole seconds applied via POSIX
    /// `timeout` inside the microVM.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
    /// Optional free-form metadata forwarded to observers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<BTreeMap<String, String>>,
}

impl RouteRequest {
    /// Build a request with only a session key and a command.
    #[must_use]
    pub fn with_command(session_key: SessionKey, command: impl Into<String>) -> Self {
        Self {
            session_key,
            prompt: None,
            command: Some(command.into()),
            candidate_routes: Vec::new(),
            timeout_secs: None,
            metadata: None,
        }
    }

    /// Builder: set the prompt.
    #[must_use]
    pub fn with_prompt(mut self, prompt: impl Into<String>) -> Self {
        self.prompt = Some(prompt.into());
        self
    }

    /// Builder: set candidate routes.
    #[must_use]
    pub fn with_candidates(mut self, candidates: Vec<CandidateRoute>) -> Self {
        self.candidate_routes = candidates;
        self
    }

    /// Builder: set a timeout.
    #[must_use]
    pub fn with_timeout_secs(mut self, secs: u64) -> Self {
        self.timeout_secs = Some(secs);
        self
    }

    /// The payload the router will execute: `command` if present, otherwise
    /// `prompt`.
    #[must_use]
    pub fn effective_payload(&self) -> Option<&str> {
        self.command
            .as_deref()
            .or(self.prompt.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    /// Estimate the token count of the payload (cheap heuristic: 4 chars per
    /// token, like the upstream `RouteRequest` sizing hints).
    #[must_use]
    pub fn estimated_tokens(&self) -> u64 {
        let len = self.effective_payload().map_or(0, str::len);
        u64::try_from(len).unwrap_or(u64::MAX) / 4 + u64::from(len > 0)
    }
}

/// The result of a successful routing decision plus (when the route was
/// executed) the sandbox outcome. Mirrors upstream `RoutingOutcome`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RoutingOutcome {
    /// The candidate route selected by the algorithm.
    pub selected_route: String,
    /// The ChronoVM sandbox id backing the route (when executed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_id: Option<String>,
    /// Clean stdout from the executed command (sentinels stripped).
    #[serde(default)]
    pub stdout: String,
    /// Raw stderr from the executed command.
    #[serde(default)]
    pub stderr: String,
    /// Exit code of the executed command (0 when not executed).
    #[serde(default)]
    pub exit_code: i32,
    /// Wall-clock milliseconds spent routing + executing.
    #[serde(default)]
    pub elapsed_ms: u64,
    /// Whether the backing sandbox was forked from a CoW checkpoint rather
    /// than cold-created.
    #[serde(default)]
    pub forked_from_ckpt: bool,
}

impl RoutingOutcome {
    /// Build a "selection-only" outcome (no exec performed).
    #[must_use]
    pub fn selection(selected_route: impl Into<String>) -> Self {
        Self {
            selected_route: selected_route.into(),
            sandbox_id: None,
            stdout: String::new(),
            stderr: String::new(),
            exit_code: 0,
            elapsed_ms: 0,
            forked_from_ckpt: false,
        }
    }
}

/// One observed model/tool call within a session. Mirrors upstream
/// `SessionCall`, used by [`Algorithm::observe_call`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionCall {
    /// The route the call was dispatched to.
    pub route: String,
    /// Input token count.
    pub tokens_in: u64,
    /// Output token count.
    pub tokens_out: u64,
    /// Call latency in milliseconds.
    pub latency_ms: u64,
    /// Cost in millionths of a currency unit (micros).
    pub cost_micros: u64,
}

impl SessionCall {
    /// Build a zeroed call for `route` (handy in tests).
    #[must_use]
    pub fn new(route: impl Into<String>) -> Self {
        Self {
            route: route.into(),
            tokens_in: 0,
            tokens_out: 0,
            latency_ms: 0,
            cost_micros: 0,
        }
    }
}

/// One observed answer summary for a session. Mirrors upstream
/// `AnswerSummary`, used by [`Algorithm::observe_answer`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnswerSummary {
    /// The route that produced the answer.
    pub route: String,
    /// Exit code of the producing command.
    pub exit_code: i32,
    /// Quality score in `[0.0, 1.0]`.
    pub score: f64,
}

impl AnswerSummary {
    /// Build a summary with a perfect score (handy in tests).
    #[must_use]
    pub fn new(route: impl Into<String>, exit_code: i32) -> Self {
        Self {
            route: route.into(),
            exit_code,
            score: 1.0,
        }
    }
}

/// Pluggable routing policy interface, mirroring the upstream
/// `Algorithm` trait declared in `crates/libsy/src/core/algorithm.rs`.
#[async_trait]
pub trait Algorithm: Send + Sync + 'static {
    /// Stable name of this routing algorithm.
    fn name(&self) -> &str;

    /// Route a request: select a candidate route, provision (or reuse) its
    /// microVM, execute the payload, and return the outcome.
    ///
    /// # Errors
    ///
    /// Returns [`Error`] when the request is invalid, the remote call fails,
    /// or the attempt times out.
    async fn route(&self, request: RouteRequest) -> Result<RoutingOutcome, Error>;

    /// Whether the orchestrator should track per-session calls through
    /// [`Algorithm::observe_call`]. Default: `false`.
    fn tracks_calls(&self, _request: &RouteRequest) -> bool {
        false
    }

    /// Observe a model/tool call within a session (rolling telemetry).
    /// Default: no-op.
    async fn observe_call(&self, _session_key: &SessionKey, _call: SessionCall) {}

    /// Observe an answer summary for a session. Default: no-op.
    async fn observe_answer(&self, _session_key: &SessionKey, _answer: AnswerSummary) {}
}