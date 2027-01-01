# Cookbook #21: CrewAI & Google ADK Parallel Specialist Swarm on ChronoVM Bare-Metal Zen 5 KVM microVMs

## Overview

This cookbook demonstrates how to orchestrate **parallel specialist agents** (researcher, verifier, synthesizer) using **CrewAI** and **Google ADK** (Agent Development Kit) adapters, both backed by ChronoVM hardware-isolated KVM microVMs.

All agents run in forked microVMs from a single live checkpoint, achieving the 11.45 ms Merkle CoW fork benchmark while maintaining full sandbox isolation and state inheritance.

## Verified Zen 5 Metrics

| Benchmark | Latency | Notes |
|-----------|---------|-------|
| Single TTI | 12.47 ms | 9.76 ms all-time min |
| 10x Concurrent Burst | 29.98 ms | 32 vCPU capable |
| Checkpoint | 7.44 ms | Merkle CoW snapshot |
| Live CoW Fork | 11.45 ms | Parent isolation preserved |
| SQLite fsync | 1.23 ms | 162,601 commits/s durability |
| Active cost | $0.015/hr | Live compute |
| Idle freeze | $0/hr | Frozen checkpoint |

**Proofs:** GitHub Actions run [#52926065715](https://github.com/apenugon/chronovm/actions/runs/52926065715)

## Installation

### Option 1: ChronoVM SDK (Recommended)
```bash
pip install chronovm==0.4.7
```

### Option 2: Remote MCP
Connect directly to the ChronoVM Model Context Protocol (MCP):
```
https://chronovm.com/mcp
```

## Quickstart

### Dry-Run (Zero Network)
Validate orchestration logic, agent roles, task execution, and both CrewAI & Google ADK adapters:
```bash
python3 swarm_crewai_adk.py --dry-run
```

Expected output: `passed_count == 3` (all three specialist roles pass their deterministic checks).

### Live Swarm (Real API)
```bash
export CHRONOVM_API_KEY="cvm_..."
python3 swarm_crewai_adk.py --live
```

The swarm will:
1. Create a parent sandbox (4 vCPUs, 2048 MB RAM)
2. Seed the artifact file `/tmp/swarm_brief.json`
3. Checkpoint it (7.44 ms)
4. Fork **3 parallel children** from the checkpoint (11.45 ms each)
5. Execute specialist agent tasks in each child:
   - **Researcher**: Compute task (deterministic arithmetic validation)
   - **Verifier**: Integrity task (Merkle CoW fork check)
   - **Synthesizer**: Consolidation task (idle-freeze cost model)
6. Clean up all sandboxes in `finally` blocks (guaranteed)

## Agent Roles & Tasks

### Researcher
**Role:** Execute foundational compute tasks and gather raw data.
**Task example:** Deterministic arithmetic sum with sentinel output (`ARITH_OK`).

### Verifier
**Role:** Validate integrity and consistency across forked state.
**Task example:** Mutate child sandbox, confirm parent tree hash unchanged (`MERKLE_OK`).

### Synthesizer
**Role:** Consolidate results and produce final output.
**Task example:** Verify idle-freeze cost invariant (`IDLE_OK`).

## ChronoVMAgentToolExecutor API

The `ChronoVMAgentToolExecutor` class provides a zero-dependency adapter for both CrewAI BaseTool and Google ADK FunctionTool:

```python
executor = ChronoVMAgentToolExecutor(
    base_url="https://chronovm.com",
    api_key="cvm_..."
)

# Create parent sandbox
parent_vm_id = executor.create(vcpus=4, memory_mb=2048)

# Seed artifact
executor.exec(parent_vm_id, "echo '{\"status\":\"ready\"}' > /tmp/swarm_brief.json")

# Checkpoint
ckpt_id = executor.checkpoint(parent_vm_id)

# Fork three children (parallel)
child1_id = executor.fork(ckpt_id)
child2_id = executor.fork(ckpt_id)
child3_id = executor.fork(ckpt_id)

# Execute commands in children
result = executor.exec(child1_id, cmd="python3 -c 'print(42)'")
print(result.stdout, result.returncode)

# Guaranteed cleanup in finally
executor.delete(parent_vm_id)
executor.delete(child1_id)
executor.delete(child2_id)
executor.delete(child3_id)
```

## Framework Integration

### CrewAI BaseTool Adapter

CrewAI's `BaseTool` pattern wraps ChronoVM for tool-based agent workflows:

```python
from crewai import Agent, Task, Crew, BaseTool
from swarm_crewai_adk import ChronoVMAgentToolExecutor

class ChronoVMCrewAITool(BaseTool):
    """CrewAI tool adapter backed by ChronoVM microVMs."""
    
    name: str = "chronovm_exec"
    description: str = "Run shell commands, browser/research tools, evals, or workflows in isolated ChronoVM microVMs"
    
    def __init__(self, executor: ChronoVMAgentToolExecutor):
        self.executor = executor
    
    def run(self, cmd: str, **kwargs: Any) -> str:
        """Execute command and return stdout."""
        vm_id = self.executor.create(vcpus=4, memory_mb=2048)
        try:
            result = self.executor.exec(vm_id, cmd=cmd)
            return result.stdout if result.success else result.stderr
        finally:
            self.executor.delete(vm_id)

executor = ChronoVMAgentToolExecutor(
    base_url="https://chronovm.com",
    api_key=os.environ["CHRONOVM_API_KEY"]
)

researcher = Agent(
    name="Researcher",
    role="Compute specialist",
    tools=[ChronoVMCrewAITool(executor)],
    verbose=True
)
```

### Google ADK FunctionTool Adapter

Google ADK uses `FunctionTool` for tool registration in agent workflows:

```python
from google.adk.tools import FunctionTool
from swarm_crewai_adk import ChronoVMAgentToolExecutor

class ChronoVMADKTool:
    """Google ADK tool backed by ChronoVM microVMs."""
    
    def __init__(self, executor: ChronoVMAgentToolExecutor):
        self.executor = executor
    
    def execute_in_sandbox(self, cmd: str) -> dict[str, Any]:
        """FunctionTool-compatible callable: execute command in microVM."""
        vm_id = self.executor.create(vcpus=4, memory_mb=2048)
        try:
            result = self.executor.exec(vm_id, cmd=cmd)
            return {
                "success": result.success,
                "stdout": result.stdout,
                "stderr": result.stderr,
                "exit_code": result.returncode
            }
        finally:
            self.executor.delete(vm_id)

executor = ChronoVMAgentToolExecutor(
    base_url="https://chronovm.com",
    api_key=os.environ["CHRONOVM_API_KEY"]
)

sandbox_tool = FunctionTool(
    name="chronovm_sandbox",
    description="Run shell commands, browser/research tools, evals, or workflows in isolated ChronoVM microVMs",
    func=ChronoVMADKTool(executor).execute_in_sandbox
)
```

## ChronoVM Edge REST API

All operations use the exact ChronoVM Edge API contract:

- **Create sandbox:** `POST /edge/v1/sandboxes` with `{"vcpus": 4, "memory_mb": 2048}`
- **Exec command:** `POST /edge/v1/sandboxes/{vm_id}/exec` with `{"cmd": "..."}`
- **Checkpoint:** `POST /edge/v1/sandboxes/{vm_id}/checkpoint` with `{"ckpt_id": "..."}`
- **Fork from checkpoint:** `POST /edge/v1/sandboxes` with `{"template": ckpt_id, "vcpus": 4, "memory_mb": 2048}`
- **Delete sandbox:** `DELETE /edge/v1/sandboxes/{vm_id}`

**Note:** Fork is created via a new POST to the sandboxes endpoint with a `template` field, NOT via `/{vm_id}/fork`.

## Documentation Links

- **CrewAI Integration:** [/docs/crewai](https://chronovm.com/docs/crewai)
- **Google ADK Integration:** [/docs/google-adk](https://chronovm.com/docs/google-adk)
- **GitHub Actions Proof:** [#52926065715](https://github.com/apenugon/chronovm/actions/runs/52926065715)
- **Free Starter ($5 credit, 1-click GitHub OAuth):** [https://chronovm.com/studio?tab=billing&mode=register](https://chronovm.com/studio?tab=billing&mode=register)
- **Founding Swarm Partners ($500 free Pro):** [https://chronovm.com/partners](https://chronovm.com/partners)

## Type Safety

All code is fully typed (Python 3.10+) with zero runtime dependencies beyond stdlib. Verify with:
```bash
uvx mypy --strict swarm_crewai_adk.py
```

Expected: `0 errors` with complete type annotations.

## License

MIT (same as ChronoVM SDK examples)