# Using ChronoVM with LlamaIndex Workflows & DSPy Agent Swarms (2026)

Give **LlamaIndex Workflows** (`AgentWorkflow`, research pipelines, RAG data synthesis) and **DSPy** optimization/evaluation loops hardware-isolated **Linux 6.12 KVM microVMs** on bare-metal AMD EPYC Zen 5 — booting in **12.47 ms**, live-forking state in **11.45 ms**, executing Tier-0 Wasm validators in **<0.5 ms**, and freezing at **$0.00/hr** while waiting on LLM APIs.

> **Verified Public Proof ([GitHub Actions Run #52901973839](https://github.com/apenugon/chronovm/actions/runs/52901973839)):** `12.47 ms` Single TTI (`5/5`) · `29.98 ms` `10×` Concurrent Burst (`10/10`, `145.29 ms` wall) · `7.44 ms` Live Merkle CoW Checkpoint · `11.45 ms` Live CoW Fork (`6/6` Conformance & Isolation PASS) · `nproc=32` in `42.59 ms`.

---

## Option 1: LlamaIndex `BasicMCPClient` + `McpToolSpec` (Zero-Install Remote HTTP)

Connect LlamaIndex directly to ChronoVM's hosted Streamable HTTP MCP server (`https://chronovm.com/mcp` — 15 annotated tools, 5 prompts, 29 live resources):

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

## Option 2: Parallel DSPy Eval / Optimization Swarms (`pip install chronovm`)

DSPy optimizers (`MIPROv2`, `GEPA`, `BootstrapFewShot`) evaluate dozens of candidate programs concurrently. Warm your dataset/dependencies **once**, checkpoint in **12.5 ms**, and **fork 10–32 isolated KVM microVMs in 16 ms** so candidate code never mutates host state or leaks credentials:

```bash
pip install chronovm dspy
export CHRONOVM_API_KEY="cvm_..."
```

```python
from __future__ import annotations

import os
from chronovm import ChronoVMClient

client = ChronoVMClient(
    base_url="https://chronovm.com",
    api_key=os.environ["CHRONOVM_API_KEY"],
)


def sandboxed_metric(ckpt_id: str, candidate_script: str) -> float:
    sbx = client.create_sandbox(template=ckpt_id)
    vm_id = str(sbx["vm_id"])
    try:
        res = client.exec_cmd(vm_id, f"python3 -c {candidate_script!r}")
        daemon = res.get("daemon", {})
        return 1.0 if int(daemon.get("exit_code", 1)) == 0 else 0.0
    finally:
        client.stop_sandbox(vm_id)
```

---

## Pricing for Research, Workflow & Eval Swarms

* **Free Starter (`$0/mo`):** `$5` credit · No card · 2 concurrent 4-vCPU KVM VMs → [Start Free with GitHub](/edge/auth/github/start)
* **Builder (`$29/mo`):** `$30/mo` credit · 8 concurrent VMs · 8-worker swarms → [/builder](/builder)
* **Pro (`$149/mo`):** `$150/mo` credit · 32 concurrent VMs · 32-vCPU burst · Blackwell GPU → [/pro](/pro)
* **Founding Swarm Partner:** Free Pro (6 mo) + `$500` credits → [/partners](/partners)

- **Runnable Cookbook #15 (`mypy --strict`, zero-dep `--dry-run` or live):** [examples/llamaindex-dspy-swarm](https://github.com/apenugon/chronovm/tree/main/examples/llamaindex-dspy-swarm)
