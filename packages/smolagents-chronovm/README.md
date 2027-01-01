# `smolagents-chronovm`

Community **[Hugging Face `smolagents`](https://github.com/huggingface/smolagents)** `RemotePythonExecutor` and `Tool` integration for **[ChronoVM](https://chronovm.com)** — hardware-isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVMs for `CodeAgent`, `ToolCallingAgent`, and parallel agent swarms.

## Install

```bash
pip install smolagents-chronovm
```

Mint a free **`$5.00` starter API key** (no credit card) via [1-click GitHub OAuth](https://chronovm.com/studio?tab=billing&mode=register&utm_source=pypi_smolagents_chronovm), or mint an instant zero-browser `$0.25` 24-hour agent trial key via `POST https://chronovm.com/edge/v1/agent/trial`.

## Quickstart (`ChronoVMExecutor`)

```python
from smolagents import FinalAnswerTool
from smolagents_chronovm import ChronoVMExecutor

with ChronoVMExecutor(additional_imports=[]) as executor:
    executor.send_tools({"final_answer": FinalAnswerTool()})
    executor.send_variables({"multiplier": 6})
    out = executor("result = multiplier * 7\nprint(f'computed {result}')\nfinal_answer(result)")
    print(out.output, out.is_final_answer, out.logs)
    # 42 True "computed 42\n"
```

## Standalone Tool for `ToolCallingAgent`

```python
from smolagents_chronovm import ChronoVMSandboxTool

tool = ChronoVMSandboxTool()
print(tool.forward(command="uname -srm && nproc", cpus=4))
```

## Features

- **Stateful Persistent Python REPL in Bare-Metal KVM:** Variables, imports, and `send_tools()` definitions persist across turns inside a dedicated Linux 6.12 KVM microVM (`~12.47 ms` public TTI).
- **Full `RemotePythonExecutor` Contract:** Supports `send_tools()`, `send_variables()`, `FinalAnswerException` safe deserialization (`allow_pickle=False` by default), `!pip install`, and `cleanup()`.
- **Live Elastic Scaling & `$0/hr` Idle Freeze:** Call `executor.scale(cpus=16, mem_mb=16384)` or `executor.sleep()` / `executor.wake()` without rebooting the guest kernel.

## Links

- smolagents Integration Guide: https://chronovm.com/docs/smolagents
- Reproducible Benchmarks: https://chronovm.com/docs/benchmarks
- Source: https://github.com/apenugon/chronovm/tree/main/packages/smolagents-chronovm
- Free Starter (`$5` credit): https://chronovm.com/studio?tab=billing&mode=register&utm_source=pypi_smolagents_chronovm
