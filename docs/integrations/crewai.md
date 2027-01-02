# Using ChronoVM with CrewAI


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_crewai) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_crewai) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_crewai) · [Cost Calculator](https://chronovm.com/?view=calculator)

[ChronoVM](https://chronovm.com) is **the fastest Linux microVM cloud for parallel agent swarms** — providing bare-metal AMD Zen 5 **KVM microVM** and **Tier-0 WebAssembly** execution sandboxes for [CrewAI](https://github.com/crewAIInc/crewAI) crews and multi-agent flows with sub-10 ms snapshot fork/restore, 50 ms host-side 3-way Merkle merge, zero-reboot live CPU/RAM scaling up to **32 vCPU / 64 GiB**, hard per-worker spend caps (`HTTP 402`), and `$0/hr` frozen snapshots.

> **Public Verified Proof** — [Microsoft GitHub-hosted Runs #52926065715](https://github.com/apenugon/chronovm/actions/runs/52926065715) & [#53042286215](https://github.com/apenugon/chronovm/actions/runs/53042286215): 12.47 ms median single-sandbox TTI (5/5 PASS), 29.98 ms 10× concurrent burst TTI (10/10 PASS), 7.44 ms Merkle CoW checkpoint + 11.45 ms live CoW fork, 32-vCPU SMP burst in 42.59 ms, 1.23 ms SQLite `fsync` (162,601 commits/s), 7/7 conformance PASS.
>
> **PyPI Community Package (`crewai-chronovm==0.1.0`, Live E2E Verified in `220.3 ms` with `crewai==1.15.56`):** [`pip install crewai-chronovm`](https://pypi.org/project/crewai-chronovm/) — drop-in `ChronoVMCodeInterpreterTool`, `ChronoVMSandboxTool`, and `chronovm_tools()` helper with strict Pydantic schemas and `mypy --strict` typing.
>
> **Runnable Cookbook #21 (Zero-Dep Stdlib, Live 3/3 Verified):** [`examples/crewai-google-adk-swarm/`](https://github.com/apenugon/chronovm/tree/main/examples/crewai-google-adk-swarm) — run `python3 swarm_crewai_adk.py --dry-run` (zero signup) or `--live` against `https://chronovm.com`.

You can use ChronoVM with CrewAI today in three ways:

1. **Drop-in CrewAI Package (`pip install crewai-chronovm`) — Recommended:** Pre-built `ChronoVMCodeInterpreterTool` & `ChronoVMSandboxTool` (`crewai.tools.BaseTool`) live on PyPI (`220.3 ms` live E2E verified with `crewai==1.15.56`).
2. **Hosted Streamable HTTP MCP (`MCPServerAdapter`):** Works immediately without an API key for read-only benchmark, pricing, and autonomous agent trial tools (or pass `CHRONOVM_API_KEY` for full KVM microVM execution).
3. **Direct Python SDK (`pip install chronovm`):** Build custom typed `BaseTool` subclasses for bespoke crew orchestration and 3-way merge.

---

## Option 0 (Recommended): Drop-In `crewai-chronovm` Package (`pip install crewai-chronovm`)

Install the dedicated PyPI package (typed with `mypy --strict`, zero extra infrastructure):

```bash
pip install crewai-chronovm
```

Mint a free **`$5.00` starter API key** (no credit card) via [1-click GitHub OAuth](https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_crewai), or mint an instant zero-browser `$0.25` 24-hour autonomous agent trial key via:

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"crewai-agent"}'
```

Attach `ChronoVMCodeInterpreterTool` and `ChronoVMSandboxTool` directly to any CrewAI `Agent`:

```python
from crewai import Agent, Crew, Task
from crewai_chronovm import (
    ChronoVMCodeInterpreterTool,
    ChronoVMSandboxTool,
    chronovm_tools,
)

engineer = Agent(
    role="Systems Engineer",
    goal="Execute and verify code safely inside hardware-isolated Linux 6.12 microVMs",
    backstory="Runs all builds, tests, and data pipelines inside bare-metal ChronoVM KVM sandboxes.",
    tools=chronovm_tools(),  # [ChronoVMCodeInterpreterTool(), ChronoVMSandboxTool()]
    verbose=True,
)

task = Task(
    description=(
        "Run a Python verification script inside a fresh ChronoVM Linux 6.12 KVM microVM "
        "and report the kernel version and available CPU threads."
    ),
    expected_output="Verified kernel version and CPU thread count from inside the microVM.",
    agent=engineer,
)

result = Crew(agents=[engineer], tasks=[task]).kickoff()
print(result)
```

- **`ChronoVMCodeInterpreterTool`:** One-shot execution (`boot -> exec -> automatic teardown`) inside a fresh bare-metal Linux 6.12 KVM microVM, or target a persistent `vm_id`.
- **`ChronoVMSandboxTool`:** Full lifecycle control (`create`, `exec`, live `scale` up to `32 vCPU / 64 GiB`, `$0/hr` `sleep`, `wake`, and `delete`) for multi-step CrewAI workflows.
- **Source & Tests:** [`packages/crewai-chronovm`](https://github.com/apenugon/chronovm/tree/main/packages/crewai-chronovm) (`3/3` unit tests + live `crewai==1.15.56` E2E PASS in `220.3 ms`).

---

## Option 1: Hosted MCP Server (`https://chronovm.com/mcp`)

```python
import os
from crewai import Agent, Crew, Task
from crewai_tools import MCPServerAdapter

api_key = os.environ.get("CHRONOVM_API_KEY", "")
server_params = {
    "url": "https://chronovm.com/mcp",
    "transport": "streamable-http",
    **({"headers": {"Authorization": f"Bearer {api_key}"}} if api_key else {}),
}

with MCPServerAdapter(server_params) as chronovm_tools:
    engineer = Agent(
        role="Swarm Infrastructure Engineer",
        goal="Benchmark and execute code safely in ChronoVM KVM microVMs and Tier-0 Wasm isolates",
        backstory="Specializes in parallel coding-agent swarms with verifiable receipts.",
        tools=chronovm_tools,
        verbose=True,
    )
    task = Task(
        description=(
            "Run a Tier-0 WebAssembly ERP validation check and calculate the monthly "
            "ChronoVM Builder/Pro savings for an 8-worker coding crew."
        ),
        expected_output="Verified Wasm receipt and monthly cost comparison table.",
        agent=engineer,
    )
    result = Crew(agents=[engineer], tasks=[task]).kickoff()
    print(result)
```

---

## Option 2: Typed CrewAI `BaseTool` with `chronovm` SDK (`pip install chronovm`)

```python
import os
from typing import Type
from pydantic import BaseModel, Field
from crewai.tools import BaseTool
from chronovm import ChronoVMClient


class SandboxExecInput(BaseModel):
    command: str = Field(..., description="Shell command to execute inside the Linux 6.12 microVM")
    cpus: int = Field(default=4, ge=1, le=32, description="vCPUs to allocate (1-32 on AMD Zen 5)")


class ChronoVMSandboxTool(BaseTool):
    name: str = "chronovm_sandbox_exec"
    description: str = (
        "Execute a shell command inside a fresh, hardware-isolated ChronoVM Linux 6.12 KVM microVM."
    )
    args_schema: Type[BaseModel] = SandboxExecInput

    def _run(self, command: str, cpus: int = 4) -> str:
        client = ChronoVMClient(
            base_url="https://chronovm.com",
            api_key=os.environ["CHRONOVM_API_KEY"],
        )
        vm = client.create_sandbox(template="base", cpus=cpus)
        try:
            res = vm.exec(command)
            return res.stdout or res.stderr or f"exit_code={res.exit_code}"
        finally:
            client.stop_vm(vm.vm_id)
```

---

## Why ChronoVM for CrewAI Multi-Agent Crews

- **Sub-10 ms Snapshot Forking (`2.75 ms` 4-vCPU / 8 GiB SMP):** Fork every specialist agent in your Crew from one warm repo + dependency state with 95% shared Merkle RAM.
- **50 ms Host-Side 3-Way Merge:** Reconcile parallel edits from researcher/coder/reviewer agents deterministically without Git merge conflicts.
- **Per-Worker LLM Spend Caps (`cvm_wrk_*`):** Enforce hard HTTP 402 spend budgets per CrewAI agent so runaway loops stop automatically.
- **$0.00/hr Idle Freeze:** Freeze sandboxes during LLM waits or human approval checkpoints without paying idle compute.

---

## Links & Onboarding

- **Free Starter (`$0/mo`, `$5` credit, no card):** 1-click GitHub OAuth at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_crewai) or [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register)
- **Builder (`$29/mo`, `$30` credit, 8 VMs):** [chronovm.com/builder?utm_source=docs_crewai](https://chronovm.com/builder?utm_source=docs_crewai)
- **Pro (`$149/mo`, `$150` credit, 32 VMs, up to 32 vCPU / 64 GiB live SMP + Blackwell GPU):** [chronovm.com/pro?utm_source=docs_crewai](https://chronovm.com/pro?utm_source=docs_crewai)
- **Founding Swarm Partners:** [$500 free Pro credits](https://chronovm.com/partners) for builders, researchers, and creators running parallel agent swarms
- **PyPI:** `pip install crewai-chronovm` ([pypi.org/project/crewai-chronovm](https://pypi.org/project/crewai-chronovm/)) · `pip install chronovm` ([pypi.org/project/chronovm](https://pypi.org/project/chronovm/))
- **Official MCP Registry:** `io.github.apenugon/chronovm` (`https://chronovm.com/mcp`)
