# Using ChronoVM with OpenAI Agents SDK


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_openai_agents) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_openai_agents) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_openai_agents) · [Cost Calculator](https://chronovm.com/?view=calculator)

[ChronoVM](https://chronovm.com) is **the fastest Linux microVM cloud for parallel agent swarms** — providing bare-metal AMD Zen 5 **KVM microVM** and **Tier-0 WebAssembly** execution sandboxes for the [OpenAI Agents SDK](https://openai.github.io/openai-agents-python/) with **2 ms live RAM+disk forks**, **50 ms host-side 3-way Merkle merge**, zero-reboot live CPU/RAM scaling up to **32 vCPU / 64 GiB**, hard per-worker spend caps (`HTTP 402`), and **`$0/hr`** frozen snapshots for human-in-the-loop approvals.

> **Public Verified Proof** — [Microsoft GitHub-hosted Runs #52926065715](https://github.com/apenugon/chronovm/actions/runs/52926065715) & [#53042286215](https://github.com/apenugon/chronovm/actions/runs/53042286215): 12.47 ms median single-sandbox TTI (5/5 PASS), 29.98 ms 10× concurrent burst TTI (10/10 PASS), 7.44 ms Merkle CoW checkpoint + 11.45 ms live CoW fork, 32-vCPU SMP burst in 42.59 ms, 1.23 ms SQLite `fsync` (162,601 commits/s), 7/7 conformance PASS.
>
> **Dedicated TypeScript Package (`openai-agents-chronovm@0.1.0`, Zero Runtime Dependencies, Live E2E Verified in `261.7 ms`):** [`npm install openai-agents-chronovm`](https://www.npmjs.com/package/openai-agents-chronovm) — strict `@openai/agents` `FunctionTool` bundle (`createOpenAIAgentsTools`) + `ChronoVMSandboxClient`.
>
> **Python External Sandbox Provider Ready (`chronovm==0.4.10`):** `chronovm.adapters.ChronoVMSandboxClient` implements the OpenAI Agents SDK external provider lifecycle (`create` / `resume` / `delete` / `persist_workspace` / `hydrate_workspace` / credential-free `ChronoVMSandboxSessionState`) with zero transitive dependencies.
>
> **Start in 5 Seconds:** [Free $5 Starter Key (GitHub OAuth)](https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_openai_agents) · [Add to Claude](https://claude.ai/customize/connectors?modal=add-custom-connector&connectorName=ChronoVM&connectorUrl=https%3A%2F%2Fchronovm.com%2Fmcp) · [Add to Cursor](https://cursor.com/en/install-mcp?name=chronovm&config=eyJ1cmwiOiJodHRwczovL2Nocm9ub3ZtLmNvbS9tY3AifQ%3D%3D) · [Builder ($29/mo)](https://chronovm.com/builder?utm_source=docs_openai_agents) · [Pro ($149/mo)](https://chronovm.com/pro?utm_source=docs_openai_agents)

You can connect the OpenAI Agents SDK (TypeScript or Python) to ChronoVM in four ways:

1. **TypeScript `@openai/agents` Package (`npm install openai-agents-chronovm`) — Recommended for JS/TS:** Zero-dependency `createOpenAIAgentsTools()` (7 strict `FunctionTool` definitions) + `ChronoVMSandboxClient` (`261.7 ms` live E2E verified).
2. **Hosted Streamable HTTP MCP (`https://chronovm.com/mcp`) via `MCPServerStreamableHttp`** — zero custom wrappers; 5 zero-signup tools (including `mint_agent_trial_key`) work immediately without an API key.
3. **Parallel Multi-Agent Swarms (`asyncio.gather` + `pip install chronovm`)** — fan out `N` OpenAI `Agent` workers onto `~2.75 ms` forked microVMs from one warm checkpoint and 3-way merge their workspace edits in `~50 ms`.
4. **Python External Sandbox Provider (`chronovm.adapters.ChronoVMSandboxClient`)** — implements the official OpenAI Agents SDK custom sandbox provider contract.

---

## Option 0 (TypeScript `@openai/agents`): Drop-In `openai-agents-chronovm` Package

Install the zero-dependency npm package (Node 20+ native `fetch`, strict `.d.ts` types):

```bash
npm install openai-agents-chronovm
```

Mint a free **`$5.00` starter API key** (no credit card) via [1-click GitHub OAuth](https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_openai_agents), or mint an instant zero-browser `$0.25` 24-hour autonomous agent trial key via:

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"openai-agents-worker"}'
```

Pass `createOpenAIAgentsTools()` straight into `@openai/agents`:

```ts
import { Agent, run } from '@openai/agents';
import { createOpenAIAgentsTools } from 'openai-agents-chronovm';

const agent = new Agent({
  name: 'ChronoVM Swarm Engineer',
  instructions: 'Use ChronoVM Linux 6.12 KVM microVMs to execute and verify code safely.',
  tools: createOpenAIAgentsTools({
    apiKey: process.env.CHRONOVM_API_KEY,
    defaultCpus: 4,
    defaultMemMib: 4096,
  }),
});

const result = await run(
  agent,
  'Run `uname -srm && nproc` inside a fresh ChronoVM microVM and report the kernel and CPU threads.',
);
console.log(result.finalOutput);
```

- **Source & Tests:** [`packages/openai-agents-chronovm`](https://github.com/apenugon/chronovm/tree/main/packages/openai-agents-chronovm) (`tsc --strict`, `2/2` `node:test`, live E2E PASS in `261.7 ms`).

---

## Option 1: Hosted MCP Server with `MCPServerStreamableHttp` (Fastest)

```bash
pip install openai-agents
```

```python
from __future__ import annotations

import asyncio
import os
from agents import Agent, Runner
from agents.mcp import MCPServerStreamableHttp


async def main() -> None:
    headers: dict[str, str] = {}
    api_key = os.environ.get("CHRONOVM_API_KEY", "")
    if api_key:
        headers["Authorization"] = f"Bearer {api_key}"

    async with MCPServerStreamableHttp(
        name="ChronoVM",
        params={
            "url": "https://chronovm.com/mcp",
            "headers": headers,
        },
        cache_tools_list=True,
    ) as chronovm_mcp:
        agent = Agent(
            name="Swarm Architect",
            instructions=(
                "Use ChronoVM MCP tools to fork bare-metal Zen 5 Linux microVMs, "
                "run builds/tests, 3-way merge parallel branches, and estimate swarm ROI."
            ),
            mcp_servers=[chronovm_mcp],
        )
        result = await Runner.run(
            agent,
            "Estimate the monthly cost of a 20-agent coding swarm active 4 hours/day on ChronoVM vs E2B.",
        )
        print(result.final_output)


if __name__ == "__main__":
    asyncio.run(main())
```

> Start free in 5 seconds via [1-click GitHub OAuth (`$5` starter credit, no card)](https://chronovm.com/studio?tab=billing&mode=register) to mint a `CHRONOVM_API_KEY` for live KVM microVMs, live scaling, and 3-way Merkle merges.

---

## Option 2: Parallel OpenAI Agents Coding Swarm + 50 ms 3-Way Merkle Merge

Fan out parallel OpenAI specialist agents (e.g., backend engineer + test writer + security reviewer) onto live `~2.75 ms` forked microVMs sharing 95% of RAM, then merge their edits on the host without Git conflicts:

```bash
pip install chronovm openai-agents
```

```python
from __future__ import annotations

import asyncio
import os
from agents import Agent, Runner, function_tool
from chronovm import ChronoVMClient

client = ChronoVMClient(
    base_url=os.environ.get("CHRONOVM_URL", "https://chronovm.com"),
    api_key=os.environ["CHRONOVM_API_KEY"],
)


def make_vm_tool(sbx: object) -> object:
    @function_tool
    def run_shell(cmd: str) -> str:
        """Run a shell command inside this agent's dedicated Linux 6.12 KVM microVM."""
        res = sbx.exec(cmd)  # type: ignore[attr-defined]
        return res.stdout

    return run_shell


async def run_parallel_swarm(template: str = "base") -> dict[str, str]:
    vm_a = client.create_sandbox(template=template, vcpus=4, mem_mib=4096)
    vm_b = client.create_sandbox(template=template, vcpus=4, mem_mib=4096)
    try:
        backend_agent = Agent(
            name="Backend Engineer",
            instructions="Implement /workspace/src/auth.py using run_shell.",
            tools=[make_vm_tool(vm_a)],
        )
        qa_agent = Agent(
            name="QA Engineer",
            instructions="Write pytest tests in /workspace/tests/test_auth.py using run_shell.",
            tools=[make_vm_tool(vm_b)],
        )
        res_a, res_b = await asyncio.gather(
            Runner.run(backend_agent, "Add token verification helper to /workspace/src/auth.py"),
            Runner.run(qa_agent, "Add unit tests in /workspace/tests/test_auth.py"),
        )
        return {
            "backend": str(res_a.final_output),
            "qa": str(res_b.final_output),
            "merkle_a": vm_a.exec("sha256sum /workspace/src/auth.py 2>/dev/null || true").merkle_root,
            "merkle_b": vm_b.exec("sha256sum /workspace/tests/test_auth.py 2>/dev/null || true").merkle_root,
        }
    finally:
        vm_a.stop()
        vm_b.stop()
```

---

## Option 3: External Sandbox Provider (`ChronoVMSandboxClient`)

Following the [OpenAI Agents SDK external sandbox provider contract](https://github.com/openai/openai-agents-python/blob/main/docs/sandbox/custom-providers.md), `chronovm.adapters.ChronoVMSandboxClient` provides a zero-dependency runtime client with typed options (`ChronoVMSandboxClientOptions`), credential-free JSON session state (`ChronoVMSandboxSessionState`), path-traversal-guarded `read`/`write`, live Merkle CoW `persist_workspace()` / `resume()`, and idempotent `delete()`:

```python
import os
from chronovm.adapters import (
    ChronoVMSandboxClient,
    ChronoVMSandboxClientOptions,
)

client = ChronoVMSandboxClient(
    base_url="https://chronovm.com",
    api_key=os.environ["CHRONOVM_API_KEY"],
)
session = client.create(ChronoVMSandboxClientOptions(vcpus=4, memory_mb=2048))
try:
    session.write("probe.txt", "isolated-zen5")
    ckpt_id = session.persist_workspace()  # 7.44 ms Merkle CoW checkpoint
    saved_json = session.state.to_json()   # Zero credentials stored in state

    # Resume or fork into a fresh microVM from serialized state
    restored_state = client.deserialize_session_state(saved_json)
    resumed = client.resume(restored_state)
    try:
        assert resumed.read("probe.txt") == "isolated-zen5"
    finally:
        client.delete(resumed)
finally:
    client.delete(session)
```

---

## Option 4: Spend-Capped Guardrails & `$0/hr` Human-in-the-Loop Freeze

- **Hard per-worker spend caps (`HTTP 402`):** Mint revocable `cvm_wrk_*` proxy tokens with strict USD budgets and model allowlists so a runaway agent loop can never blow past your budget.
- **`$0/hr` HITL approvals:** Before executing destructive migrations or billing API calls, freeze the live VM checkpoint (`~4 ms`) and stop it (`$0.00/hr` idle). Resume exact live RAM & open processes in `~2 ms` after human sign-off.
- **Zero-reboot 32-vCPU burst:** Scale a running sandbox from `1 vCPU / 2 GiB` up to `32 vCPU / 64 GiB` during `cargo`/`pytest`/`tsc` steps and shrink back with `virtio-balloon` (`MADV_DONTNEED`) without losing state.

---

## Pricing & Quick Links

| Plan | Monthly | Included Credit | Limits | Get Started |
|---|---:|---:|---|---|
| **Free Starter** | `$0/mo` | `$5` credit | 2 concurrent VMs, up to 4 vCPU / 8 GiB, `$0/hr` idle | [Start Free with GitHub →](https://chronovm.com/studio?tab=billing&mode=register) |
| **Builder** | **`$29/mo`** | **`$30/mo`** | 8 concurrent VMs, 8-worker swarms + 50 ms 3-way merge, live scaling | [Start Builder →](https://chronovm.com/builder) |
| **Pro** | **`$149/mo`** | **`$150/mo`** | 32 concurrent VMs, up to **32 vCPU / 64 GiB** live SMP, Blackwell GPU teleport | [Start Pro →](https://chronovm.com/pro) |

- **Live MCP Endpoint:** `https://chronovm.com/mcp` ([1-Minute MCP Setup](/docs/mcp))
- **Packages:** `npm install openai-agents-chronovm` ([npm](https://www.npmjs.com/package/openai-agents-chronovm)) · `pip install chronovm` ([PyPI](https://pypi.org/project/chronovm/))
- **Founding Swarm Partners:** [$500 free Pro credits](https://chronovm.com/partners) for builders, researchers, and creators running parallel agent swarms
- **GitHub SDKs, Cookbooks & Open Proofs:** [github.com/apenugon/chronovm](https://github.com/apenugon/chronovm)
- **Other Integration Guides:** [LangChain & LangGraph](/docs/langchain) · [CrewAI](/docs/crewai) · [Google ADK](/docs/google-adk) · [Agno](/docs/agno) · [Pydantic AI](/docs/pydantic-ai) · [AWS Strands](/docs/strands) · [Mastra & Vercel AI](/docs/mastra)
