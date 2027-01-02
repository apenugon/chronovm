# Using ChronoVM with Hugging Face `smolagents` (2026)


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_smolagents) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_smolagents) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_smolagents) · [Cost Calculator](https://chronovm.com/?view=calculator)

Run Hugging Face **`smolagents`** (`CodeAgent` and `ToolCallingAgent` swarms) inside hardware-isolated **Linux 6.12 KVM microVMs** on bare-metal AMD EPYC Zen 5 — replacing slow container/E2B cold starts with **12.47 ms public Single TTI**, **11.45 ms live Merkle CoW forks**, **32-vCPU elastic burst**, and **$0.00/hr idle freeze**.

> **Verified Public Proof ([GitHub Actions Runs #52926065715](https://github.com/apenugon/chronovm/actions/runs/52926065715) & [#53042286215](https://github.com/apenugon/chronovm/actions/runs/53042286215)):** `12.47 ms` Single TTI (`5/5`) · `29.98 ms` `10×` Concurrent Burst (`10/10`, `142.08 ms` wall) · `7.44 ms` Live Merkle CoW Checkpoint · `11.45 ms` Live CoW Fork (`7/7` Conformance & Isolation PASS) · `nproc=32` in `42.59 ms`.
>
> **PyPI Community Package (`smolagents-chronovm==0.1.0`, Live E2E Verified with `smolagents==1.26.2`):** [`pip install smolagents-chronovm`](https://pypi.org/project/smolagents-chronovm/) — full `ChronoVMExecutor(RemotePythonExecutor)` with persistent stateful KVM REPL + `ChronoVMSandboxTool` (`217.5 ms` live E2E, `mypy --strict`, `3/3` pytest).

---

## Option 0 (Recommended): Drop-In `smolagents-chronovm` Package (`pip install smolagents-chronovm`)

Install the dedicated PyPI package (typed with `mypy --strict`, zero extra infrastructure):

```bash
pip install smolagents-chronovm
```

Mint a free **`$5.00` starter API key** (no credit card) via [1-click GitHub OAuth](https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_smolagents), or mint an instant zero-browser `$0.25` 24-hour autonomous agent trial key via:

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"smolagents-agent"}'
```

### Stateful `ChronoVMExecutor(RemotePythonExecutor)`

```python
from smolagents import FinalAnswerTool
from smolagents_chronovm import ChronoVMExecutor

with ChronoVMExecutor(additional_imports=[]) as executor:
    executor.send_tools({"final_answer": FinalAnswerTool()})
    executor.send_variables({"factor": 7})
    r1 = executor("val = factor * 6\nprint(f'computed {val}')")
    r2 = executor("final_answer(val)")
    print(r2.output, r2.is_final_answer, r1.logs.strip())
    # 42 True computed 42
```

### Standalone `ChronoVMSandboxTool` for `ToolCallingAgent`

```python
from smolagents_chronovm import ChronoVMSandboxTool

tool = ChronoVMSandboxTool()
print(tool.forward(command="uname -srm && nproc", cpus=4))
```

- **Full `RemotePythonExecutor` Contract:** Persistent stateful Unix-socket Python REPL inside bare-metal Linux 6.12 KVM, `send_tools()`, `send_variables()`, PEP-668-safe `install_packages()`, `FinalAnswerException` safe deserialization (`allow_pickle=False` default), plus live `scale(cpus=16, mem_mb=16384)` and `$0/hr` `sleep()` / `wake()`.
- **Source & Tests:** [`packages/smolagents-chronovm`](https://github.com/apenugon/chronovm/tree/main/packages/smolagents-chronovm) (`3/3` pytest + live `smolagents==1.26.2` E2E PASS).

---

## Option 1: Zero-Install Remote MCP (`MCPClient` in `smolagents`)

ChronoVM exposes a hosted Streamable HTTP MCP server (`https://chronovm.com/mcp`) with `16` annotated tools (including zero-signup `mint_agent_trial_key`), `7` prompts, and `39` live resources. Connect it directly to `smolagents.MCPClient`:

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

## Option 2: Custom Hardware KVM `Tool` via `pip install chronovm`

```bash
pip install chronovm smolagents
export CHRONOVM_API_KEY="cvm_..."
```

```python
from __future__ import annotations

import os
from chronovm.client import ChronoVMClient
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
    try:
        res = sbx.exec(f"python3 -c {python_code!r}")
        return str(res.stdout or "")
    finally:
        _client.stop_vm(sbx.vm_id)


agent = CodeAgent(tools=[run_in_kvm_microvm], model=InferenceClientModel())
print(agent.run("Use run_in_kvm_microvm to compute the first 20 Fibonacci numbers and print their sum."))
```

---

## Why `smolagents` Builders Switch from E2B / Docker to ChronoVM

| Capability | ChronoVM (Bare-Metal Zen 5 KVM) | E2B / Modal / Local Docker |
|---|---|---|
| **Public Single TTI** | **`12.47 ms` median** (GitHub-hosted `#52926065715`) | `150–1,000+ ms` |
| **Live Memory+Disk Fork (`CodeAgent` Best-of-N)** | **`11.45 ms` public** / `2.75 ms` host | Cold reboot / disk snapshot |
| **Hardware Kernel Isolation** | **Dedicated Linux `6.12.20` KVM + Split-TCB proxy** | Shared kernel (Docker) / 10× slower |
| **Idle Cost During LLM Generation** | **`$0.00/hr`** (Merkle freeze, `7.1 ms` wake) | Billed while waiting on LLM |
| **Active 4-vCPU / 8 GiB Rate** | **`$0.015/hr`** (`$0.00375/vCPU-hr`) | `$0.05–$0.07+/hr` |

- **Free Starter (`$0/mo`):** `$5` credit · No card · 2 concurrent 4-vCPU KVM VMs → [Start Free with GitHub](https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_smolagents)
- **Builder (`$29/mo`):** `$30/mo` credit · 8 concurrent VMs → [chronovm.com/builder](https://chronovm.com/builder?utm_source=docs_smolagents)
- **Pro (`$149/mo`):** `$150/mo` credit · 32 concurrent VMs · 32-vCPU burst · Blackwell GPU → [chronovm.com/pro](https://chronovm.com/pro?utm_source=docs_smolagents)
- **PyPI:** `pip install smolagents-chronovm` ([pypi.org/project/smolagents-chronovm](https://pypi.org/project/smolagents-chronovm/)) · `pip install chronovm` ([pypi.org/project/chronovm](https://pypi.org/project/chronovm/))
- **Runnable Cookbook #12 (`mypy --strict`, zero-dep `--dry-run` or live):** [examples/huggingface-smolagents-swarm](https://github.com/apenugon/chronovm/tree/main/examples/huggingface-smolagents-swarm)
