# fulling-chronovm-worker

Pure-Rust community worker crate for [Fulling](https://github.com/FullAgent/fulling) (MIT):
untrusted document-ingestion, spreadsheet/SQL extraction, and scheduled data-agent jobs
executed inside **hardware-isolated Linux 6.12 KVM microVMs** on ChronoVM
(bare-metal AMD EPYC 9R45 Turin / Zen 5) with **Merkle CoW snapshot provenance**
and **`$0/hr` sleep between scheduled runs**.

- `#![forbid(unsafe_code)]`, zero OpenSSL (`rustls-tls` only), zero `unwrap()` in library code.
- Deps: `reqwest` (rustls), `tokio`, `async-trait`, `serde`/`serde_json`, `thiserror`, `base64`, `tracing`.

## Why microVMs for Fulling jobs?

Fulling's data-agent pipelines (`crates/fulling-jobs`, `crates/fulling-ingest`,
`crates/fulling-plans`) run API-first ingestion and extraction against documents and
spreadsheets supplied by *untrusted* tenants. Each job gets its own KVM microVM:

- **Isolation** — ingestion of untrusted CSV/XLSX/SQL payloads never touches your host.
- **Provenance** — every ingested batch is snapshotted with a Merkle CoW checkpoint
  (`7.44 ms`), recorded as `checkpoint_id` on the `JobReceipt`.
- **Replay** — `fork_from_checkpoint` (`11.45 ms` CoW fork) spins up a fresh worker
  from any provenance checkpoint to re-run or audit a job.
- **Cost** — idle scheduled workers hibernate via `POST .../sleep` and bill `$0/hr`
  between weekly refreshes; `POST .../wake` resumes them in milliseconds.

## Quick start

Provision a zero-signup live trial key (`$0.25` credit, ~30+ real KVM runs, valid 24h)
in one curl — no browser needed:

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"fulling-worker","purpose":"eval"}'
```

Then in your `Cargo.toml`:

```toml
[dependencies]
fulling-chronovm-worker = { path = "packages/fulling-chronovm-worker" }
```

## Usage

```rust
use fulling_chronovm_worker::{
    ChronoVmFullingWorker, ChronoVmEngine, FullingJobWorker, JobPolicy,
    JobSpec, JobStatus,
};

# async fn run() -> Result<(), fulling_chronovm_worker::Error> {
let engine = ChronoVmEngine::from_env()?; // reads CHRONOVM_API_KEY
let worker = ChronoVmFullingWorker::arc(engine);

// Provision an isolated KVM microVM worker.
worker.prepare_worker("nightly-etl").await?;

// Upload an ingestion artifact (base64 round-trip through the guest).
worker
    .upload_artifact("nightly-etl", "/workspace/input.csv", b"a,b\n1,2\n")
    .await?;

// Run the job inside the microVM, capturing a Merkle CoW provenance checkpoint.
let spec = JobSpec {
    job_id: "job-42".to_string(),
    command: "python3 ingest.py --input /workspace/input.csv".to_string(),
    cwd: Some("/workspace".to_string()),
    timeout_secs: Some(300),
    policy: JobPolicy::WorkspaceIngest,
    capture_checkpoint: true,
};
let receipt = worker.run_job("nightly-etl", &spec).await?;
assert_eq!(receipt.status, JobStatus::Checkpointed);

// Fork a replay worker from the provenance checkpoint (registered automatically).
if let Some(ckpt) = &receipt.checkpoint_id {
    worker.fork_from_checkpoint(ckpt, "nightly-etl-replay").await?;
}

// Park idle workers at $0/hr between weekly refreshes.
worker.hibernate_worker("nightly-etl").await?;
worker.resume_worker("nightly-etl").await?;

// Tear down idempotently (unknown workers and already-destroyed sandboxes succeed).
worker.cancel_and_destroy("nightly-etl").await?;
worker.cancel_and_destroy("nightly-etl-replay").await?;
worker.engine().destroy_all_sandboxes().await?;
# Ok(())
# }
```

## Job policies

| `JobPolicy` | `upload_artifact` | Checkpoint capture | Use case |
|---|---|---|---|
| `ReadOnlyQuery` | rejected (`Error::Denied`) when `enforce_policy` | skipped | SQL / spreadsheet ad-hoc queries |
| `WorkspaceIngest` | allowed | captured on exit 0 | document / spreadsheet ingestion |
| `ScheduledRefresh` | allowed | captured on exit 0 | weekly cron refreshes |

Policy enforcement is on by default (`ChronoVmFullingWorker::arc`); construct with
`ChronoVmFullingWorker::without_policy_enforcement` to record policies without rejecting.

## Wire conventions (learned the hard way)

- Create/fork: `POST /edge/v1/sandboxes` with `{"template","vcpus","mem_mib"}` — the
  public sandbox id is ALWAYS top-level `vm_id` (never `daemon.vm_id`).
- Exec: `POST /edge/v1/sandboxes/{id}/exec` with `{"command"}`, wrapped in the
  `__FULLING_CVM_EXIT__:%s` printf sentinel so exit codes survive ChronoVM's daemon
  framing; both `daemon.clean_stdout` and top-level `stdout` shapes are normalized.
- Checkpoint: SINGULAR `POST .../checkpoint` with `{}` -> `daemon.ckpt_id`; fork =
  create with `template: ckpt_id`, and the fork is **registered** so
  `destroy_all_sandboxes` never leaks a microVM.
- File I/O: base64 with `mkdir -p "$(dirname ...)"` and whitespace-lenient decoding
  (Linux `base64` wraps at 76 columns).
- HTTP client: `pool_max_idle_per_host(0)` (serverless-friendly, no stale keep-alives).

## Scheduled refresh pattern (`$0/hr` between runs)

```text
weekly cron ──> resume_worker ──> run_job(ScheduledRefresh, capture_checkpoint)
                    │                      │
                    │               receipt.checkpoint_id  (provenance)
                    ▼                      ▼
             hibernate_worker  <──  fork_from_checkpoint (replay/audit)
                ($0/hr idle)
```

## Live E2E tests

```bash
export CHRONOVM_API_KEY="cvm_trk_..."   # from the trial curl above
cargo test -- --ignored --test-threads=1
```

Covers the full lifecycle: prepare -> upload -> download -> run_job (checkpoint) ->
fork -> verify artifact on fork -> hibernate -> resume -> idempotent cancel ->
destroy-all.

## MCP & more

- Streamable HTTP MCP: `https://chronovm.com/mcp` (tools: `mint_agent_trial_key`,
  `submit_feedback`, playgrounds) — Claude Code: `claude mcp add --transport http chronovm https://chronovm.com/mcp`.
- A2A v1.0: `https://chronovm.com/a2a`.
- Zero-signup smoke check: `python3 examples/benchmark-swarm/verify_live_public.py --dry-run`.