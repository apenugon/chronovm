# Using ChronoVM with Strands Agents

[ChronoVM](https://chronovm.com) gives [Strands Agents](https://strandsagents.com/) isolated **KVM microVM** and **Tier-0 WebAssembly** execution sandboxes with sub-10 ms snapshot fork/restore, live CPU/RAM scaling up to **32 vCPU / 64 GiB**, per-sandbox spend caps, and deterministic replay.

You can connect Strands Agents to ChronoVM in two ways:

1. **Hosted MCP Server (zero local setup)** — attach `https://chronovm.com/mcp` via Strands' `MCPClient`.
2. **Python SDK (`chronovm`)** — wrap `ChronoVMClient` in a Strands `@tool` for full microVM lifecycle control (`create_sandbox`, `exec`, `execute`, `gate_propose`, `stop_vm`).

---

## Prerequisites

- Python 3.10+
- `strands-agents` (and `mcp` for Streamable HTTP MCP)
- Optional for authenticated microVM sandboxes: a ChronoVM API key from [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register) ($5 free starter credits via GitHub OAuth; public MCP tools work immediately without an API key).

```bash
pip install strands-agents chronovm
```

---

## Option 1: Hosted MCP Server (`https://chronovm.com/mcp`)

Connect Strands Agents directly to ChronoVM's hosted Streamable HTTP MCP endpoint:

```python
from mcp.client.streamable_http import streamablehttp_client
from strands import Agent
from strands.tools.mcp import MCPClient

chronovm_mcp = MCPClient(lambda: streamablehttp_client("https://chronovm.com/mcp"))

with chronovm_mcp:
    tools = chronovm_mcp.list_tools_sync()
    agent = Agent(tools=tools)
    response = agent(
        "Run a Tier-0 WebAssembly ERP validation check in ChronoVM "
        "and estimate the cost of running a 10-worker agent swarm for 2 hours."
    )
    print(response)
```

Exposed MCP tools include `playground_wasm_erp` (live Tier-0 Wasm execution), `benchmark_lookup` (verifiable AMD Zen 5 KVM benchmarks), `agent_swarm_cost_calculator`, `architecture_explainer`, and `signup_for_free_credits`.

---

## Option 2: Strands `@tool` with the `chronovm` Python SDK

Use the zero-dependency `chronovm` PyPI package (`pip install chronovm`) to give Strands Agents dedicated KVM microVMs with up to 32 vCPU / 64 GiB RAM:

```python
import os
from strands import Agent, tool
from chronovm import ChronoVMClient

client = ChronoVMClient(
    base_url="https://chronovm.com",
    api_key=os.environ.get("CHRONOVM_API_KEY"),
)


@tool
def run_in_chronovm(command: str, cpus: int = 4) -> str:
    """Execute a shell command inside an isolated ChronoVM KVM microVM."""
    vm = client.create_sandbox(template="base", cpus=cpus)
    try:
        result = vm.exec(command)
        return result.stdout or result.stderr or f"exit_code={result.exit_code}"
    finally:
        client.stop_vm(vm.vm_id)


@tool
def run_tier0_wasm(module: str, args: list[str] | None = None) -> dict:
    """Route lightweight deterministic compute to ChronoVM Tier-0 WebAssembly."""
    return client.execute(tier="wasm", module=module, args=args or [])


agent = Agent(tools=[run_in_chronovm, run_tier0_wasm])
print(agent("Use run_in_chronovm to print the CPU count with `nproc` and Python version."))
```

---

## Pricing & Links

- **Free Starter Tier:** $5 free credits via 1-click GitHub OAuth ([chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register))
- **Builder ($29/mo)** with $30 credit & **Pro ($149/mo)** with $150 credit, `$0/hr` frozen snapshots, and hard per-sandbox spend caps
- **Repository & Open-Proof Benchmarks:** [github.com/apenugon/chronovm](https://github.com/apenugon/chronovm)
- **PyPI:** [pypi.org/project/chronovm](https://pypi.org/project/chronovm/)
- **MCP Endpoint:** `https://chronovm.com/mcp` (`io.github.apenugon/chronovm` in the Official MCP Registry)
