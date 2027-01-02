# Using ChronoVM with LangChain, Deep Agents & LangGraph


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_langchain) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_langchain) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_langchain) · [Cost Calculator](https://chronovm.com/?view=calculator)

[ChronoVM](https://chronovm.com) is **the fastest Linux microVM cloud for parallel agent swarms** — providing bare-metal AMD Zen 5 **KVM microVM** and **Tier-0 WebAssembly** execution sandboxes for [LangChain Deep Agents](https://github.com/langchain-ai/deepagents), [LangChain](https://python.langchain.com), and [LangGraph](https://langchain-ai.github.io/langgraph/) agents with **2 ms live RAM+disk forks**, **50 ms host-side 3-way Merkle merge**, zero-reboot live CPU/RAM scaling up to **32 vCPU / 64 GiB**, hard per-worker spend caps (`HTTP 402`), and **`$0/hr`** frozen snapshots during LangGraph `interrupt()` human approvals.

> **Public Verified Proof** — [Microsoft GitHub-hosted Runs #53042286215](https://github.com/apenugon/chronovm/actions/runs/53042286215) & [#52926065715](https://github.com/apenugon/chronovm/actions/runs/52926065715): 12.47 ms median single-sandbox TTI (5/5 PASS), 29.98 ms 10× concurrent burst TTI (10/10 PASS), 7.44 ms Merkle CoW checkpoint + 11.45 ms live CoW fork, 32-vCPU SMP burst in 42.59 ms, 7/7 conformance PASS.

You can connect LangChain Deep Agents, LangChain, and LangGraph to ChronoVM in four ways:

1. **Drop-In LangChain Deep Agents Sandbox (`pip install langchain-chronovm`)** — published PyPI `BaseSandbox` backend (`mypy --strict`, live E2E verified with `deepagents==0.7.58` against `https://chronovm.com`).
2. **Hosted Streamable HTTP MCP (`https://chronovm.com/mcp`) via `langchain-mcp-adapters`** — zero custom wrappers; 5 zero-signup tools (including `mint_agent_trial_key`) work immediately without an API key.
3. **LangGraph `Send()` Map-Reduce Swarms (`pip install chronovm`)** — fan out `N` parallel graph workers from a single live checkpoint in `~2.75 ms` each and 3-way merge their filesystem edits in `~50 ms` without Git conflicts.
4. **LangChain `BaseTool` (`ChronoVMSandboxTool`)** — drop-in sandbox tool for any `create_react_agent` or LCEL chain.

---

## Option 0: Drop-In LangChain Deep Agents Backend (`pip install langchain-chronovm`)

Install the published PyPI package ([`pypi.org/project/langchain-chronovm`](https://pypi.org/project/langchain-chronovm/)):

```bash
pip install langchain-chronovm
```

Mint a free **`$5.00` starter API key** (no credit card) at **[chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_langchain)**, or let an autonomous agent self-mint a 24h `$0.25` trial key via `POST https://chronovm.com/edge/v1/agent/trial`.

```python
from deepagents import create_deep_agent
from langchain_chronovm import ChronoVMSandbox

with ChronoVMSandbox.create(vcpus=4, mem_mib=4096) as sandbox:
    agent = create_deep_agent(
        model="anthropic:claude-sonnet-4-5-20250929",
        backend=sandbox,
    )
    result = agent.invoke(
        {"messages": [{"role": "user", "content": "Run pytest and fix any failing test."}]}
    )
```

`ChronoVMSandbox` subclasses `deepagents.backends.sandbox.BaseSandbox` (`id`, `execute`, binary chunked `upload_files`, `download_files`, plus inherited `read`, `write`, `edit`, `ls`, `grep`, `glob`) and adds ChronoVM-native `scale(vcpus=..., mem_mib=...)`, `$0/hr` `sleep()`, and `wake()`.

### TypeScript / JavaScript (`npm install langchain-chronovm`)

For LangChain.js and LangGraph.js, install the zero-dependency npm package ([`npmjs.com/package/langchain-chronovm`](https://www.npmjs.com/package/langchain-chronovm), live E2E verified in `244.6 ms`):

```bash
npm install langchain-chronovm
```

```ts
import { ChronoVMSandbox, createLangChainChronoVMTools } from 'langchain-chronovm';

const sandbox = await ChronoVMSandbox.create({
  apiKey: process.env.CHRONOVM_API_KEY,
  cpus: 4,
  memMib: 4096,
});
try {
  const res = await sandbox.execute('uname -srm && nproc');
  console.log(res.output, res.exitCode);
} finally {
  await sandbox.close();
}
```

#### LangGraph.js `Send()` Parallel CoW Swarm Runner (`packages/langgraph-chronovm`)

For zero-dependency **LangGraph.js** `ToolNode` + `Send()` parallel fan-out across isolated Linux 6.12 KVM branches (live-E2E verified in `183.5 ms` for a full 2× parallel Merkle CoW checkpoint + fork + concurrent exec + cleanup; proposed in [`langchain-ai/langgraphjs#3698`](https://github.com/langchain-ai/langgraphjs/issues/3698)):

```ts
import { createChronoVMLangGraphTools, createSwarmBranchRunner } from 'langgraph-chronovm';

const tools = createChronoVMLangGraphTools({ template: 'coding-agent', vcpus: 4 });
const runner = createSwarmBranchRunner({ template: 'coding-agent', vcpus: 4 });

// Checkpoint base VM once -> fork N isolated Linux 6.12 branches concurrently -> clean up in finally{}
const results = await runner.run({
  baseVmId,
  branches: [
    { branchId: 'patch-a', cmd: 'npm test -- --grep auth' },
    { branchId: 'patch-b', cmd: 'npm test -- --grep billing' },
  ],
});
```

Source: [`packages/langgraph-chronovm`](https://github.com/apenugon/chronovm/tree/main/packages/langgraph-chronovm) (`Apache-2.0`, zero runtime deps, `strict: true`, Node 22+ / Bun / Deno / Workers).

---

## Option 1: Hosted MCP Server with `langchain-mcp-adapters` (Fastest)

```bash
pip install langchain-mcp-adapters langgraph langchain-openai
```

```python
from __future__ import annotations

import asyncio
import os
from langchain_mcp_adapters.client import MultiServerMCPClient
from langgraph.prebuilt import create_react_agent


async def main() -> None:
    headers: dict[str, str] = {}
    api_key = os.environ.get("CHRONOVM_API_KEY", "")
    if api_key:
        headers["Authorization"] = f"Bearer {api_key}"

    client = MultiServerMCPClient(
        {
            "chronovm": {
                "transport": "streamable_http",
                "url": "https://chronovm.com/mcp",
                "headers": headers,
            }
        }
    )
    tools = await client.get_tools()
    agent = create_react_agent("openai:gpt-4.1", tools)
    result = await agent.ainvoke(
        {
            "messages": [
                (
                    "user",
                    "Use ChronoVM to estimate the monthly cost of a 16-agent LangGraph "
                    "coding swarm active 4 hours/day vs E2B and Daytona.",
                )
            ]
        }
    )
    print(result["messages"][-1].content)


if __name__ == "__main__":
    asyncio.run(main())
```

> Start free in 5 seconds via [1-click GitHub OAuth (`$5` starter credit, no card)](https://chronovm.com/studio?tab=billing&mode=register) to mint a `CHRONOVM_API_KEY` for live KVM microVM forks, live scaling, and 3-way Merkle merges.

---

## Option 2: LangGraph `Send()` Parallel Coding Swarm with 3-Way Merkle Merge

Traditional container sandboxes force every LangGraph `Send()` branch to cold-boot a fresh container and clone/install dependencies from scratch. With ChronoVM, the coordinator builds dependencies once, captures a `~4 ms` Merkle checkpoint, forks every parallel `Send()` worker in `~2.75 ms` with 95% shared RAM, and 3-way merges all worker edits on the host in `~50 ms`:

```bash
pip install chronovm langgraph
```

```python
from __future__ import annotations

import operator
import os
from typing import Annotated, TypedDict

from chronovm import ChronoVMClient
from langgraph.graph import END, START, StateGraph
from langgraph.types import Send

client = ChronoVMClient(
    base_url=os.environ.get("CHRONOVM_URL", "https://chronovm.com"),
    api_key=os.environ["CHRONOVM_API_KEY"],
)


class SwarmState(TypedDict):
    base_ckpt: str
    tasks: list[dict[str, str]]
    branch_ckpts: Annotated[list[str], operator.add]
    merged_ckpt: str


class WorkerInput(TypedDict):
    base_ckpt: str
    name: str
    cmd: str


def fan_out(state: SwarmState) -> list[Send]:
    return [
        Send("worker", {"base_ckpt": state["base_ckpt"], "name": t["name"], "cmd": t["cmd"]})
        for t in state["tasks"]
    ]


def run_worker(inp: WorkerInput) -> dict[str, list[str]]:
    sbx = client.create_sandbox(template=inp["base_ckpt"], vcpus=4, mem_mib=4096)
    try:
        res = sbx.exec(inp["cmd"])
        return {"branch_ckpts": [f"{inp['name']}:{res.merkle_root or sbx.vm_id}"]}
    finally:
        sbx.stop()


def merge_branches(state: SwarmState) -> dict[str, str]:
    summary = client.swarm_run(
        tasks=[{"name": t["name"], "tier": "kvm", "cmd": t["cmd"]} for t in state["tasks"]],
        mode="merge",
    )
    return {"merged_ckpt": str(summary.get("merged_ckpt", "lg-merged-head"))}


builder = StateGraph(SwarmState)
builder.add_node("worker", run_worker)
builder.add_node("merge", merge_branches)
builder.add_conditional_edges(START, fan_out, ["worker"])
builder.add_edge("worker", "merge")
builder.add_edge("merge", END)
graph = builder.compile()
```

### Zero-Cost LangGraph `interrupt()` Human-in-the-Loop Approvals

When a LangGraph workflow pauses at `interrupt()` waiting hours for human approval before deploying or touching production ERP/billing data, checkpoint the live microVM in `~4 ms` and stop it — frozen RAM + disk checkpoints cost **`$0.00/hr`**, and resume exact process memory in `~2 ms` once the human approves.

---

## Option 3: Drop-In LangChain `BaseTool` with Live 32-vCPU Scaling

```python
from __future__ import annotations

import os
from chronovm import ChronoVMClient
from langchain_core.tools import tool


@tool
def run_in_chronovm(cmd: str, burst_cpus: int = 4) -> str:
    """Execute shell code inside an isolated bare-metal Zen 5 Linux 6.12 KVM microVM."""
    client = ChronoVMClient(
        base_url=os.environ.get("CHRONOVM_URL", "https://chronovm.com"),
        api_key=os.environ["CHRONOVM_API_KEY"],
    )
    sbx = client.create_sandbox(template="base", vcpus=burst_cpus, mem_mib=4096)
    try:
        res = sbx.exec(cmd)
        return res.stdout
    finally:
        sbx.stop()
```

---

## Why Bare-Metal Zen 5 Matters for LangGraph Swarms

| Benchmark (AWS Bare-Metal AMD Zen 5) | ChronoVM | Why it matters for LangGraph |
|---|---:|---|
| **Burst TTI-10** | **99.93 (#1)** | Instant `Send()` parallel fan-out with zero cold-start queue |
| **CPU-Burst (32 vCPU)** | **93.98 (#1)** | Fast `cargo`/`pytest`/`tsc` tool steps without container throttling |
| **FS-IO (`fsync`)** | **96.13 (#1)** | Rapid repo checkouts, SQLite tests & package installs |
| **AWS DAX** | **32.08 s (#1)** | Full monorepo build/test loops in half the wall-clock time |
| **Idle / `interrupt()` Cost** | **`$0.00/hr`** | Pause graphs for hours with zero idle VM billing |

---

## Pricing & Quick Links

| Plan | Monthly | Included Credit | Limits | Get Started |
|---|---:|---:|---|---|
| **Free Starter** | `$0/mo` | `$5` credit | 2 concurrent VMs, up to 4 vCPU / 8 GiB, `$0/hr` idle | [Start Free with GitHub →](https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_langchain) |
| **Builder** | **`$29/mo`** | **`$30/mo`** | 8 concurrent VMs, 8-worker swarms + 50 ms 3-way merge, live scaling | [Start Builder →](https://chronovm.com/builder) |
| **Pro** | **`$149/mo`** | **`$150/mo`** | 32 concurrent VMs, up to **32 vCPU / 64 GiB** live SMP, Blackwell GPU teleport | [Start Pro →](https://chronovm.com/pro) |

- **Live MCP Endpoint:** `https://chronovm.com/mcp` ([1-Minute MCP Setup](/docs/mcp))
- **Python SDK:** `pip install chronovm` ([PyPI](https://pypi.org/project/chronovm/))
- **Founding Swarm Partners:** [$500 free Pro credits](https://chronovm.com/partners) for builders, researchers, and creators running parallel agent swarms
- **GitHub SDKs, Cookbooks & Open Proofs:** [github.com/apenugon/chronovm](https://github.com/apenugon/chronovm)
- **Other Integration Guides:** [CrewAI](/docs/crewai) · [Google ADK](/docs/google-adk) · [Agno](/docs/agno) · [Pydantic AI](/docs/pydantic-ai) · [AWS Strands](/docs/strands) · [Mastra & Vercel AI](/docs/mastra)
