# `llama-index-tools-chronovm`

Out-of-tree **[LlamaIndex](https://www.llamaindex.ai/)** `BaseToolSpec` integration for **[ChronoVM](https://chronovm.com)** — hardware-isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVM sandboxes for LlamaIndex `AgentWorkflow` and `FunctionAgent` swarms.

## Install

```bash
pip install llama-index-tools-chronovm
```

Mint a free **`$5.00` starter API key** (no credit card) via [1-click GitHub OAuth](https://chronovm.com/studio?tab=billing&mode=register&utm_source=pypi_llamaindex_chronovm), or mint an instant zero-browser `$0.25` 24-hour agent trial key via `POST https://chronovm.com/edge/v1/agent/trial`.

## Quickstart

```python
from llama_index.core.agent.workflow import FunctionAgent
from llama_index_tools_chronovm import ChronoVMToolSpec

tool_spec = ChronoVMToolSpec()  # reads CHRONOVM_API_KEY from env
agent = FunctionAgent(
    tools=tool_spec.to_tool_list(),
    llm=llm,
    system_prompt="Use ChronoVM microVMs to execute untrusted code safely.",
)
```

## Tools Exposed (`to_tool_list()`)

- `create_sandbox(template, vcpus, mem_mib)` — provisions a bare-metal Linux 6.12 KVM microVM (`~12.47 ms` public TTI)
- `exec_command(vm_id, cmd, timeout_secs)` — runs shell/Python/Playwright commands inside the isolated microVM
- `scale_sandbox(vm_id, vcpus, mem_mib)` — live zero-reboot scaling up to `32 vCPU / 64 GiB`
- `sleep_sandbox(vm_id)` / `wake_sandbox(vm_id)` — `$0.00/hr` memory-preserving freeze & millisecond wake
- `delete_sandbox(vm_id)` — stops and destroys the sandbox

## Links

- LlamaIndex & DSPy Guide: https://chronovm.com/docs/llamaindex
- Benchmarks: https://chronovm.com/docs/benchmarks
- Source: https://github.com/apenugon/chronovm/tree/main/packages/llama-index-tools-chronovm
- Free Starter (`$5` credit): https://chronovm.com/studio?tab=billing&mode=register&utm_source=pypi_llamaindex_chronovm
