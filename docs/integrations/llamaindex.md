# Using ChronoVM with DSPy (`ChronoVMDSPyInterpreter`) & LlamaIndex Agent Swarms (2026)


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_llamaindex) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_llamaindex) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_llamaindex) · [Cost Calculator](https://chronovm.com/?view=calculator)

Give **DSPy** (`dspy.RLM`, `dspy.ProgramOfThought`, `MIPROv2`, `GEPA`) and **LlamaIndex Workflows** (`AgentWorkflow`, research pipelines, RAG data synthesis) hardware-isolated **Linux 6.12 KVM microVMs** on bare-metal AMD EPYC Zen 5 — booting in **12.47 ms**, live-forking state in **11.45 ms** (`2.75 ms` host Merkle CoW), executing Tier-0 Wasm validators in **<0.5 ms**, surviving Spot preemption via `CVMCFS01` durable checkpoints, and freezing at **$0.00/hr** while waiting on LLM APIs.

> **Live Verified (`chronovm 0.4.10` on PyPI):** `ChronoVMDSPyInterpreter` implements DSPy's `CodeInterpreter` protocol natively with **zero upstream DSPy fork** — verified `mypy --strict` (`0` errors), `17/17` unit tests PASS, and **live E2E PASS in `2.97 s` against `https://chronovm.com`** (stateful variable persistence, `variables` injection, CoW `checkpoint()` + isolated `fork()`, `SUBMIT()` → `FinalOutput`, `SyntaxError`, `CodeExecutionError`). Public GitHub-hosted proof ([Run #53016884032](https://github.com/apenugon/chronovm/actions/runs/53016884032) · [Run #52926065715](https://github.com/apenugon/chronovm/actions/runs/52926065715)): `12.47 ms` Single TTI · `29.98 ms` `10×` Burst TTI · `7.44 ms` Checkpoint · `11.45 ms` CoW Fork · `nproc=32`.

---

## Option 1: Drop-In DSPy `CodeInterpreter` (`pip install chronovm==0.4.10`)

Replace Deno/Pyodide or local `PythonInterpreter` in **`dspy.RLM`**, **`dspy.ProgramOfThought`**, or custom DSPy modules with a real hardware-isolated KVM Linux microVM — full C-extension / NumPy / shell / SQLite support, persistent state across `execute()` calls, and millisecond CoW branching:

```bash
pip install "chronovm>=0.4.10" dspy
export CHRONOVM_API_KEY="cvm_..."   # Free $5 starter key via GitHub OAuth: https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_dspy&utm_medium=docs
```

```python
from __future__ import annotations

import dspy
from chronovm.adapters import ChronoVMDSPyInterpreter

# Drop-in replacement for dspy.PythonInterpreter — works with dspy.RLM out of the box
with ChronoVMDSPyInterpreter(template="base", vcpus=4, mem_mib=4096) as interp:
    rlm = dspy.RLM("context, query -> answer", interpreter=interp)
    pred = rlm(
        context="Sales by quarter: Q1=120, Q2=155, Q3=190, Q4=240",
        query="Compute YoY Q4/Q1 growth percentage and total revenue.",
    )
    print(pred.answer)
```

### Millisecond Merkle CoW Rollout Branching for DSPy Optimizers (`MIPROv2` / `GEPA`)

Warm your dataset, packages, and Python interpreter state **once**, take a **7.44 ms Merkle CoW `checkpoint()`**, and **`fork()`** dozens of isolated candidate evaluations in parallel without duplicating RAM or mutating shared state:

```python
from __future__ import annotations

from chronovm.adapters import ChronoVMDSPyInterpreter

with ChronoVMDSPyInterpreter(template="base") as base:
    base.execute("dataset = [10, 20, 30, 40]\nimport statistics")
    ckpt_id = base.checkpoint()  # ~7.44 ms live Merkle CoW snapshot

    # Fork isolated candidate microVMs from the warm state
    with base.fork(ckpt_id) as branch_a, base.fork(ckpt_id) as branch_b:
        res_a = branch_a.execute("SUBMIT(result=statistics.mean(dataset))")
        res_b = branch_b.execute("SUBMIT(result=sum(dataset))")
        print(res_a.output, res_b.output)  # {'result': 25} {'result': 100}
```

### Key `ChronoVMDSPyInterpreter` Capabilities
* **Full `dspy.CodeInterpreter` parity:** `start()`, `execute(code, variables=...)`, `shutdown()`, context manager (`with ... as interp:`), `SUBMIT(...)` → `FinalOutput(output=...)`, typed `SyntaxError` and `CodeExecutionError` propagation.
* **Stateful across turns:** Picklable user variables persist cleanly inside the microVM across sequential `execute()` calls (filtering unpicklable callables/builtins automatically).
* **Custom DSPy `tools` injection:** Pass Python callables via `tools={...}` for structured agent tool loops.
* **Zero idle billing:** Call `interp.sleep()` (`$0.00/hr`) while waiting on LLM API calls or human review, and resume in milliseconds.

---

## Option 2: Drop-In LlamaIndex `BaseToolSpec` (`pip install llama-index-tools-chronovm`)

Install the published out-of-tree PyPI package ([`pypi.org/project/llama-index-tools-chronovm`](https://pypi.org/project/llama-index-tools-chronovm/), `mypy --strict`, live E2E verified in `240.3 ms` against `https://chronovm.com`):

```bash
pip install llama-index-tools-chronovm
export CHRONOVM_API_KEY="cvm_..."   # Free $5 key: https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_llamaindex (or zero-browser POST /edge/v1/agent/trial)
```

```python
from llama_index.core.agent.workflow import FunctionAgent
from llama_index_tools_chronovm import ChronoVMToolSpec

tool_spec = ChronoVMToolSpec()  # exposes create_sandbox, exec_command, scale_sandbox, sleep_sandbox, wake_sandbox, delete_sandbox
agent = FunctionAgent(
    tools=tool_spec.to_tool_list(),
    llm=llm,
    system_prompt="Execute untrusted code and parallel tasks inside ChronoVM KVM microVMs.",
)
```

### TypeScript / JavaScript (`npm install llamaindex-chronovm`)

For LlamaIndex.TS, install the zero-dependency npm package ([`npmjs.com/package/llamaindex-chronovm`](https://www.npmjs.com/package/llamaindex-chronovm), live E2E verified in `244.9 ms`):

```bash
npm install llamaindex-chronovm
```

```ts
import { createLlamaIndexChronoVMTools } from 'llamaindex-chronovm';

const tools = createLlamaIndexChronoVMTools({
  apiKey: process.env.CHRONOVM_API_KEY,
  defaultCpus: 4,
  defaultMemMib: 4096,
});

// Pass `tools` into LlamaIndex.TS `agent({ llm, tools })` or invoke directly:
const out = await tools[0].call({ cmd: 'uname -srm && nproc' });
console.log(out);
```

---

## Option 3: LlamaIndex `BasicMCPClient` + `McpToolSpec` (Zero-Install Remote HTTP)

Connect LlamaIndex directly to ChronoVM's hosted Streamable HTTP MCP server (`https://chronovm.com/mcp` — **16 annotated tools incl. `mint_agent_trial_key`, 7 prompts, 39 live resources**):

```python
from __future__ import annotations

import asyncio
import os
from llama_index.tools.mcp import BasicMCPClient, McpToolSpec


async def load_chronovm_tools() -> list[object]:
    mcp_client = BasicMCPClient(
        "https://chronovm.com/mcp",
        headers={"Authorization": f"Bearer {os.environ['CHRONOVM_API_KEY']}"},
    )
    tool_spec = McpToolSpec(client=mcp_client)
    tools = await tool_spec.to_tool_list_async()
    return list(tools)


if __name__ == "__main__":
    loaded = asyncio.run(load_chronovm_tools())
    print(f"Loaded {len(loaded)} live ChronoVM MCP tools")
```

---

## Pricing for Research, Workflow & Eval Swarms

* **Free Starter (`$0/mo`):** `$5` credit · No card · 2 concurrent 4-vCPU KVM VMs → [Start Free with GitHub](/studio?tab=billing&mode=register&utm_source=docs_dspy&utm_medium=docs)
* **Builder (`$29/mo`):** `$30/mo` credit · 8 concurrent VMs · 8-worker swarms → [/builder](/builder)
* **Pro (`$149/mo`):** `$150/mo` credit · 32 concurrent VMs · 32-vCPU burst · Blackwell GPU → [/pro](/pro)
* **Founding Swarm Partner:** Free Pro (6 mo) + `$500` credits → [/partners](/partners)

- **Runnable Cookbook (`mypy --strict`, zero-dep `--dry-run` or live):** [examples/llamaindex-dspy-swarm](https://github.com/apenugon/chronovm/tree/main/examples/llamaindex-dspy-swarm)
- **Adapter Source & Tests (`17/17` PASS):** [sdk/python/chronovm/adapters/dspy_interpreter.py](https://github.com/apenugon/chronovm/blob/main/sdk/python/chronovm/adapters/dspy_interpreter.py)
