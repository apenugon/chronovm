# OpenAI Agents Swarm: 2.75 ms Merkle Fork Fan-out + 50 ms 3-Way Merge + $0/hr HITL Freeze

A production-grade, `mypy --strict`-clean cookbook showing how an **OpenAI Agents SDK function-tool agent** drives a ChronoVM Agent Swarm:

1. **`2.75 ms`** fork of a **4-vCPU / 8 GiB SMP Merkle** base sandbox (95% shared RAM) — fan out to N parallel coding workers in the same `2.75 ms` budget.
2. **`OpenAIAgentsToolkit(client, auto_sleep=True)`**: `tool_definitions()` drops straight into the OpenAI Agents SDK, and `dispatch("chronovm_exec", ...)` is **idempotent** (replay-safe `idempotency_key`) with **transparent sleep/wake** of sleeping VMs.
3. **Tier 0 `chronovm_wasm_run`** dispatch — fuel-metered Wasm runs at sub-millisecond latency, no VM needed.
4. Live **vertical scaling** (`scale(vcpus=8, mem_mib=16384)`) when an agent hits a heavy compile/test phase — zero reboot — then back down to `1 vCPU / 2 GiB`.
5. **`~50 ms` 3-way Merkle merge** of disjoint worker branches (9 µs host diff, zero `git merge`), auto-commit on clean merge via `client.swarm_run(..., mode="merge", auto_commit=True)`.
6. **`$0.00/hr` HITL freeze**: ChronoGate snapshots the VM at its Merkle root and pauses a production action until a human approves or rejects — plus **$0 idle sleep / ~2 ms $0-fee wake** between LLM turns.

## Install

One-line pip install from PyPI (`v0.4.10`, zero runtime dependencies):

```bash
pip install chronovm
```

…or wire the MCP server into your agent stack directly:

```
https://chronovm.com/mcp
```

## Run

```bash
export CHRONOVM_API_KEY="your-key-from-chronovm.com/studio"
python3 swarm_openai.py          # live execution

# No API key? No problem — dry-run is automatic (or force it):
python3 swarm_openai.py --dry-run
```

The script prints wall-clock timing for every swarm superpower: fork (`fork_ms` from the server + wall clock), idempotent exec replay, Wasm fast path, live scale up/down, merge result, gate decision, and sleep/wake latency.

## Architecture

```
  OpenAI Agents SDK (function-tool loop)
      |  kit.tool_definitions() -> chronovm_exec / chronovm_wasm_run /
      |                            chronovm_swarm_run / chronovm_gate_propose
      v
  OpenAIAgentsToolkit (idempotent dispatch, auto_sleep=True)
      |                                        |
      |   Track A: 2.75 ms 4-vCPU SMP fork     |
      |            Merkle fan-out to 4 workers |
      |   Track B: ~50 ms 3-way Merkle merge   |
      |            (auto_commit on clean merge)|
      |   Track C: ChronoGate HITL freeze      |
      |            ($0/hr Merkle snapshot      |
      |             until approve/reject)      |
      v
  Swarm results -> back into the OpenAI Agents conversation
```

The OpenAI side never touches the VMM: `OpenAIAgentsToolkit.dispatch` routes each function-tool call to the correct Track A/B/C endpoint, `chronovm_exec` dedups on `idempotency_key`, and every VM sleeps at **$0.00/hr** between LLM turns with a **$0 wake fee** (~2 ms resume).

## Key SDK calls used

```python
from chronovm.client import ChronoVMClient
from chronovm.adapters.openai_agents import OpenAIAgentsToolkit

client = ChronoVMClient()                              # reads CHRONOVM_API_KEY
kit = OpenAIAgentsToolkit(client, auto_sleep=True)

tools = kit.tool_definitions()                         # -> OpenAI Agents SDK Agent(tools=...)

kit.dispatch("chronovm_exec", {                         # idempotent, auto-wakes sleeping VMs
    "vm_id": "...", "cmd": "echo hi", "idempotency_key": "k1",
})
kit.dispatch("chronovm_wasm_run", {"module": "echo", "args": ["fast"]})

base = client.fork_vm(template="smp-4vcpu")            # ~2.75 ms SMP fork
base.scale(vcpus=8, mem_mib=16384)                     # live vertical scale, zero reboot

client.swarm_run([...], mode="merge", base_vm=base.vm_id, auto_commit=True)

kit.dispatch("chronovm_gate_propose", {...})           # $0/hr HITL freeze
```

---

Start free with `$5` credit (no card) via 1-click GitHub OAuth at https://chronovm.com/studio?tab=billing&mode=register, scale to 8 concurrent VMs on **Builder (`$29/mo` with `$30` credit)** at https://chronovm.com/builder, or unlock 32 concurrent sandboxes, **up to 32 vCPU / 64 GiB live SMP** on bare-metal AMD Zen 5, and Blackwell GPU teleport on **Pro (`$149/mo` with `$150` credit)** at https://chronovm.com/pro.