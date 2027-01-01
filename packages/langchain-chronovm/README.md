# `langchain-chronovm`

Community **[ChronoVM](https://chronovm.com)** sandbox backend for **[LangChain Deep Agents](https://github.com/langchain-ai/deepagents)** — hardware-isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVMs conforming to `deepagents.backends.sandbox.BaseSandbox`.

## Install

```bash
pip install langchain-chronovm
```

Mint a free **`$5.00` starter API key** (no credit card) via [1-click GitHub OAuth](https://chronovm.com/studio?tab=billing&mode=register&utm_source=pypi_langchain_chronovm), or mint an instant zero-browser `$0.25` 24-hour agent trial key via `POST https://chronovm.com/edge/v1/agent/trial`.

## Quickstart

```python
from deepagents import create_deep_agent
from langchain_chronovm import ChronoVMSandbox

with ChronoVMSandbox.create(vcpus=4, mem_mib=4096) as sandbox:
    agent = create_deep_agent(
        model="anthropic:claude-sonnet-4-5-20250929",
        backend=sandbox,
    )
    result = agent.invoke(
        {"messages": [{"role": "user", "content": "Run pytest and summarize failures."}]}
    )
```

## Capabilities

- **Full `BaseSandbox` (`SandboxBackendProtocol`) compliance:** Implements `id`, `execute()`, `upload_files()`, and `download_files()` — inheriting `read`, `write`, `edit`, `ls_info`, `grep_raw`, and `glob_info` out of the box.
- **Bare-metal AMD Zen 5 KVM microVMs:** `12.47 ms` median public TTI, `29.98 ms` `10×` burst, live zero-reboot `scale(vcpus=..., mem_mib=...)` up to `32 vCPU / 64 GiB`, and `$0.00/hr` memory-preserving `sleep()` / `wake()`.
- **Strictly typed (`mypy --strict`, PEP 561 `py.typed`)** and zero extra dependencies beyond `deepagents` and `chronovm`.

## Links

- LangChain & LangGraph Integration Guide: https://chronovm.com/docs/langchain
- Reproducible Benchmarks: https://chronovm.com/docs/benchmarks
- Source: https://github.com/apenugon/chronovm/tree/main/packages/langchain-chronovm
- Free Starter (`$5` credit): https://chronovm.com/studio?tab=billing&mode=register&utm_source=pypi_langchain_chronovm
