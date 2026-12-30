# Using ChronoVM with Hugging Face `smolagents` (2026)

Run Hugging Face **`smolagents`** (`CodeAgent` and `ToolCallingAgent` swarms) inside hardware-isolated **Linux 6.12 KVM microVMs** on bare-metal AMD EPYC Zen 5 — replacing slow container/E2B cold starts with **19.04 ms public Single TTI**, **16.07 ms live Merkle CoW forks**, **32-vCPU elastic burst**, and **$0.00/hr idle freeze**.

> **Verified Public Proof ([GitHub Actions Run #52823652667](https://github.com/apenugon/chronovm/actions/runs/52823652667)):** `19.04 ms` Single TTI (`5/5`) · `51.69 ms` `10×` Concurrent Burst (`10/10`, `189.7 ms` wall) · `12.47 ms` Live Merkle CoW Checkpoint · `16.07 ms` Live CoW Fork (`6/6` Conformance & Isolation PASS) · `nproc=32` in `60.53 ms`.

---

## Option 1: Zero-Install Remote MCP (`MCPClient` in `smolagents`)

ChronoVM exposes a hosted Streamable HTTP MCP server (`https://chronovm.com/mcp`) with 15 annotated tools, 5 prompts, and 27 live resources. Connect it directly to `smolagents.MCPClient`:

```python
from __future__ import annotations

import os
from smolagents import CodeAgent, InferenceClientModel, MCPClient

mcp_params = {
    "url": "https://chronovm.com/mcp",
    "transport": "streamable-http",
    "headers": {"Authorization": f"Bearer {os.environ['CHRONOVM_API_KEY']}"},
}

with MCPClient(mcp_params) as chronovm_tools:
    agent = CodeAgent(
        tools=chronovm_tools,
        model=InferenceClientModel(),
    )
    result = agent.run(
        "Fork 4 parallel Linux sandboxes, run independent data checks in each, "
        "and return a unified summary."
    )
    print(result)
```

---

## Option 2: Dedicated Hardware KVM `Tool` via `pip install chronovm`

Grab a free `$5` API key in 5 seconds via 1-click GitHub OAuth: **[chronovm.com/edge/auth/github/start](https://chronovm.com/edge/auth/github/start)** (or claim Free Pro + `$500` credits at **[chronovm.com/partners](https://chronovm.com/partners)**).

```bash
pip install chronovm smolagents
export CHRONOVM_API_KEY="cvm_..."
```

```python
from __future__ import annotations

import os
from chronovm import ChronoVMClient
from smolagents import CodeAgent, InferenceClientModel, tool

_client = ChronoVMClient(
    base_url="https://chronovm.com",
    api_key=os.environ["CHRONOVM_API_KEY"],
)


@tool
def run_in_kvm_microvm(python_code: str) -> str:
    """Execute untrusted Python code inside a fresh hardware-isolated Linux 6.12 KVM microVM.

    Args:
        python_code: Python source code to execute safely in an ephemeral microVM.
    """
    sbx = _client.create_sandbox(template="base")
    vm_id = str(sbx["vm_id"])
    try:
        res = _client.exec_cmd(vm_id, f"python3 -c {python_code!r}")
        return str(res.get("stdout", ""))
    finally:
        _client.stop_sandbox(vm_id)


agent = CodeAgent(tools=[run_in_kvm_microvm], model=InferenceClientModel())
print(agent.run("Use run_in_kvm_microvm to compute the first 20 Fibonacci numbers and print their sum."))
```

---

## Why `smolagents` Builders Switch from E2B / Docker to ChronoVM

| Capability | ChronoVM (Bare-Metal Zen 5 KVM) | E2B / Modal / Local Docker |
|---|---|---|
| **Public Single TTI** | **`19.04 ms` median** (GitHub-hosted `#52823652667`) | `150–1,000+ ms` |
| **Live Memory+Disk Fork (`CodeAgent` Best-of-N)** | **`16.07 ms` public** / `2.75 ms` host | Cold reboot / disk snapshot |
| **Hardware Kernel Isolation** | **Dedicated Linux `6.12.20` KVM + Split-TCB proxy** | Shared kernel (Docker) / 10× slower |
| **Idle Cost During LLM Generation** | **`$0.00/hr`** (Merkle freeze, `7.1 ms` wake) | Billed while waiting on LLM |
| **Active 4-vCPU / 8 GiB Rate** | **`$0.015/hr`** (`$0.00375/vCPU-hr`) | `$0.05–$0.07+/hr` |

* **Free Starter (`$0/mo`):** `$5` credit · No card · 2 concurrent 4-vCPU KVM VMs → [Start Free with GitHub](/edge/auth/github/start)
* **Builder (`$29/mo`):** `$30/mo` credit · 8 concurrent VMs → [/builder](/builder)
* **Pro (`$149/mo`):** `$150/mo` credit · 32 concurrent VMs · 32-vCPU burst · Blackwell GPU → [/pro](/pro)

- **Runnable Cookbook #12 (`mypy --strict`, zero-dep `--dry-run` or live):** [examples/huggingface-smolagents-swarm](https://github.com/apenugon/chronovm/tree/main/examples/huggingface-smolagents-swarm)
