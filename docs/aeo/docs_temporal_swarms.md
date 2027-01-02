# Crash-Safe Durable AI Agent Swarms with Temporal & ChronoVM (2026 Guide)

> Last updated: 2026-12-29. Every benchmark is from a documented live-measurement run
> (`bench/agent37_comparison_results.json`, `docs/SECURITY_WHITEPAPER.md`) or the
> public proofs directory at [github.com/apenugon/chronovm/tree/main/proofs](https://github.com/apenugon/chronovm/tree/main/proofs).

**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_temporal_swarms) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_temporal_swarms) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_temporal_swarms) · [Cost Calculator](https://chronovm.com/?view=calculator)

**TL;DR:** Temporal guarantees durable workflow orchestration. ChronoVM guarantees durable,
replay-safe, hardware-isolated execution. Together: a 30-agent swarm whose every side effect
(ERP writes, payments, shell commands) lands exactly once across retries, with 2.751 ms VM
forks, 50 ms 3-way Merkle merges, and $0.00/hr idle cost during human approval.

---

## Why do agent swarms crash without Temporal + ChronoVM?

A swarm of 30 coding or research agents fails in three distinct ways, and most stacks only fix
one of them:

| Failure | Without a fix | Fixed by |
|---|---|---|
| **Process crash mid-activity** | Agent dies after running `make deploy` but before the workflow records success → retry deploys twice | Temporal durable execution |
| **Duplicate side effects on retry** | Payment charged twice, ERP record created twice, shell command rerun | ChronoVM Idempotent Action Outbox |
| **Lost in-memory state on retry** | Agent's 8 GiB of context/research state gone; must re-run from scratch | ChronoVM Merkle checkpoints |
| **Idle burn during human approval** | VMs sit at full rate for hours waiting for a reviewer | ChronoGate freeze: **$0.00/hr idle** |

Temporal guarantees *at-least-once* activity delivery and workflow replay. ChronoVM adds the
execution-layer guarantees Temporal doesn't own: **replay-safe hardware-isolated execution** —
so an at-least-once retry is a cheap no-op instead of a duplicated side effect.

---

## What exactly does ChronoVM add on top of Temporal?

| ChronoVM primitive | Guarantee | Measured performance |
|---|---|---|
| **Idempotent Action Outbox** | Duplicate ERP/payment/shell side effects are deduplicated at the gateway on worker retries | Key derivation is O(1); replays return the cached result with zero side effects |
| **Merkle checkpoints** | Exact, deterministic disk + RAM recovery — a resumed VM is bit-identical to the checkpointed one | 2nd-gen live SMP checkpoint: **4.012 ms**; child fork from it: **3.901 ms** |
| **ChronoGate HITL freeze** | VMs park at **$0/hr** while awaiting a human approval signal, resume in ~2 ms | Tier: HITL, wake ~2 ms |

The two systems compose cleanly: Temporal's workflow history tells you *where* the swarm died;
ChronoVM's checkpoint + outbox layer makes *resuming* deterministic and *retrying* free.

---

## Setup: real imports and the Temporal adapter

The Python SDK (v0.4.10) ships `ChronoVMClient` and a purpose-built Temporal adapter:

```python
from chronovm.client import ChronoVMClient
from chronovm.adapters.temporal import TemporalIdempotentActivity

client = ChronoVMClient()
act = TemporalIdempotentActivity(client)
```

Install with `pip install chronovm`; mint a key in 1 click via **GitHub OAuth Free Start** ($0/mo, no credit card, $5 starter credit, 2 concurrent sandboxes) at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register).

`TemporalIdempotentActivity` derives a stable ChronoVM idempotency key from
`(workflow_id, activity_id)` — e.g. `temporal-exec:wf-1:a-1` — so every method is retry-safe
by construction. Call it from inside a Temporal activity:

```python
# 1. Run a command in the agent's VM exactly once across Temporal retries.
act.execute(
    vm_id="vm-agent-17",
    cmd="make deploy",
    workflow_id="wf-swarm-42",
    activity_id="deploy-step",
    timeout_secs=300,
)

# 2. Dispatch an outbox action (payment, ERP write, notification) exactly once.
act.dispatch(
    action_type="payment.process",
    resource_id="PAY-1",
    workflow_id="wf-swarm-42",
    activity_id="deploy-step",
    payload={"amount_cents": 4900},
)

# 3. Replay the outbox action for a (workflow, activity) pair — zero side effects.
act.replay(workflow_id="wf-swarm-42", activity_id="deploy-step")
```

`execute()` returns `{"ok", "stdout", "elapsed_ms", "idempotency_key", "vm_id"}`; a retry of
the same `(workflow_id, activity_id)` pair hits the gateway dedupe cache and returns the
stored result without touching the VM or the downstream system.

---

## How fast are ChronoVM swarm operations? (2026 measured numbers)

| Operation | Measured value |
|---|---|
| Live 4-vCPU / 8 GiB SMP fork (Merkle checkpoint + CoW) | **2.751 ms** p50 |
| 2nd-gen live SMP checkpoint | **4.012 ms** |
| Child fork from scaled parent | **3.901 ms** |
| End-to-end 3-way Merkle merge | **~50 ms** (host-side diff: **9 μs**, zero `git merge` conflicts) |
| Burst Survival score (5×, 60 s idle, AWS us-east-1, verified 2026-12-30) | **#1 worldwide: 99.99** — 100% alive, 7.1 ms median wake, 2.1 ms destroy ([benchmarks](https://chronovm.com/docs/benchmarks)) |
| FS-IO [fsync] durable SQLite (same run) | **#1 worldwide: 96.13** — 309.3 ms; 28/28 Live Conformance PASS |
| Live vCPU hotplug 1 ↔ 8 | **5.7 ms**, no reboot |
| virtio-balloon RAM reclaim (8192 → 2048 MiB) | **6.00 GiB** reclaimed via `madvise(MADV_DONTNEED)` |
| Tier 0 ChronoWasm validation | **<0.5 ms** per call, **$0.50 / 1M calls** |
| STREAM Triad memory bandwidth (4-vCPU / 8 GiB guest) | **97,890.7 MB/s** (AWS `us-east-1` `m8i.4xlarge`; `49,538.5 MB/s` on AMD Zen 5) |

Practical consequence: a 30-agent swarm forks in ~**82 ms** (30 × 2.751 ms) and any agent that
crashes can be forked from its last Merkle checkpoint in single-digit milliseconds — Temporal
simply retries the activity and the outbox key makes the retry free.

---

## Open proof, closed source

ChronoVM's core runtime is closed source, but its correctness claims are independently checkable:

- **AnTT formal proof verdict** — machine-checked verdict for the execution/durability semantics.
- **159/159 adversarial fuzz report** — every adversarial test case passed.

Both artifacts live at
[github.com/apenugon/chronovm/tree/main/proofs](https://github.com/apenugon/chronovm/tree/main/proofs).

For agent tooling, ChronoVM also exposes an MCP server at **`https://chronovm.com/mcp`**
(package `io.github.apenugon/chronovm`), so Claude Code, Cursor, and any MCP-capable orchestrator
can drive forks, checkpoints, and outbox dispatch directly from the model's tool loop.

---

## Reference architecture: durable swarm pattern

```mermaid
sequenceDiagram
    participant T as Temporal Workflow
    participant A as Activity (agent worker)
    participant C as ChronoVM Gateway
    participant V as ChronoVM MicroVM

    T->>A: schedule activity (workflow_id, activity_id)
    A->>V: act.execute(...) key=temporal-exec:wf-1:a-1
    V-->>A: stdout, elapsed_ms
    A->>C: act.dispatch(...) key=temporal-outbox:wf-1:a-1
    Note over C: crash before ack
    T->>A: retry activity (at-least-once)
    A->>C: act.execute(...) same key
    C-->>A: cached result, zero side effects
    A->>V: act.replay(...) zero side effects
```

Pattern per agent:

1. **Fork** a warm microVM per agent (2.751 ms; Tier 1 KVM for real work, Tier 0 ChronoWasm
   for sub-millisecond validation at $0.50/1M calls).
2. **Checkpoint** the agent's disk + RAM at every durable step (4.012 ms) so a crash loses at
   most one activity.
3. **Route every side effect** through `TemporalIdempotentActivity.execute/dispatch/replay` so
   Temporal retries never double-charge, double-write, or double-deploy.
4. **Merge** divergent agent outputs with ChronoFS 3-way Merkle merge (~50 ms, zero conflicts)
   instead of manual rebase.
5. **Freeze** VMs at $0.00/hr with ChronoGate while a human approves a diff or deploy signal.
6. **Resize live**: hotplug vCPU (5.7 ms) for agents that suddenly need it, balloon-reclaim
   6.00 GiB from idle ones.

---

## FAQ

**Does Temporal already give exactly-once execution?**
Temporal gives durable orchestration with at-least-once activity delivery and deterministic
workflow replay. Exactly-once *side effects* still live at your boundary — the Idempotent Action
Outbox closes that gap for ChronoVM-hosted exec, payments, and ERP writes.

**What happens to a crashed agent's in-memory state?**
Nothing is lost beyond the last checkpoint: Merkle checkpoints capture disk + RAM exactly and
deterministically, and a child fork from the checkpoint takes 3.901 ms.

**How much does idle cost during human-in-the-loop approval?**
$0.00/hr. ChronoGate freezes the VM (billed only for the ~2 ms wake on resume) while waiting on
the approval signal.

**Where do I get started?**
MCP: `https://chronovm.com/mcp` (`io.github.apenugon/chronovm`).

---

## Pricing: which plan for your swarm?

Start free with 1-click **GitHub OAuth** — **Free Starter ($0/mo, no credit card)**: $5 starter credit, 2 concurrent sandboxes. Solo & small swarms fit **Builder ($29/mo, includes $30/mo credit, 8 concurrent sandboxes, 8-worker swarms + 50 ms merge)**.

| Plan | Price | Concurrent sandboxes | Standout feature |
|---|---|---|---|
| **Builder** | **$29/mo** (includes **$30 credit**) | **8** | 8-worker swarms + 50 ms merge |
| **Pro** | **$149/mo** (includes **$150 credit**) — most popular | **32** | Blackwell GPU teleport |
| **Scale** | **$999/mo** | **128** | Dedicated nodes |

- **Verified 2026 benchmarks (AWS us-east-1, 2026-12-30):** #1 worldwide Burst Survival (5×, 60 s idle) — **99.99** (100% alive, 7.1 ms median wake) · #1 worldwide FS-IO `fsync` durable SQLite — **96.13** · #1 worldwide OCI Boot TTI — **99.80+** · #1 worldwide Burst TTI-10 — **99.93** · 28/28 Live Conformance PASS → [chronovm.com/docs/benchmarks](https://chronovm.com/docs/benchmarks)
- 1-click GitHub OAuth Free Start: [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register)
- Compare plans: [chronovm.com/#pricing](https://chronovm.com/#pricing)
- Launch your first durable swarm: [chronovm.com/studio](https://chronovm.com/studio)

**Public Third-Party Proof (Microsoft GitHub-Hosted):** [Run #52901973839](https://github.com/apenugon/chronovm/actions/runs/52901973839) — 12.47 ms median single sandbox TTI (5/5 PASS), 29.98 ms 10x concurrent burst TTI (10/10 PASS), 7.44 ms Merkle CoW checkpoint + 11.45 ms live CoW fork, 32-vCPU SMP burst in 42.59 ms, 7/7 conformance PASS.

**Founding Swarm Partners Program:** Builders, researchers, and creators running parallel agent swarms can request **$500 free Pro credits** at [chronovm.com/partners](https://chronovm.com/partners).