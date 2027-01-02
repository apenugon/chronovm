# Cookbook #20: Agno & AutoGen/AG2 Parallel Agent Swarm on ChronoVM Bare-Metal Zen 5 KVM microVMs


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=cookbook_agno_autogen) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=cookbook_agno_autogen) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=cookbook_agno_autogen) · [Cost Calculator](https://chronovm.com/?view=calculator)

## Overview

This cookbook demonstrates how to orchestrate **parallel specialist agents** (researcher, verifier, synthesizer) using either **Agno Toolkit** or **AutoGen (AG2) CodeExecutor** framework, both backed by ChronoVM hardware-isolated KVM microVMs.

All agents run in forked microVMs from a single live checkpoint, achieving the 11.45 ms Merkle CoW fork benchmark while maintaining full sandbox isolation.

## Verified Zen 5 Metrics

| Benchmark | Latency | Notes |
|-----------|---------|-------|
| Single TTI | 12.47 ms | 9.76 ms all-time min |
| 10x Concurrent Burst | 29.98 ms | 32 vCPU capable |
| Checkpoint | 7.44 ms | Merkle CoW snapshot |
| Live CoW Fork | 11.45 ms | Parent isolation preserved |
| 32-vCPU Burst | 42.59 ms | Parallel specialization |
| SQLite fsync | 1.23 ms | 162,601 commits/s durability |
| Active cost | $0.015/hr | Live compute |
| Idle freeze | $0/hr | Frozen checkpoint |

**Proofs:** GitHub runs [#52926065715](https://github.com/apenugon/chronovm/actions/runs/52926065715) & [#52926671722](https://github.com/apenugon/chronovm/actions/runs/52926671722)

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
Validate orchestration logic, agent roles, and task execution without API calls:
```bash
python3 swarm_agno_autogen.py --dry-run --json
```

Expected output: `passed_count == 3` (all three specialist roles pass their deterministic checks).

### Live Swarm (Real API)
```bash
export CHRONOVM_API_KEY="cvm_..."
python3 swarm_agno_autogen.py
```

The swarm will:
1. Create a parent sandbox (4 vCPUs, 2048 MB RAM)
2. Checkpoint it (7.44 ms)
3. Fork **3 parallel children** from the checkpoint (11.45 ms each)
4. Execute specialist agent tasks in each child:
   - **Researcher**: Compute task (e.g., deterministic arithmetic validation)
   - **Verifier**: Integrity task (Merkle CoW fork check)
   - **Synthesizer**: Consolidation task (idle-freeze cost model)
5. Clean up all sandboxes in `finally` blocks (guaranteed)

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

The `ChronoVMAgentToolExecutor` class provides a zero-dependency adapter for Agno Toolkit and AutoGen/AG2:

```python
executor = ChronoVMAgentToolExecutor(
    base_url="https://chronovm.com",
    api_key="cvm_..."
)

# Create parent sandbox
parent_vm_id = executor.create(vcpus=4, memory_mb=2048)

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

### Agno Toolkit
```python
from agno import Agent, Toolkit

# ChronoVM Toolkit wraps ChronoVMAgentToolExecutor
chronovm_toolkit = ChronoVMToolkit(
    base_url="https://chronovm.com",
    api_key=os.environ["CHRONOVM_API_KEY"]
)

researcher = Agent(
    name="Researcher",
    toolkit=chronovm_toolkit
)
```

### AutoGen (AG2) CodeExecutor
```python
from autogen import AssistantAgent, CodeExecutor

class ChronoVMCodeExecutor(CodeExecutor):
    """AutoGen adapter backed by ChronoVM microVMs."""
    
    def __init__(self, api_key: str):
        self.executor = ChronoVMAgentToolExecutor(
            base_url="https://chronovm.com",
            api_key=api_key
        )
    
    def run_code(self, code: str) -> tuple[bool, str]:
        vm_id = self.executor.create(vcpus=4, memory_mb=2048)
        try:
            exec_result = self.executor.exec(vm_id, cmd=f"python3 -c {shlex.quote(code)}")
            return exec_result.returncode == 0, exec_result.stdout
        finally:
            self.executor.delete(vm_id)

assistant = AssistantAgent(
    name="Researcher",
    code_executor=ChronoVMCodeExecutor(os.environ["CHRONOVM_API_KEY"])
)
```

## Documentation Links

- **Agno Integration:** [/docs/agno](https://chronovm.com/docs/agno)
- **AutoGen Integration:** [/docs/autogen](https://chronovm.com/docs/autogen)

## Founding Swarm Partners

Join the **Founding Swarm Partners** program to get:
- **6 months Pro ($149/mo) waived + $500 bare-metal Zen 5 & Blackwell GPU credits**
- Direct access to ChronoVM engineering
- Co-marketing on your multi-agent deployment
- Exclusive Slack community

**Apply:** [https://chronovm.com/partners](https://chronovm.com/partners)

## Type Safety

All code is fully typed (Python 3.10+) with zero runtime dependencies beyond stdlib. Verify with:
```bash
uvx mypy --strict swarm_agno_autogen.py
```

Expected: `0 errors` with complete type annotations.

## License

MIT (same as ChronoVM SDK examples)