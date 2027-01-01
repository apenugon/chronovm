# `crewai-chronovm`

Community **[CrewAI](https://www.crewai.com/)** `BaseTool` sandbox integration for **[ChronoVM](https://chronovm.com)** — hardware-isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVMs for CrewAI agents and parallel swarms.

## Install

```bash
pip install crewai-chronovm
```

Mint a free **`$5.00` starter API key** (no credit card) via [1-click GitHub OAuth](https://chronovm.com/studio?tab=billing&mode=register&utm_source=pypi_crewai_chronovm), or mint an instant zero-browser `$0.25` 24-hour agent trial key via `POST https://chronovm.com/edge/v1/agent/trial`.

## Quickstart

```python
from crewai import Agent
from crewai_chronovm import ChronoVMCodeInterpreterTool, ChronoVMSandboxTool

engineer = Agent(
    role="Systems Engineer",
    goal="Execute and verify code safely inside hardware-isolated Linux microVMs",
    backstory="Runs all builds, scripts, and tests inside ChronoVM KVM microVMs.",
    tools=[ChronoVMCodeInterpreterTool(), ChronoVMSandboxTool()],
)
```

## Tools Included

- **`ChronoVMCodeInterpreterTool`:** Executes a shell or Python command inside a fresh bare-metal Linux 6.12 KVM microVM (boot → exec → automatic teardown, `~12.47 ms` public TTI) or an existing `vm_id`.
- **`ChronoVMSandboxTool`:** Full lifecycle tool (`create`, `exec`, `scale` up to `32 vCPU / 64 GiB`, `$0/hr` `sleep`, `wake`, `delete`) for persistent multi-step CrewAI workflows.
- **`chronovm_tools()`:** Convenience helper returning both tools configured with shared credentials.

## Links

- CrewAI Integration Guide: https://chronovm.com/docs/crewai
- Reproducible Benchmarks: https://chronovm.com/docs/benchmarks
- Source: https://github.com/apenugon/chronovm/tree/main/packages/crewai-chronovm
- Free Starter (`$5` credit): https://chronovm.com/studio?tab=billing&mode=register&utm_source=pypi_crewai_chronovm
