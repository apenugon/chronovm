# Cookbook #22: AWS Strands Agents Parallel Specialist Swarm on ChronoVM Bare-Metal Zen 5 KVM microVMs

## Overview

This cookbook demonstrates how to orchestrate **parallel specialist agents** (analyst, verifier, reporter) using **AWS Strands Agents** adapters (`Agent` & `Swarm` graph nodes), backed by ChronoVM — the fastest Linux microVM sandbox cloud for parallel agent swarms (browser, research, evals, workflows, and code — not just coding).

All agents run in forked microVMs from a single live Merkle CoW checkpoint. A real artifact file (`/tmp/strands_context.json`) is seeded in the parent **before** checkpointing, so every forked Strands specialist proves real state inheritance at the 11.45 ms CoW fork benchmark while maintaining full sandbox isolation.

## Verified Zen 5 Metrics

Dec 31 public proofs — GitHub Actions [#52926065715](https://github.com/apenugon/chronovm/actions/runs/52926065715) on bare-metal AMD Zen 5:

| Benchmark | Latency | Notes |
|-----------|---------|-------|
| Single TTI | 12.47 ms median | 9.76 ms all-time min |
| 10x Concurrent Burst | 29.98 ms | Parallel swarm fan-out |
| Checkpoint | 7.44 ms | Merkle CoW snapshot |
| Live CoW Fork | 11.45 ms | Parent isolation preserved |
| SQLite fsync | 1.23 ms | 162,601 commits/s durability |
| Active cost | $0.015/hr | Live compute |
| Idle freeze | $0/hr | Frozen checkpoint |

## Installation

### Option 1: ChronoVM SDK (Recommended)
```bash
pip install chronovm
```

### Option 2: Remote MCP
Connect directly to the ChronoVM Model Context Protocol (Streamable HTTP):
```
https://chronovm.com/mcp
```

## Quickstart

### Dry-Run (Zero Network)
Validate orchestration logic, agent roles, task execution, and both Strands adapter paths:
```bash
python3 swarm_strands.py --dry-run
```

Expected output: `passed_count == 3` (all three specialist roles pass their deterministic checks).

### Live Swarm (Real API)
```bash
export CHRONOVM_API_KEY="cvm_..."
python3 swarm_strands.py --live
```

`CHRONOVM_BASE_URL` defaults to `https://chronovm.com`.

The swarm will:
1. Create a parent sandbox (4 vCPUs, 2048 MB RAM)
2. Seed the artifact file `/tmp/strands_context.json` (proves Merkle CoW inheritance downstream)
3. Checkpoint it (7.44 ms)
4. Fork **3 parallel children** from the checkpoint (11.45 ms each, via `{"template": ckpt_id}`)
5. Execute Strands specialist tasks in each child:
   - **Analyst**: Compute task (deterministic arithmetic validation, `ARITH_OK`)
   - **Verifier**: State inheritance task (reads seeded artifact in forked child, `MERKLE_OK`)
   - **Reporter**: Consolidation task (idle-freeze cost model, `IDLE_OK`)
6. Clean up parent **and every forked worker** in `try/finally` blocks (guaranteed)

## Agent Roles & Tasks

### Analyst
**Role:** Execute foundational compute tasks and gather raw data.
**Task example:** Deterministic arithmetic sum with sentinel output (`ARITH_OK`).

### Verifier
**Role:** Validate that the fork inherited the parent's seeded state unchanged.
**Task example:** Read `/tmp/strands_context.json` in the forked child, assert integrity (`MERKLE_OK`).

### Reporter
**Role:** Consolidate results and produce final output.
**Task example:** Verify idle-freeze cost invariant (`IDLE_OK`).

## ChronoVMStrandsSandboxTool — Strands Integration

The `ChronoVMStrandsSandboxTool` class is a `@tool`-ready adapter exposing both Strands integration paths:

### 1. MCP Streamable HTTP (remote tool discovery)

```python
from strands.tools.mcp import MCPClient
from swarm_strands import ChronoVMAgentToolExecutor, ChronoVMStrandsSandboxTool

executor = ChronoVMAgentToolExecutor(base_url="https://chronovm.com", api_key="cvm_...")
sandbox = ChronoVMStrandsSandboxTool(executor)

mcp_client = MCPClient(lambda: {"url": sandbox.mcp_url})  # https://chronovm.com/mcp
agent = Agent(tools=mcp_client.list_tools_sync(), ...)
```

### 2. Direct tool execution (in-process `@tool` for `Agent` & `Swarm` graph nodes)

```python
from strands import tool

@tool
def chronovm_exec(cmd: str) -> dict:
    """Run a shell command in an isolated ChronoVM microVM."""
    return sandbox.sandbox_tool(cmd)

@tool
def chronovm_fork_exec(ckpt_id: str, cmd: str) -> dict:
    """Fork a checkpointed microVM and run a command in the child."""
    return sandbox.fork_and_exec_tool(ckpt_id, cmd)
```

Both callables are plain `dict`-in/`dict`-out functions, directly usable as tools for Strands `Agent` nodes and `Swarm` graph node functions.

## ChronoVM Edge REST API

All operations use the exact ChronoVM Edge API contract (zero invented endpoints):

- **Create sandbox:** `POST /edge/v1/sandboxes` with `{"vcpus": 4, "memory_mb": 2048}` → `{"vm_id": "..."}`
- **Exec command:** `POST /edge/v1/sandboxes/{vm_id}/exec` with `{"cmd": "..."}` → stdout at `resp["daemon"]["clean_stdout"]`, exit code at `resp["daemon"]["exit_code"]`
- **Checkpoint:** `POST /edge/v1/sandboxes/{vm_id}/checkpoint` with `{"ckpt_id": "..."}`
- **Fork from checkpoint:** `POST /edge/v1/sandboxes` with `{"template": ckpt_id}` → `{"vm_id": "..."}`
- **Delete sandbox:** `DELETE /edge/v1/sandboxes/{vm_id}`

**Note:** Fork is created via a new POST to the sandboxes endpoint with a `template` field — NOT via `/{vm_id}/fork`.

## Documentation Links

- **AWS Strands Integration:** [/docs/strands](https://chronovm.com/docs/strands)
- **vs. Bedrock AgentCore:** [/compare/bedrock-agentcore](https://chronovm.com/compare/bedrock-agentcore)
- **GitHub Actions Proof:** [#52926065715](https://github.com/apenugon/chronovm/actions/runs/52926065715)
- **Free Starter ($5 credit, 1-click GitHub OAuth):** [https://chronovm.com/studio?tab=billing&mode=register](https://chronovm.com/studio?tab=billing&mode=register)
- **Founding Swarm Partners ($500 free Pro):** [https://chronovm.com/partners](https://chronovm.com/partners)

## Type Safety

All code is fully typed (Python 3.10+) with zero runtime dependencies beyond stdlib (`urllib`, `concurrent.futures`, `json`, `argparse`, ...). Python is used because the AWS Strands SDK is Python-only. Verify with:
```bash
uvx mypy --strict swarm_strands.py
```

Expected: `0 errors` with complete type annotations.

## License

MIT (same as ChronoVM SDK examples)