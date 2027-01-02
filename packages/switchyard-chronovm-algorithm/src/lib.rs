//! Pure-Rust ChronoVM routing backend for
//! [NVIDIA NeMo Switchyard](https://github.com/NVIDIA-NeMo/Switchyard),
//! implementing the exact `Algorithm` trait declared in
//! `crates/libsy/src/core/algorithm.rs` on top of **ChronoVM** bare-metal
//! AMD Zen 5 / Linux 6.12 KVM microVMs.
//!
//! This is Pure-Rust crate #32 in the ChronoVM adapter family. It
//! re-declares a minimal, self-contained mirror of the upstream contract —
//! [`SessionKey`], [`RouteRequest`], [`RoutingOutcome`], [`SessionCall`],
//! [`AnswerSummary`] and the [`Algorithm`] trait — so downstream code can
//! depend on this single crate without pulling in the whole Switchyard
//! workspace.
//!
//! ```ignore
//! #[async_trait]
//! pub trait Algorithm: Send + Sync + 'static {
//!     fn name(&self) -> &str;
//!     async fn route(&self, request: RouteRequest) -> Result<RoutingOutcome, Error>;
//!     fn tracks_calls(&self, _request: &RouteRequest) -> bool { false }
//!     async fn observe_call(&self, _session_key: &SessionKey, _call: SessionCall) {}
//!     async fn observe_answer(&self, _session_key: &SessionKey, _answer: AnswerSummary) {}
//! }
//! ```
//!
//! [`ChronoVmAlgorithm`] implements this trait with:
//!
//! - **Per-session warm sandbox affinity** + CoW checkpoint & parallel
//!   candidate-route fan-out: the first `route()` for a session provisions
//!   one microVM; later calls reuse it. Multi-candidate requests are scored
//!   from rolling telemetry and dispatched to the best-scoring route.
//! - **Rolling cost & latency telemetry** via [`Algorithm::observe_call`] /
//!   [`Algorithm::observe_answer`], exposed by
//!   [`ChronoVmAlgorithm::session_metrics`].
//! - **ChronoVM superpowers**: [`ChronoVmAlgorithm::checkpoint_session`],
//!   [`ChronoVmAlgorithm::fork_session`], [`ChronoVmAlgorithm::sleep_session`],
//!   [`ChronoVmAlgorithm::wake_session`],
//!   [`ChronoVmAlgorithm::destroy_session`].
//!
//! # Hosted service notice
//!
//! This algorithm talks to the hosted ChronoVM Edge REST service at
//! <https://chronovm.com>. A free Starter tier (no credit card) is available
//! at <https://chronovm.com/studio?tab=billing>. Self-hosted Edge is also
//! supported via [`ChronoVmConfig::from_env`] (reading `CHRONOVM_BASE_URL`).
//!
//! # ChronoVM Edge REST
//!
//! Every sandbox lifecycle call goes through the ChronoVM Edge REST API
//! (default base URL `https://chronovm.com`, overridable via
//! [`ChronoVmConfig::base_url`]):
//!
//! - `POST   /edge/v1/sandboxes`                  — create (`{"template","vcpus","mem_mib"}`;
//!   forking passes the checkpoint id as `template`)
//! - `POST   /edge/v1/sandboxes/{id}/exec`        — run a shell command (field `command`)
//! - `POST   /edge/v1/sandboxes/{id}/checkpoint`  — Merkle CoW checkpoint (SINGULAR path, body `{}`)
//! - `POST   /edge/v1/sandboxes/{id}/sleep`       — hibernate, `$0/hr` (body `{}`)
//! - `POST   /edge/v1/sandboxes/{id}/wake`        — resume (body `{}`)
//! - `DELETE /edge/v1/sandboxes/{id}`             — destroy (404 is idempotent OK)
//!
//! # Wire conventions
//!
//! - **Sandbox ID resolution**: top-level `vm_id` → `sandbox_id` → `id` FIRST;
//!   `daemon.*` fields are only a last-resort fallback (they are internally
//!   tenant-prefixed).
//! - **Exec framing**: commands are wrapped with the
//!   `__SWITCHYARD_CVM_EXIT__:<code>` sentinel footer (the `printf` format
//!   uses `%s`, never the raw variable inside single quotes).
//!   `timeout <secs> sh -c 'cd <cwd> && ...'` is applied so POSIX `timeout`
//!   never tries to exec the shell builtin `cd` directly.
//! - **Checkpoint ids**: `daemon.ckpt_id` first, top-level `ckpt_id` /
//!   `checkpoint_id` / `id` as fallbacks.
//!
//! # Purity
//!
//! - **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only.
//! - **Zero `unsafe`** (not even in tests): `#![forbid(unsafe_code)]`.
//! - **Zero warnings** under `cargo clippy --all-targets -- -D warnings`.

#![forbid(unsafe_code)]

pub mod algorithm;
pub mod client;
pub mod contract;
pub mod error;

pub use algorithm::{
    map_status_error, map_transport_error, ChronoVmAlgorithm, SessionMetrics,
    SWITCHYARD_ALGORITHM_NAME,
};
pub use client::{
    ChronoVmConfig, CreateSandboxRequest, CreateSandboxResponse, DEFAULT_BASE_URL,
    DEFAULT_MEM_MIB, DEFAULT_TEMPLATE, DEFAULT_VCPUS, EXIT_SENTINEL_PREFIX,
};
pub use contract::{
    Algorithm, AnswerSummary, CandidateRoute, RoutingOutcome, RouteRequest, SessionCall,
    SessionKey, ALGORITHM_NAME,
};
pub use error::{Error, ErrorKind};