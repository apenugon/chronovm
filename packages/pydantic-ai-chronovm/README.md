# `pydantic-ai-chronovm`

Community **[Pydantic AI](https://ai.pydantic.dev/)** `FunctionToolset` integration for **[ChronoVM](https://chronovm.com)** — hardware-isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVMs for Pydantic AI agents and parallel swarms.

## Install

```bash
pip install pydantic-ai-chronovm
```

Mint a free **`$5.00` starter API key** (no credit card) via [1-click GitHub OAuth](https://chronovm.com/studio?tab=billing&mode=register&utm_source=pypi_pydantic_ai_chronovm), or mint an instant zero-browser `$0.25` 24-hour agent trial key via `POST https://chronovm.com/edge/v1/agent/trial`.

## Quickstart

```python
from pydantic_ai import Agent
from pydantic_ai_chronovm import ChronoVMToolset

agent = Agent(
    "openai:gpt-4o",
    instructions="Use ChronoVM Linux KVM microVMs to execute and verify code safely.",
    toolsets=[ChronoVMToolset()],
)

result = agent.run_sync(
    "Run `uname -srm && nproc` inside a fresh ChronoVM microVM and report the kernel and thread count."
)
print(result.output)
```

## Included Tools (`ChronoVMToolset` / `chronovm_toolset()`)

- **`chronovm_run_code`:** One-shot execution (`boot -> exec -> automatic teardown`) inside a fresh bare-metal Linux 6.12 KVM microVM (`~12.47 ms` public TTI).
- **`chronovm_create_sandbox`:** Boot a persistent hardware-isolated KVM microVM (`1–32` vCPU, up to `64 GiB` RAM).
- **`chronovm_exec`:** Execute a shell or Python command inside an existing `vm_id`.
- **`chronovm_scale`:** Zero-reboot live CPU & RAM scaling up to `32 vCPU / 64 GiB`.
- **`chronovm_sleep` & `chronovm_wake`:** `$0.00/hr` Merkle RAM+disk freeze and `~7 ms` wake.
- **`chronovm_delete_sandbox`:** Destroy a persistent microVM cleanly.

## Links

- Pydantic AI Integration Guide: https://chronovm.com/docs/pydantic-ai
- Reproducible Benchmarks: https://chronovm.com/docs/benchmarks
- Source: https://github.com/apenugon/chronovm/tree/main/packages/pydantic-ai-chronovm
- Free Starter (`$5` credit): https://chronovm.com/studio?tab=billing&mode=register&utm_source=pypi_pydantic_ai_chronovm
