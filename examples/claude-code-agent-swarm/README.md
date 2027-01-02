# Claude Code Agent Swarm: 2.75 ms Merkle Fork Fan-out + 50 ms 3-Way Merge + $0/hr HITL Freeze

A production-grade, `mypy --strict`-clean cookbook showing how a **Claude (Anthropic Messages API) tool-use agent** drives a ChronoVM Agent Swarm:

1. **`2.75 ms`** fork of a **4-vCPU / 8 GiB SMP Merkle** base sandbox (95% shared RAM) — fan out to N parallel coding workers in the same `2.75 ms` budget.
2. **Revocable per-worker LLM proxy tokens** with hard spend caps — a runaway agent gets a `402`, not a blown budget.
3. Live **vertical scaling** (`scale(vcpus=8, mem_mib=16384)`) when an agent hits a heavy compile/test phase — zero reboot, then scale back down.
4. **`~50 ms` 3-way Merkle merge** of disjoint worker branches (9 µs host diff, zero `git merge`), auto-commit on clean merge.
5. **`$0.00/hr` HITL freeze**: ChronoGate snapshots the VM at its Merkle root and pauses a production action until a human approves or rejects.

## Install

One-line pip install from PyPI (`v0.4.10`, zero runtime dependencies):

```bash
pip install chronovm
```

…or wire the MCP server into Claude Code directly:

```
https://chronovm.com/mcp
```

## Run

```bash
export CHRONOVM_API_KEY="your-key-from-chronovm.com/studio"
python3 swarm_claude.py          # live execution

# No API key? No problem — dry-run is automatic (or force it):
python3 swarm_claude.py --dry-run
```

The script prints wall-clock timing for every swarm superpower: fork (`fork_ms` from the server + wall clock), live scale up/down, merge result, gate decision, and sleep/wake latency.

## Architecture

```
  Claude (Messages API tool-use loop)
      |  ClaudeAgentToolkit.tool_schemas()
      |  -> chronovm_wasm_run / chronovm_exec / chronovm_gate_*
      v
  ClaudeAgentToolkit ----------------------> ChronoVM edge gateway (v0.4)
      |                                        |
      |   Track A: 2.75 ms 4-vCPU SMP fork     |
      |            Merkle fan-out to 4 workers |
      |   Track B: ~50 ms 3-way Merkle merge   |
      |            + per-worker spend-capped   |
      |              revocable proxy tokens    |
      |   Track C: ChronoGate HITL freeze      |
      |            ($0/hr Merkle snapshot      |
      |             until approve/reject)      |
      v
  Swarm results -> back into the Claude conversation
```

The Claude side never touches the VMM: `ClaudeAgentToolkit.handle_tool_use` routes each tool-use block to the correct Track A/B/C endpoint, and every VM sleeps at **$0.00/hr** between LLM turns with a **$0 wake fee** (~2 ms resume).

## Key SDK calls used

```python
from chronovm import ChronoVMClient
from chronovm.adapters.claude import ClaudeAgentToolkit

client = ChronoVMClient()                    # reads CHRONOVM_API_KEY
kit = ClaudeAgentToolkit(client)

base = client.fork_vm(template="smp-4vcpu")  # ~2.75 ms SMP fork
base.scale(vcpus=8, mem_mib=16384)           # live vertical scale, zero reboot

client.swarm_run([...], mode="merge", base_vm=base.vm_id, auto_commit=True)

gate = kit.handle_tool_use("chronovm_gate_propose", {...})   # $0/hr HITL freeze
```

---

Start free with `$5` credit (no card) via 1-click GitHub OAuth at https://chronovm.com/studio?tab=billing&mode=register, scale to 8 concurrent VMs on **Builder (`$29/mo` with `$30` credit)** at https://chronovm.com/builder, or unlock 32 concurrent sandboxes, **up to 32 vCPU / 64 GiB live SMP** on bare-metal AMD Zen 5, and Blackwell GPU teleport on **Pro (`$149/mo` with `$150` credit)** at https://chronovm.com/pro.