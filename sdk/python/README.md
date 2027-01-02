# chronovm

**ChronoVM Python SDK v0.4.10** — zero-dependency, stdlib-only, PEP 561 typed Python client for **ChronoVM**, the fastest Linux microVM cloud for parallel agent swarms (browser, research, evals, workflows, and code). Bare-metal Zen 5 Linux 6.12 KVM microVMs & Tier-0 Wasm sandboxes (**`12.47 ms`** public GitHub-hosted TTI, **`29.98 ms`** `10×` burst, `11.45 ms` live Merkle CoW fork, `50 ms` 3-way Merkle merge, zero-reboot live CPU/RAM scaling up to 32 vCPU / 64 GiB, `<0.5 ms` Tier 0 Wasm, `$0/hr` HITL freeze) with drop-in adapters for **OpenAI Agents SDK (`ChronoVMSandboxClient`)**, **Google ADK (`ChronoVMEnvironment`)**, **Inspect AI built-in entry-point plugin (`inspect eval --sandbox chronovm`)**, DSPy `CodeInterpreter`, Prime Intellect `verifiers`, Claude Agent SDK, Browser-Use, LangGraph, Temporal, CrewAI, AWS Strands, and PydanticAI. Also available: [TypeScript SDK (`npm install chronovm`)](../typescript) and [Official Rust Edition 2024 SDK (`sdk/rust`)](../rust).

```bash
pip install chronovm
```

Requires Python 3.11+. Zero transitive dependencies — pure `urllib`, `json`, `hashlib`.

## Get an Instant Free API Key (Zero Credit Card)

- **Zero-Browser Autonomous Agent Trial (`$0.25` credit, no human click):** `POST https://chronovm.com/edge/v1/agent/trial` (or MCP tool `mint_agent_trial_key`) mints a 24h `cvm_trk_*` key for ~30+ real sandbox runs.
- **Free Starter (`$5.00` credit · unlimited team seats per org · hard per-worker HTTP 402 spend caps):** [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=pypi_chronovm)
- **Builder (`$29/mo` · `$30` credit · 8 concurrent VMs · unlimited seats):** [chronovm.com/builder](https://chronovm.com/builder?utm_source=pypi_chronovm)
- **Pro (`$149/mo` · `$150` credit · 32 VMs · 32-vCPU burst · Blackwell GPU teleport · unlimited seats):** [chronovm.com/pro](https://chronovm.com/pro?utm_source=pypi_chronovm) · [Interactive Cost Calculator](https://chronovm.com/?view=calculator)
- **Founding Swarm Partners (Free Pro 6 mo + `$500` credits):** [chronovm.com/partners](https://chronovm.com/partners?utm_source=pypi_chronovm)
- **Claude Code MCP (`v0.4.22` · `17` tools · `7` prompts · `39` live `chronovm://` resources · ARD 1.0 Grade `A` · `82` OpenAPI paths):** `claude mcp add --transport http chronovm https://chronovm.com/mcp`
- **OpenAI Codex CLI MCP:** `codex mcp add chronovm --url https://chronovm.com/mcp`

## Verified Public & Bare-Metal Zen 5 Benchmarks ([Full Methodology](https://chronovm.com/docs/benchmarks))

> **Independent Microsoft GitHub-Hosted `ubuntu-latest` Public Runs ([Run #53283483023 (`2027-01-02`)](https://github.com/apenugon/chronovm/actions/runs/53283483023), [Run #52926065715](https://github.com/apenugon/chronovm/actions/runs/52926065715) & [Run #52926671722](https://github.com/apenugon/chronovm/actions/runs/52926671722)):** **`12.47 ms`** median (`9.76 ms` all-time min) Single TTI (`5/5 PASS`, incl. public internet RTT) · **`29.98 ms`** median `10×` Concurrent Burst (`10/10`, `142.08 ms` wall) · `7.44 ms` Live Merkle CoW Checkpoint · **`11.45 ms` Live CoW Fork (`7/7` Conformance & Isolation PASS)** · `nproc=32` in `42.59 ms` · durable `/workspace` SQLite `fsync` **`1.23 ms` (`162,601` commits/s)** · MCP `v0.4.22` (`17` tools / `7` prompts / `39` resources) / A2A v1.0 / ARD 1.0 / Agent Skills RFC v0.2.0 / OpenAPI 3.1 (`82` paths) verified.

| Benchmark (`https://chronovm.com`, `m8a.metal-24xl` Zen 5) | Measured Result | Standing |
|---|---|---|
| **ComputeSDK CPU-Burst (`1 vCPU / 2 GiB`, 32-vCPU burst)** | **`93.98`** (`668.1 ops/s`, `38.75–40.49×`, `0` OOMs) | **`#1` worldwide** (`+4.18` pts over Kedge) |
| **ComputeSDK Burst TTI-10 (`10×` concurrent)** | **`99.93`** (`41.4 ms` med, `45.3 ms` wall, `10/10`) | **`#1` worldwide** |
| **ComputeSDK OCI Boot TTI (`ubuntu:24.04`)** | **`99.80+`** (`22–26 ms` warm) | **`#1` worldwide** |
| **ComputeSDK FS-IO `[fsync]` (durable SQLite)** | **`96.13`** (`309.3 ms`) | **`#1` worldwide** (`+3.53` pts over Kedge) |
| **ComputeSDK FS-IO `[default]` (WAL)** | **`87.50`** (`1,000.0 ms`) | **`#1` worldwide** |
| **ComputeSDK DAX (`anomalyco/opencode`, strict 8 vCPU)** | **`32.08 s`** (`83.96` score · `30.03 s` workload) | **`#1` on AWS** (`#4` worldwide) |
| **ComputeSDK Burst Survival (`5×`, `60 s` idle)** | **`99.99`** (`100%` alive, `7.1 ms` wake) | **`#1` worldwide** |
| **ComputeSDK Filesystem API (`40 KiB → 128 MiB`)** | **`100.00 / 100`** (`rankScore 200.0`, `1.98 s`) | **`#1` worldwide** |
| **ComputeSDK Live Conformance Suite** | **`28/28` PASS** (`3.74 s`) | **100% PASS** |
| **STREAM Triad (`4 vCPU / 8 GiB`)** | **`97,890.7 MB/s`** (`3.15×` Agent37) | **ChronoVM** |
| **In-VM HTTPS (`github.com` / `api.github.com`)** | **`11.52 ms` / `10.01 ms`** (`2.3–3.0×` faster) | **ChronoVM** |

## Quickstart

Export your API key from [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register) (`export CHRONOVM_API_KEY="cvm_live_..."`), and point `ChronoVMClient` at `https://chronovm.com` (or your self-hosted edge URL via `CHRONOVM_TRACKS_URL`):

```python
import os
from chronovm import ChronoVMClient

client = ChronoVMClient(
    base_url="https://chronovm.com",
    token=os.environ["CHRONOVM_API_KEY"],
)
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