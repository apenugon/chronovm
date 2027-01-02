# LangGraph Merkle Swarm: 2.75 ms Checkpointed Fork Fan-out + 50 ms 3-Way Merge + $0/hr HITL Freeze

A production-grade, `mypy --strict`-clean cookbook showing how a **LangGraph agent graph** checkpoints and forks ChronoVM sandboxes at Merkle roots:

1. **`2.75 ms`** fork of a **4-vCPU / 8 GiB SMP Merkle** base sandbox — then `MerkleCheckpoint` captures the disk Merkle root as an opaque state token that flows straight through LangGraph state.
2. **Merkle fork fan-out**: every worker forks from the *same* checkpoint token (`checkpoint.fork(from_state=...)`) — N workers, one `2.75 ms` checkpoint, private writable layers.
3. Live **vertical scaling** (`scale(vcpus=8, mem_mib=16384)`) when one worker hits a heavy compile/test phase — zero reboot, then scale back down.
4. **`~50 ms` 3-way Merkle merge** of disjoint worker branches (9 µs host diff, zero `git merge`), auto-commit on clean merge.
5. **`$0.00/hr` HITL freeze**: ChronoGate pauses a production action (and its VM) at $0 until a human approves or rejects.

## Install

One-line pip install from PyPI (`v0.4.10`, zero runtime dependencies):

```bash
pip install chronovm
```

…or use the MCP server:

```
https://chronovm.com/mcp
```

## Run

```bash
export CHRONOVM_API_KEY="your-key-from-chronovm.com/studio"
python3 swarm_langgraph.py          # live execution

# No API key? No problem — dry-run is automatic (or force it):
python3 swarm_langgraph.py --dry-run
```

The script prints wall-clock timing for every superpower: fork (`fork_ms` + wall clock), checkpoint capture, per-worker forks, live scale up/down, merge result, gate decision, and sleep/wake latency. It runs with **zero dependencies** — the graph is plain sequential `dict -> dict` nodes that you can register in a LangGraph `StateGraph` unchanged.

## Architecture

```
  LangGraph StateGraph (plain dict -> dict nodes)
      |
      |  LangGraphSandboxNode.exec_node / wasm_node / checkpoint_node
      v
  ChronoVM edge gateway (v0.4)
      |
      +-- Track A: 2.75 ms 4-vCPU SMP Merkle fork fan-out
      |            (MerkleCheckpoint tokens carried in graph state)
      |
      +-- Track B: ~50 ms 3-way Merkle merge (auto-commit on clean merge)
      |
      +-- Track C: ChronoGate HITL freeze ($0/hr Merkle snapshot
      |            until a human approves/rejects)
      v
  Merged state -> next LangGraph node
```

Every node is a pure `dict -> dict` function, so graph state stays JSON-serializable and replayable; the Merkle root token is the only VM-anchored state, and each VM sleeps at **$0.00/hr** between graph supersteps with a **$0 wake fee**.

## Key SDK calls used

```python
from chronovm import ChronoVMClient
from chronovm.adapters.langgraph import LangGraphSandboxNode, MerkleCheckpoint

client = ChronoVMClient()                  # reads CHRONOVM_API_KEY
node = LangGraphSandboxNode(client)

base = client.fork_vm(template="smp-4vcpu")            # ~2.75 ms SMP fork
cp = MerkleCheckpoint(base)
state = node.checkpoint_node({"vm_id": base.vm_id, "label": "swarm-base"})
child = cp.fork(template="smp-4vcpu", from_state=state["checkpoint"])  # Merkle fork
child.scale(vcpus=8, mem_mib=16384)                    # live vertical scale

client.swarm_run([...], mode="merge", base_vm=base.vm_id, auto_commit=True)
client.gate_propose("deploy.promote", "api-gateway", {...}, vm_id=base.vm_id)  # $0/hr HITL
```

---

Start free with `$5` credit (no card) via 1-click GitHub OAuth at https://chronovm.com/studio?tab=billing&mode=register, scale to 8 concurrent VMs on **Builder (`$29/mo` with `$30` credit)** at https://chronovm.com/builder, or unlock 32 concurrent sandboxes, **up to 32 vCPU / 64 GiB live SMP** on bare-metal AMD Zen 5, and Blackwell GPU teleport on **Pro (`$149/mo` with `$150` credit)** at https://chronovm.com/pro.