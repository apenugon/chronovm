# Temporal Durable Swarm: Durable Recovery + Idempotent Outbox + 2.75 ms Merkle Fan-out + 50 ms 3-Way Merge + $0/hr HITL Freeze

A production-grade, `mypy --strict`-clean cookbook showing how a **Temporal durable workflow** drives a ChronoVM Agent Swarm without ever double-executing a side effect:

1. **Durable workflow recovery + replay-safe execution**: `TemporalIdempotentActivity` derives a deterministic key `temporal-exec:<workflow_id>:<activity_id>` for every activity, so Temporal's *at-least-once* delivery becomes **exactly-once** ChronoVM exec. Re-run an activity after a worker crash and the gateway dedupes it — **0 duplicates**.
2. **Idempotent Outbox**: `TemporalIdempotentActivity.dispatch(...)` writes the side effect into ChronoVM's transactional outbox under `temporal-outbox:<workflow_id>:<activity_id>`; `.replay(...)` of that same key is a pure no-op — zero extra writes.
3. **`2.75 ms`** fork of a **4-vCPU / 8 GiB SMP Merkle** base sandbox (95% shared RAM), then Merkle fork fan-out to N parallel workers — one base checkpoint, N private writable layers.
4. Live **vertical scaling** (`scale(vcpus=8, mem_mib=16384)`) when a worker hits a heavy compile/test phase — zero reboot — then back down (`scale(vcpus=1, mem_mib=2048)`).
5. **`~50 ms` 3-way Merkle merge** of disjoint worker branches (9 µs host diff, zero `git merge`), auto-commit on clean merge.
6. **`$0.00/hr` HITL freeze**: ChronoGate snapshots the release VM at its Merkle root and pauses the production action at $0 until a human approves or rejects.

## Install

One-line pip install from PyPI (`v0.4.10`, zero runtime dependencies):

```bash
pip install chronovm
```

…or wire the MCP server straight into your agent:

```
https://chronovm.com/mcp
```

## Run

```bash
export CHRONOVM_API_KEY="your-key-from-chronovm.com/studio"
python3 swarm_temporal.py          # live execution against https://chronovm.com

# No API key? No problem — dry-run is automatic (or force it):
python3 swarm_temporal.py --dry-run
```

Dry-run is **stdlib-only**: no `temporalio` import, no third-party dependency, no network. The live activity chain is a plain sequence of `TemporalIdempotentActivity` calls, so it drops unchanged into `@activity.defn` functions in a real Temporal worker.

## Architecture

```
  Temporal worker (activity chain, at-least-once delivery)
      |  TemporalIdempotentActivity.execute / .dispatch / .replay
      |  key = temporal-exec:<workflow_id>:<activity_id>
      |        temporal-outbox:<workflow_id>:<activity_id>
      v
  ChronoVM edge gateway (v0.4)  <-- exactly-once dedupe on every retry
      |
      +-- Track A: 2.75 ms 4-vCPU SMP Merkle fork fan-out
      |            (95% shared Merkle RAM, private writable layers)
      |
      +-- Track B: ~50 ms 3-way Merkle merge (auto-commit on clean merge)
      |
      +-- Track C: transactional outbox (Idempotent Outbox, replay-safe)
      |            + ChronoGate HITL freeze ($0/hr Merkle snapshot
      |              until a human approves or rejects)
      v
  Workflow result -> durable history, replayed from the first event
```

Temporal owns *when* a step runs; ChronoVM owns *what it costs*. Because every activity carries a deterministic idempotency key, a replayed workflow history re-drives the whole chain — fork, fan-out, merge, outbox dispatch, HITL gate — with **zero duplicate side effects**. Between supersteps every VM sleeps at **$0.00/hr** with a **$0 wake fee**.

## Activity map

| Activity id | ChronoVM call | Guarantee |
|---|---|---|
| `a-01-fork-base` | `TemporalIdempotentActivity.execute` → `2.75 ms` SMP fork | retry dedupes to a single fork |
| `a-02-fanout-workers` | `client.fork_vm(template="smp-4vcpu", parent_merkle_root=...)` ×4 | one checkpoint, N branches |
| `a-03-compile-heavy` | `worker.scale(vcpus=8, mem_mib=16384)` | live, zero reboot |
| `a-04-merge` | `client.swarm_run(mode="merge", auto_commit=True)` + `scale(vcpus=1, mem_mib=2048)` | `~50 ms` Merkle merge, then reclaim |
| `a-05-outbox-dispatch` | `.dispatch(...)` then `.replay(...)` | exactly-once Idempotent Outbox |
| `a-06-gate-hitl` | `client.gate_propose(...)` → `client.gate_approve(...)` | `$0.00/hr` HITL freeze |

## Key SDK calls used

```python
from chronovm.client import ChronoVMClient, TracksSandbox
from chronovm.adapters.temporal import TemporalIdempotentActivity

client = ChronoVMClient("https://chronovm.com")     # reads CHRONOVM_API_KEY
act = TemporalIdempotentActivity(client)

# Durable + replay-safe: same (workflow_id, activity_id) -> same key -> dedupe.
act.execute(vm_id="temporal-durable-swarm-base", cmd="echo FORK_BASE",
            workflow_id="temporal-durable-swarm", activity_id="a-01-fork-base")

base = TracksSandbox(client, "temporal-durable-swarm-base")
client.fork_vm(template="smp-4vcpu", vm_id="temporal-durable-swarm-w1",
               parent_merkle_root=str(base.raw.get("merkle_root", "")))  # 2.75 ms

worker.scale(vcpus=8, mem_mib=16384)     # live vertical scale, zero reboot
worker.scale(vcpus=1, mem_mib=2048)      # and back down

client.swarm_run([...], mode="merge", base_vm="temporal-durable-swarm-base",
               auto_commit=True)                                    # ~50 ms merge

act.dispatch(action_type="swarm.merge.commit",
             resource_id="temporal-durable-swarm",
             workflow_id="temporal-durable-swarm",
             activity_id="a-05-outbox-dispatch")                    # exactly-once
act.replay(workflow_id="temporal-durable-swarm",
           activity_id="a-05-outbox-dispatch")                      # zero side effects

client.gate_propose("deploy.promote", "api-gateway", {...},
                    vm_id="temporal-durable-swarm-base")             # $0/hr HITL
```

## Verify types

```bash
MYPYPATH=/path/to/chronovm/sdk/python mypy --strict swarm_temporal.py
# Success: no issues found in 1 source file
```

---

Start free with `$5` credit (no card) via 1-click GitHub OAuth at https://chronovm.com/studio?tab=billing&mode=register, scale to 8 concurrent VMs on **Builder (`$29/mo` with `$30` credit)** at https://chronovm.com/builder, or unlock 32 concurrent sandboxes, **up to 32 vCPU / 64 GiB live SMP** on bare-metal AMD Zen 5, and Blackwell GPU teleport on **Pro (`$149/mo` with `$150` credit)** at https://chronovm.com/pro.