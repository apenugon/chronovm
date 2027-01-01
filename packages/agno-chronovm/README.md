# `agno-chronovm`

Zero-dependency Agno `Toolkit` implementation backed by **[ChronoVM](https://chronovm.com)** bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

- **Drop-in `DaytonaTools` / `E2BTools` surface:** `run_code`, `run_shell_command`, `create_file`, `read_file`, `list_files`, `delete_file`, `change_directory`.
- **ChronoVM-native superpowers:** live Copy-on-Write `snapshot_sandbox` / `fork_sandbox` for parallel multi-agent exploration, `$0/hr` idle `pause_sandbox` / `resume_sandbox`, and up to 32 vCPU / 64 GiB per microVM.
- **Zero mandatory runtime dependencies:** uses Python 3.11+ stdlib (`urllib`), strictly typed (`mypy --strict`), and automatically subclasses `agno.tools.Toolkit` when `agno` is installed.

## Get a Free $5 Hobby API Key

Claim an instant API key with **$5 free hobby credit** (no credit card required):
👉 **[https://chronovm.com/studio?tab=billing&mode=register&utm_source=agno_chronovm](https://chronovm.com/studio?tab=billing&mode=register&utm_source=agno_chronovm)**

## Usage with Agno `Agent`

### 1. Native `ChronoVMTools` Toolkit

```python
from agno.agent import Agent
from agno.models.openai import OpenAIChat
from agno_chronovm import ChronoVMTools

with ChronoVMTools(vcpus=4, memory_mb=2048) as sandbox_tools:
    agent = Agent(
        model=OpenAIChat(id="gpt-4o"),
        tools=[sandbox_tools],
        add_instructions=True,
    )
    agent.print_response("Write and run a Python script that computes the first 15 primes.")
```

### 2. Zero-Key Hosted Streamable HTTP MCP (`cookbook/91_tools/mcp/chronovm.py`)

```python
import asyncio
from agno.agent import Agent
from agno.models.openai import OpenAIChat
from agno.tools.mcp import MCPTools

async def main() -> None:
    async with MCPTools(transport="streamable-http", url="https://chronovm.com/mcp") as mcp:
        agent = Agent(model=OpenAIChat(id="gpt-4o"), tools=[mcp])
        await agent.aprint_response("Calculate the monthly cost of running 200 parallel agent sandboxes on ChronoVM.")

asyncio.run(main())
```

## Verification

```bash
mypy --strict agno_chronovm tests
pytest -q
```
