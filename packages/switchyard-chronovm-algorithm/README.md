# switchyard-chronovm-algorithm

Pure-Rust ChronoVM routing backend for
[NVIDIA NeMo Switchyard](https://github.com/NVIDIA-NeMo/Switchyard),
implementing the exact `Algorithm` trait from
`crates/libsy/src/core/algorithm.rs` on top of
**ChronoVM** bare-metal AMD Zen 5 / Linux 6.12 KVM microVMs — purpose-built
for isolated model-evaluation & tool-execution routing.

This is Pure-Rust crate #32 in the ChronoVM adapter ecosystem
(Adapter #32).

> [!IMPORTANT]
> ## Hosted Service Notice
>
> This algorithm talks to the **hosted ChronoVM Edge REST service** at
> `https://chronovm.com`. A free Starter tier (no credit card) is available
> at <https://chronovm.com/studio?tab=billing>.
>
> Self-hosted Edge is also supported: set `CHRONOVM_BASE_URL` to your own
> Edge endpoint. The wire contract is identical.

## The Switchyard `Algorithm` contract

This crate re-declares a minimal, self-contained mirror of the upstream
contract — so downstream code can depend on this single crate without
pulling in the whole Switchyard workspace:

```rust
#[async_trait]
pub trait Algorithm: Send + Sync + 'static {
    fn name(&self) -> &str;
    async fn route(&self, request: RouteRequest) -> Result<RoutingOutcome, Error>;
    fn tracks_calls(&self, _request: &RouteRequest) -> bool { false }
    async fn observe_call(&self, _session_key: &SessionKey, _call: SessionCall) {}
    async fn observe_answer(&self, _session_key: &SessionKey, _answer: AnswerSummary) {}
}
```

with the exact upstream wire types:

- `SessionKey` — session / sticky-routing identifier
- `RouteRequest` — `session_key`, `prompt`/`command`, `candidate_routes`,
  `timeout_secs`, `metadata`
- `RoutingOutcome` — `selected_route`, `sandbox_id`, `stdout`, `stderr`,
  `exit_code`, `elapsed_ms`, `forked_from_ckpt`
- `SessionCall` — `route`, `tokens_in`, `tokens_out`, `latency_ms`,
  `cost_micros`
- `AnswerSummary` — `route`, `exit_code`, `score`

[`ChronoVmAlgorithm`] implements the trait with:

- **Per-session warm sandbox affinity + CoW checkpoint & parallel
  candidate-route fan-out** — the first `route()` for a session provisions
  one microVM; later calls reuse it. Multi-candidate requests are scored
  from rolling telemetry (mean latency, cost, answer quality) and
  dispatched to the best-scoring route, with per-route provisioning locks
  so parallel candidates never contend.
- **Rolling cost & latency telemetry** — `observe_call()` /
  `observe_answer()` feed a bounded rolling window; `session_metrics()`
  exposes totals and means.
- **ChronoVM superpowers**: `checkpoint_session()`, `fork_session()`,
  `sleep_session()`, `wake_session()`, `destroy_session()` — the session's
  latest checkpoint warms subsequent provisions via ~11 ms Merkle CoW fork.

## Quick start

```bash
# Zero-signup: self-provision a live 24h trial key (no browser needed)
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"coding-agent","purpose":"eval"}'
```

```rust
use switchyard_chronovm_algorithm::{
    Algorithm, AnswerSummary, CandidateRoute, ChronoVmAlgorithm, ChronoVmConfig,
    RouteRequest, SessionCall, SessionKey,
};

#[tokio::main]
async fn main() -> Result<(), switchyard_chronovm_algorithm::Error> {
    let algo = ChronoVmAlgorithm::new(
        ChronoVmConfig::new("https://chronovm.com", std::env::var("CHRONOVM_API_KEY")?),
    )?;

    let session = SessionKey::new("eval-run-1");
    let request = RouteRequest::with_command(session.clone(), "echo hello-from-microvm")
        .with_candidates(vec![
            CandidateRoute::new("model-a"),
            CandidateRoute::new("model-b"),
        ])
        .with_timeout_secs(120);
    let outcome = algo.route(request).await?;
    println!("{} -> {}", outcome.selected_route, outcome.stdout.trim());

    algo.observe_call(&session, SessionCall::new("model-a")).await;
    algo.observe_answer(&session, AnswerSummary::new("model-a", 0)).await;
    println!("metrics: {:?}", algo.session_metrics(&session).await);

    // ChronoVM superpowers
    let ckpt = algo.checkpoint_session(&session).await?;
    let fork = algo.fork_session(&session).await?;
    algo.sleep_session(&session).await?;
    algo.wake_session(&session).await?;
    algo.destroy_sandbox_by_id(&fork).await?;
    algo.destroy_session(&session).await?;
    Ok(())
}
```

## ChronoVM Edge REST & wire conventions

Every sandbox lifecycle call goes through the ChronoVM Edge REST API
(default base URL `https://chronovm.com`, overridable via
`CHRONOVM_BASE_URL`):

| Operation | Call |
|---|---|
| Create | `POST /edge/v1/sandboxes` with `{"template","vcpus","mem_mib"}` |
| Exec | `POST /edge/v1/sandboxes/{id}/exec` with `{"command": "..."}` |
| Checkpoint | `POST /edge/v1/sandboxes/{id}/checkpoint` (SINGULAR, body `{}`) → `daemon.ckpt_id` |
| Fork | `POST /edge/v1/sandboxes` with `template: ckpt_id` |
| Sleep / Wake | `POST /edge/v1/sandboxes/{id}/sleep` & `/wake` with `{}` |
| Destroy | `DELETE /edge/v1/sandboxes/{id}` (404 is idempotent OK) |

- **Sandbox ID resolution**: top-level `vm_id` → `sandbox_id` → `id` FIRST;
  `daemon.*` fields are only a last-resort fallback.
- **Exec framing**: commands are wrapped with the
  `__SWITCHYARD_CVM_EXIT__:<code>` sentinel footer (the `printf` format uses
  `%s`, never the raw variable inside single quotes).
- **Timeout rule**: whenever `timeout_secs` is set, `cd && cmd` is wrapped
  inside `timeout <secs> sh -c <shell_quoted_inner>` so POSIX `timeout`
  never tries to exec the shell builtin `cd` directly.
- **No locks held across `.await`** (`clippy::await_holding_lock` clean).

## Verification

```bash
cargo clippy --all-targets -- -D warnings   # 0 warnings
cargo test                                   # 69 unit/mock tests pass
cargo test --test live_e2e --no-run          # live E2E compiles

# Live smoke test (destroys every VM it creates):
CHRONOVM_API_KEY=cvm_... cargo test --test live_e2e -- --ignored
```

## Purity

- **Zero OpenSSL**: `reqwest` is built with `rustls-tls` only
  (`default-features = false`).
- **Zero `unsafe`** (not even in tests): `#![forbid(unsafe_code)]`.
- **Apache-2.0** licensed.

## Part of the ChronoVM adapter family

This crate is one of the Pure-Rust framework adapters in
[`apenugon/chronovm`](https://github.com/apenugon/chronovm) — the fastest
Linux microVM cloud for parallel agent swarms on bare-metal AMD EPYC Turin
(Zen 5, KVM). See [`AGENTS.md`](../../AGENTS.md) for the full catalog.