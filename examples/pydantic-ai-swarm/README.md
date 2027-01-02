# Cookbook #9: PydanticAI & CrewAI Spend-Capped Multi-Agent Swarm


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=cookbook_pydantic_ai) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=cookbook_pydantic_ai) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=cookbook_pydantic_ai) · [Cost Calculator](https://chronovm.com/?view=calculator)

Run typed **PydanticAI** or **CrewAI** specialist teams (e.g. `backend-agent`, `tests-agent`, `security-agent`) inside isolated **4-vCPU / 8 GiB Linux 6.12 microVMs** with hard per-worker LLM spend caps (`cvm_wrk_*`), sub-millisecond **Tier-0 ChronoWasm** pre-flight checks, **50 ms 3-way Merkle merges**, and **`$0/hr` ChronoGate HITL freezes**.

## Why Teams Switch from Uncapped Containers to ChronoVM Pro

| Concern | Typical Container / Shared Sandbox | ChronoVM Pro (`$149/mo` w/ `$150` credit) |
|---|---|---|
| **Runaway Worker LLM Bill** | Uncapped shared API key | Per-worker `cvm_wrk_*` proxy token with hard `HTTP 402` spend cap |
| **Schema / Policy Pre-flight** | Cold container boot (~200 ms–3 s) | Tier-0 ChronoWasm (`<0.5 ms`, `$0` idle, `$0.50/1M` calls) |
| **Parallel Specialist Branches** | Separate git worktrees / manual conflict resolution | **2.75 ms** live SMP Merkle fork + **50 ms 3-way merge** |
| **Human Approval Before Deploy** | Sandbox bills while waiting for review | **ChronoGate `$0.00/hr`** full-RAM Merkle freeze |

## Run Locally (Zero Signup Required)

```bash
PYTHONPATH=sdk/python python3 examples/pydantic-ai-swarm/swarm_pydantic_ai.py --dry-run
PYTHONPATH=sdk/python python3 examples/pydantic-ai-swarm/swarm_pydantic_ai.py --dry-run --json
```

## Run Live Against `https://chronovm.com`

```bash
export CHRONOVM_API_KEY="cvm_live_..."
PYTHONPATH=sdk/python python3 examples/pydantic-ai-swarm/swarm_pydantic_ai.py --workers 3 --cap-usd 0.50
```

Get your API key or activate **Pro (`$149/mo` with `$150/mo` included compute credit)**: [chronovm.com/pro](https://chronovm.com/pro).
