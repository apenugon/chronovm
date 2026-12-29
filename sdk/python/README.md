# chronovm

**ChronoVM Python SDK v0.4.0** — zero-dependency, stdlib-only client for the ChronoVM agent runtime: 2 ms KVM microVM forks, Tier 0 Wasm, agent swarms with 3-way merge, ChronoGate HITL freeze, and drop-in adapters for Claude, OpenAI Agents, LangGraph, and Temporal.

```bash
pip install chronovm
```

Requires Python 3.11+. No transitive dependencies — pure `urllib`, `json`, `hashlib`.

## Quickstart

Point the SDK at your edge gateway (default `http://127.0.0.1:8825`, override with `CHRONOVM_TRACKS_URL`):

```python
from chronovm import ChronoVMClient

client = ChronoVMClient()
client.register_org("my-org", "me@corp.dev", "Str0ngPassword!")
client.set_budget(cap_micros=50_000_000)
```

### 2 ms KVM fork

Fork a snapshot-backed microVM in ~2 ms:

```python
vm = client.fork_vm(template="coding-agent")     # fork_ms ≈ 2.0
res = vm.exec("echo hello", idempotency_key="greet-1")
print(res.stdout, res.elapsed_ms)
vm.stop()
```

`exec` is idempotent: retrying the same `idempotency_key` replays the cached result with zero side effects.

### 4-vCPU SMP fork

Templates boot up to 8 vCPUs / 16 GiB (Linux 6.12, Seccomp BPF, NoNewPrivs):

```python
vm = client.fork_vm(template="smp-worker")        # 4-vCPU SMP KVM microVM
vm.exec("nproc")                                   # -> 4
```

### Live vertical scaling

Scale a running microVM in place — only the fields you pass are sent:

```python
client.scale_sandbox(vm.vm_id, vcpus=4, mem_mib=8192)   # POST /edge/v1/sandboxes/<id>/scale
client.scale_sandbox(vm.vm_id, net_mbps=1000, disk_iops=3000)

# Same route from the Sandbox facade (bearer token optional, CHRONOVM_API_KEY otherwise):
Sandbox(vm.vm_id).scale(vcpus=2, mem_mib=4096, token=client.token)
```

### Auto-sleep / wake ($0 idle)

Sleeping VMs cost $0/hr and wake with a $0 fee — memory is snapshotted at the Merkle root:

```python
vm.sleep()   # idle_compute_cost_usd_per_hr == 0.0
vm.wake()    # wake_fee_usd == 0.0, woken from checkpoint
print(vm.app_url(8080))  # deterministic public URL for a guest port
```

### Tier 0 Wasm (sub-millisecond, fuel-metered)

```python
print(client.wasm_modules())                        # add, erp_order_total, ...
r = client.wasm_run(module="erp_order_total", args=[250, 1999])
assert r["return_value"] == 499750                  # < 1 ms wall

# Unified heterogeneous router — auto-routes Wasm vs KVM,
# with post-condition evaluation and a signed receipt:
r = client.execute(tier="auto", module="add", args=[19, 23],
                   post_conditions={"return_value_max": 100},
                   idempotency_key="add-19-23")
assert r["return_value"] == 42 and r["receipt"]["receipt_id"].startswith("rcpt-")
```

### Swarms: race, 3-way merge, quorum

Fan out tasks across heterogeneous workers; dirty-page sharing saves ~95% of fork cost:

```python
r = client.swarm_run(
    [
        {"name": "wasm-calc", "tier": "wasm", "module": "erp_order_total", "args": [100, 500]},
        {"name": "worker-a", "tier": "kvm", "cmd": "echo FILE_A > /chronofs/a.txt"},
        {"name": "worker-b", "tier": "kvm", "cmd": "echo FILE_B > /chronofs/b.txt"},
    ],
    mode="merge",            # or "race" / "quorum"
)
print(r["passed_count"], r["merged_files"], r["dirty_pages_saved_pct"])
```

### ChronoGate HITL freeze

Business-policy guard with $0-idle Merkle freeze while a human decides:

```python
client.create_gate_policy("order-guard", "erp.modify_order",
                          {"require_approval_above_cents": 50000})
r = client.gate_propose("erp.modify_order", "ORDER-789",
                        {"amount_cents": 250000}, vm_id=vm.vm_id)
# -> REQUIRE_APPROVAL, VM frozen at Merkle root for $0/hr
client.gate_approve(r["approval_id"])    # resumes in < 500 ms
```

Transactional outbox, receipts, and proxy tokens round out Track C:

```python
client.outbox_dispatch("pay-1", "payment.process", "PAY-001", payload={"amount": 100})
client.outbox_replay("pay-1")                    # replayed_zero_side_effects
client.outbox_compensate("pay-1")                # state == COMPENSATED
receipts = client.list_verifiable_receipts()
client.verify_receipt(receipts["receipts"][0]["receipt_id"])

tok = client.create_proxy_token("worker-1", spend_cap_usd=5.0, allowed_models="claude-sonnet-4")
client.charge_proxy_token(tok["token"], "claude-sonnet-4", 3000)
client.revoke_proxy_token(tok["token_id"])
```

## Framework adapters

Drop-in toolkits under `chronovm.adapters` — schemas you register with the framework, one `handle`/`dispatch` call per tool use, all routed through the client:

### Claude (Anthropic tool use)

```python
from chronovm.adapters.claude import ClaudeAgentToolkit

kit = ClaudeAgentToolkit(client)
tools = kit.tool_schemas()          # Anthropic tool-use JSON schemas
# ... on each tool_use block from the API:
result = kit.handle_tool_use("chronovm_wasm_run", {"module": "add", "args": [1, 2]})
```

### OpenAI Agents SDK

```python
from chronovm.adapters.openai_agents import OpenAIAgentsToolkit

kit = OpenAIAgentsToolkit(client)
tools = kit.tool_definitions()      # OpenAI function-tool definitions
out = kit.dispatch("chronovm_exec", {"vm_id": "...", "cmd": "echo hi",
                                     "idempotency_key": "k1"})  # idempotent + auto-sleep
```

### LangGraph

```python
from chronovm.adapters.langgraph import LangGraphSandboxNode, MerkleCheckpoint

cp = MerkleCheckpoint(vm)
state = cp.capture("step-1")        # {"merkle_root": ..., "vm_id": ...}
node = LangGraphSandboxNode(client)  # exec/wasm/gate tool wrappers for graph nodes
```

### Temporal

```python
from chronovm.adapters.temporal import TemporalIdempotentActivity

act = TemporalIdempotentActivity(client)
act.execute(vm_id="vm-1", cmd="build", workflow_id="wf-1", activity_id="a-1")
act.dispatch(action_type="payment.process", resource_id="PAY-1",
             workflow_id="wf-1", activity_id="a-1")   # deterministic idempotency keys
```

## CLI

```bash
chronovm health
chronovm harnesses
```

## Development

```bash
mypy --strict chronovm                                        # must exit 0
PYTHONPATH=. python3 tests/test_v04_adapters.py               # live e2e vs :8825
```

## License

MIT