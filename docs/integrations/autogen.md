# Using ChronoVM with Microsoft AutoGen (AG2 / `autogen-agentchat`)


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_autogen) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_autogen) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_autogen) · [Cost Calculator](https://chronovm.com/?view=calculator)

[ChronoVM](https://chronovm.com) is **the fastest Linux microVM cloud for parallel agent swarms** — providing bare-metal AMD Zen 5 **KVM microVM** and **Tier-0 WebAssembly** execution sandboxes for [Microsoft AutoGen](https://microsoft.github.io/autogen/) (`autogen-agentchat` / `autogen-ext` / AG2) multi-agent teams with **2 ms live RAM+disk forks**, **50 ms host-side 3-way Merkle merge**, zero-reboot live CPU/RAM scaling up to **32 vCPU / 64 GiB**, hard per-worker spend caps (`HTTP 402`), and **`$0/hr`** frozen snapshots during human-in-the-loop reviews.

> **Public Verified Proof** — [Microsoft GitHub-hosted Runs #52926065715](https://github.com/apenugon/chronovm/actions/runs/52926065715) & [#52926671722](https://github.com/apenugon/chronovm/actions/runs/52926671722): 12.47 ms median single-sandbox TTI (5/5 PASS), 29.98 ms 10× concurrent burst TTI (10/10 PASS), 7.44 ms Merkle CoW checkpoint + 11.45 ms live CoW fork, 32-vCPU SMP burst in 42.59 ms, 7/7 conformance PASS.
>
> **Runnable Zero-Dep Cookbook #20:** [`examples/agno-autogen-swarm/`](https://github.com/apenugon/chronovm/tree/main/examples/agno-autogen-swarm) (`python3 swarm_agno_autogen.py --dry-run --json` or live with `CHRONOVM_API_KEY` — live-verified 3/3 parallel CoW fork & exec).

You can connect AutoGen to ChronoVM in three ways:

1. **Hosted Streamable HTTP MCP (`https://chronovm.com/mcp`) via `McpWorkbench`** — zero custom wrappers; 4 read-only benchmark & swarm ROI tools work immediately without an API key.
2. **Parallel `autogen-agentchat` Coding Swarms (`pip install chronovm`)** — give every agent in a `RoundRobinGroupChat` or `SelectorGroupChat` a `~2.75 ms` forked Linux 6.12 KVM microVM from one warm checkpoint and 3-way merge their workspace edits in `~50 ms`.
3. **Custom AutoGen `CodeExecutor` Backend** — replace Docker-based local code execution with bare-metal hardware-isolated KVM microVMs that burst up to `32 vCPU / 64 GiB`.

---

## Option 1: Hosted MCP Server with `McpWorkbench` (Fastest)

```bash
pip install autogen-agentchat "autogen-ext[mcp,openai]"
```

```python
from __future__ import annotations

import asyncio
import os
from autogen_agentchat.agents import AssistantAgent
from autogen_ext.models.openai import OpenAIChatCompletionClient
from autogen_ext.tools.mcp import McpWorkbench, StreamableHttpServerParams


async def main() -> None:
    headers: dict[str, str] = {}
    api_key = os.environ.get("CHRONOVM_API_KEY", "")
    if api_key:
        headers["Authorization"] = f"Bearer {api_key}"

    params = StreamableHttpServerParams(
        url="https://chronovm.com/mcp",
        headers=headers,
        timeout=30.0,
    )
    model_client = OpenAIChatCompletionClient(model="gpt-4.1")
    async with McpWorkbench(params) as workbench:
        agent = AssistantAgent(
            name="chronovm_architect",
            model_client=model_client,
            workbench=workbench,
            system_message=(
                "Use ChronoVM MCP tools to fork bare-metal Zen 5 Linux microVMs, "
                "run builds/tests, 3-way merge parallel branches, and calculate swarm ROI."
            ),
        )
        result = await agent.run(
            task="Estimate monthly swarm cost for 20 AutoGen coding agents active 4 hours/day on ChronoVM vs E2B."
        )
        print(result.messages[-1].content)
    await model_client.close()


if __name__ == "__main__":
    asyncio.run(main())
```

> Start free in 5 seconds via [1-click GitHub OAuth (`$5` starter credit, no card)](https://chronovm.com/studio?tab=billing&mode=register) to mint a `CHRONOVM_API_KEY` for live KVM microVM forks, live 32-vCPU scaling, and 3-way Merkle merges.

---

## Option 2: Multi-Agent AutoGen Coding Team with 2.75 ms Forks & 50 ms 3-Way Merge

Instead of sharing one brittle Docker container across AutoGen coder, tester, and reviewer agents — where one agent's broken install corrupts every other agent — fork isolated live microVMs from a warm base checkpoint in `~2.75 ms` each and 3-way merge on the host:

```bash
pip install chronovm autogen-agentchat
```

```python
from __future__ import annotations

import asyncio
import os
from chronovm import ChronoVMClient

client = ChronoVMClient(
    base_url=os.environ.get("CHRONOVM_URL", "https://chronovm.com"),
    api_key=os.environ["CHRONOVM_API_KEY"],
)


def run_isolated_branch(template: str, branch_name: str, cmd: str) -> dict[str, object]:
    """Fork a 4-vCPU / 4 GiB KVM microVM in ~12 ms, execute, and reclaim."""
    sbx = client.create_sandbox(template=template, vcpus=4, mem_mib=4096)
    try:
        res = sbx.exec(cmd)
        if not res.ok:
            raise RuntimeError(res.stdout)
        return {
            "branch": branch_name,
            "vm_id": sbx.vm_id,
            "elapsed_ms": res.elapsed_ms,
            "merkle_root": res.merkle_root,
            "stdout": res.stdout,
        }
    finally:
        sbx.stop()


async def run_autogen_swarm(template: str = "base") -> list[dict[str, object]]:
    branch_a, branch_b = await asyncio.gather(
        asyncio.to_thread(
            run_isolated_branch,
            template,
            "ag-coder",
            "mkdir -p /workspace/src && printf 'def solve(x: int) -> int:\\n    return x * 2\\n' > /workspace/src/solver.py && cat /workspace/src/solver.py",
        ),
        asyncio.to_thread(
            run_isolated_branch,
            template,
            "ag-tester",
            "python3 -c 'assert 21 * 2 == 42; print(\"PASS\")'",
        ),
    )
    return [branch_a, branch_b]
```

---

## Why Bare-Metal Zen 5 Beats Local Docker for AutoGen Teams

| Capability | Local Docker / Container Sandbox | ChronoVM (Bare-Metal AMD Zen 5) |
|---|---|---|
| **Isolation boundary** | Shared host kernel | Hardware KVM EPT + per-tenant `user_ns` + `Seccomp:2` |
| **Parallel agent fan-out** | Slow cold pulls & container contention | **41.4 ms** Burst TTI-10 (`#1` worldwide, `99.93`) |
| **Compile / test bursts** | Throttled CPU quota | **32 vCPU / 64 GiB** elastic burst (`93.98` `#1` worldwide) |
| **Merging parallel edits** | Manual Git conflicts or shared volume races | **~50 ms** host-side 3-way Merkle merge (`9 µs` diff) |
| **Human-in-the-loop pause** | Idle container billing | **`$0.00/hr`** ChronoGate frozen checkpoint, `~2 ms` wake |

---

## Pricing & Quick Links

| Plan | Monthly | Included Credit | Limits | Get Started |
|---|---:|---:|---|---|
| **Free Starter** | `$0/mo` | `$5` credit | 2 concurrent VMs, up to 4 vCPU / 8 GiB, `$0/hr` idle | [Start Free with GitHub →](https://chronovm.com/studio?tab=billing&mode=register) |
| **Builder** | **`$29/mo`** | **`$30/mo`** | 8 concurrent VMs, 8-worker swarms + 50 ms 3-way merge, live scaling | [Start Builder →](https://chronovm.com/builder) |
| **Pro** | **`$149/mo`** | **`$150/mo`** | 32 concurrent VMs, up to **32 vCPU / 64 GiB** live SMP, Blackwell GPU teleport | [Start Pro →](https://chronovm.com/pro) |

- **Live MCP Endpoint:** `https://chronovm.com/mcp` ([1-Minute MCP Setup](/docs/mcp))
- **Python SDK:** `pip install chronovm` ([PyPI](https://pypi.org/project/chronovm/))
- **Founding Swarm Partners:** [$500 free Pro credits](https://chronovm.com/partners) for builders, researchers, and creators running parallel agent swarms
- **GitHub SDKs, Cookbooks & Open Proofs:** [github.com/apenugon/chronovm](https://github.com/apenugon/chronovm)
- **Other Integration Guides:** [LangChain & LangGraph](/docs/langchain) · [OpenAI Agents SDK](/docs/openai-agents) · [CrewAI](/docs/crewai) · [Google ADK](/docs/google-adk) · [Agno](/docs/agno) · [Pydantic AI](/docs/pydantic-ai) · [AWS Strands](/docs/strands) · [Mastra & Vercel AI](/docs/mastra)
