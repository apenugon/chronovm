# PydanticAI & CrewAI Spend-Capped Multi-Agent Swarms on ChronoVM

> Run parallel **PydanticAI** and **CrewAI** specialist teams (`backend-agent`, `tests-agent`, `security-agent`) inside hardware-isolated **4-vCPU / 8 GiB Linux 6.12 microVMs** with hard per-worker LLM spend caps (`cvm_wrk_*` -> `HTTP 402`), `<0.5 ms` Tier-0 ChronoWasm pre-flight validation, **2.75 ms live SMP forks**, **50 ms 3-way Merkle merges**, and **`$0/hr` ChronoGate HITL approval freezes**.

**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_pydantic_ai_crewai_swarms) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_pydantic_ai_crewai_swarms) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_pydantic_ai_crewai_swarms) · [Cost Calculator](https://chronovm.com/?view=calculator)

---

## 1. Why Multi-Agent Python Swarms Break on Uncapped Containers

When you fan out 8–32 PydanticAI or CrewAI workers against a repository, four production failure modes appear immediately:

| Production Failure Mode | Shared Containers / Raw Sandboxes | ChronoVM Pro (`$149/mo` w/ `$150` credit) |
|---|---|---|
| **Runaway Worker LLM Loop** | Single shared `OPENAI_API_KEY` / `ANTHROPIC_API_KEY` burns $50+ in minutes | Per-worker revocable `cvm_wrk_*` proxy token enforces hard `HTTP 402` spend cap & model allowlist |
| **Slow Policy / Schema Checks** | Booting a container just to validate a JSON payload wastes 200 ms–3 s | **Tier-0 ChronoWasm** (`wasmi`) runs policy checks in `<0.5 ms` (`$0` idle, `$0.50/1M` calls) |
| **Parallel Edit Collisions** | Manual `git worktree` plumbing and broken merge conflicts | **2.75 ms** live 4-vCPU SMP Merkle fork + **50 ms 3-way Merkle merge** (`9 us` host diff) |
| **Idle Billing During Human Review** | VMs keep burning hourly compute while waiting on Slack/PR approval | **ChronoGate `$0.00/hr`** full-RAM Merkle freeze with signed cryptographic `receipt_sha256` |

---

## 2. Architecture: 5-Stage Spend-Capped Swarm Pipeline

1. **Tier-0 ChronoWasm Pre-Flight (`POST /edge/v1/wasm/run`):** Validate task schema, repo allowlist, and per-worker budget in `<0.5 ms` before allocating any KVM compute.
2. **Base Workspace Fork (`POST /edge/v1/sandboxes`):** Fork a pre-warmed `smp-4vcpu` (4 vCPU / 8 GiB RAM, `97.9 GB/s` STREAM Triad) microVM in `2.75 ms` with 95% shared Merkle RAM.
3. **Mint Scoped Worker Tokens (`POST /edge/v1/proxy-tokens`):** Issue one `cvm_wrk_*` token per PydanticAI / CrewAI specialist (`spend_cap_usd=0.50`, `allowed_models="claude-sonnet-4-6"`). If a worker loops, ChronoVM hard-stops it with `HTTP 402` before your upstream LLM bill spikes.
4. **Parallel Fan-Out & 3-Way Merkle Merge (`POST /edge/v1/swarms/run`):** Execute `backend-agent`, `tests-agent`, and `security-agent` simultaneously on independent Copy-on-Write branches, then 3-way merge their non-overlapping edits cleanly in ~50 ms.
5. **ChronoGate HITL Freeze & Zero-Reboot Shrink (`POST /edge/v1/gate/propose` + `scale` + `sleep`):** Pause before deploying the merged PR at `$0.00/hr`, or shrink live `4 vCPU / 8 GiB -> 1 vCPU / 2 GiB` via `virtio-balloon` (`MADV_DONTNEED`) without rebooting.

---

## 3. Typed Python Quickstart (`mypy --strict`, Zero External Deps)

Install the official typed Python SDK from PyPI (`chronovm 0.4.7`, zero external deps) and mint your key in 1 click via **GitHub OAuth Free Start** at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register) — the **Free Starter** tier is $0/mo, no credit card, with a $5 starter credit and 2 concurrent sandboxes. Scale to **Builder ($29/mo)** for 8-worker swarms + 50 ms merges, or **Pro** for 16-worker swarms:

```bash
pip install chronovm
```

Run Cookbook #9 ([examples/pydantic-ai-swarm/swarm_pydantic_ai.py](https://github.com/apenugon/chronovm/blob/main/examples/pydantic-ai-swarm/swarm_pydantic_ai.py)) immediately with zero signup (`--dry-run`) or live with `CHRONOVM_API_KEY`:

```python
import os
from chronovm.client import ChronoVMClient

cvm = ChronoVMClient(base_url="https://chronovm.com", api_key=os.environ["CHRONOVM_API_KEY"])

# 1. Sub-millisecond Tier 0 Wasm policy check
cvm.wasm_run(module="json_transform", input_data={"workers": 3, "cap_usd": 0.50})

# 2. 2.75 ms 4-vCPU SMP fork + per-worker hard spend caps
base = cvm.create_sandbox(template="smp-4vcpu")
tok = cvm.create_proxy_token(
    label="backend-agent",
    spend_cap_usd=0.50,
    allowed_models="claude-sonnet-4-6",
    vm_id=base.vm_id,
)

# 3. Parallel fan-out + 50 ms 3-way Merkle merge
merged = cvm.swarm_run(
    base_vm=base.vm_id,
    mode="merge",
    tasks=[
        {"name": "backend-agent", "cmd": "pytest tests/api -q"},
        {"name": "tests-agent", "cmd": "pytest tests/unit -q"},
        {"name": "security-agent", "cmd": "ruff check src/"},
    ],
)

# 4. $0/hr ChronoGate HITL freeze before deploy + live downscale
gate = cvm.gate_propose(
    action_type="deploy_merged_pr",
    resource_id=f"swarm:{base.vm_id}",
    params={"workers": 3},
    vm_id=base.vm_id,
)
cvm.scale_sandbox(base.vm_id, vcpus=1, mem_mib=2048)
base.sleep()
```

---

## 4. Monthly Swarm ROI: ChronoVM Pro vs Always-On 4-vCPU Cloud

Solo devs and small swarms (up to 8 workers) can start on **Builder ($29/mo, includes $30/mo credit, 8 concurrent sandboxes)** — [chronovm.com/builder](https://chronovm.com/builder) — before graduating to Pro:

| Workload (8 min avg active run) | Active Worker-Hrs/mo | ChronoVM Pro (`$149/mo` w/ `$150` credit) | Unshared 4-vCPU Cloud (`$0.2016/hr`) | Monthly Savings |
|---|---|---|---|---|
| **8 workers × 25 runs/day** | `800 hrs` | **`$149.00/mo`** (100% covered by credit) | `$161.28/mo` | `$12.28/mo` (`7.6%`) |
| **16 workers × 50 runs/day** | `3,200 hrs` | **`$149.00/mo`** (100% covered by credit) | `$645.12/mo` | **`$496.12/mo` (`76.9%`)** |
| **32 workers × 50 runs/day** | `6,400 hrs` | **`$149.00/mo`** (100% covered by credit) | `$1,290.24/mo` | **`$1,141.24/mo` (`88.5%`)** |
| **64 workers × 100 runs/day** | `25,600 hrs` | **`$383.00/mo`** | `$5,160.96/mo` | **`$4,777.96/mo` (`92.6%`)** |

---

## 5. Start in 30 Seconds

- **Zero-signup dry run:** `PYTHONPATH=sdk/python python3 examples/pydantic-ai-swarm/swarm_pydantic_ai.py --dry-run`
- **Verified benchmarks (AWS us-east-1, 2026-12-30):** **#1 worldwide OCI Boot TTI (ubuntu:24.04) — 99.80+** (`22–26 ms` warm, beats Kedge `99.79`) · **#1 worldwide Burst TTI-10 — 99.93** (`41.4 ms` med, `45.3 ms` wall) · **#1 worldwide Burst Survival (5×, 60 s idle) — 99.99** (100% alive, 7.1 ms median wake, beats Styne `99.92`) · **#1 worldwide FS-IO `fsync` durable SQLite — 96.13** (309.3 ms) · 28/28 Live Conformance PASS → [chronovm.com/docs/benchmarks](https://chronovm.com/docs/benchmarks)
- **1-click GitHub OAuth Free Start ($0/mo, $5 credit, no card):** [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register)
- **Builder tier for solo & small swarms (`$29/mo` with `$30/mo` credit):** [chronovm.com/builder](https://chronovm.com/builder)
- **Direct Pro checkout (`$149/mo` with `$150/mo` credit):** [chronovm.com/pro](https://chronovm.com/pro)
- **Connect via MCP (1 command):** `claude mcp add --transport http chronovm https://chronovm.com/mcp`
- **Security & Open Proofs:** [chronovm.com/docs/security](https://chronovm.com/docs/security) · [chronovm.com/docs/proofs](https://chronovm.com/docs/proofs)

**Public Third-Party Proof (Microsoft GitHub-Hosted):** [Run #52901973839](https://github.com/apenugon/chronovm/actions/runs/52901973839) — 12.47 ms median single sandbox TTI (5/5 PASS), 29.98 ms 10x concurrent burst TTI (10/10 PASS), 7.44 ms Merkle CoW checkpoint + 11.45 ms live CoW fork, 32-vCPU SMP burst in 42.59 ms, 7/7 conformance PASS.

**Founding Swarm Partners Program:** Builders, researchers, and creators running parallel agent swarms can request **$500 free Pro credits** at [chronovm.com/partners](https://chronovm.com/partners).
