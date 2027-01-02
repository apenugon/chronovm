# Using ChronoVM with Agno


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_agno) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_agno) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_agno) · [Cost Calculator](https://chronovm.com/?view=calculator)

[ChronoVM](https://chronovm.com) is **the fastest Linux microVM cloud for parallel agent swarms** — providing bare-metal AMD Zen 5 **KVM microVM** and **Tier-0 WebAssembly** execution sandboxes for [Agno](https://github.com/agno-agi/agno) agents and multi-agent `Team` swarms with sub-10 ms snapshot fork/restore, 50 ms host-side 3-way Merkle merge, zero-reboot live CPU/RAM scaling up to **32 vCPU / 64 GiB**, hard per-worker spend caps (`HTTP 402`), and `$0/hr` frozen snapshots.

> **Public Verified Proof** — [Microsoft GitHub-hosted Runs #52926065715](https://github.com/apenugon/chronovm/actions/runs/52926065715) & [#52926671722](https://github.com/apenugon/chronovm/actions/runs/52926671722): 12.47 ms median single-sandbox TTI (5/5 PASS), 29.98 ms 10× concurrent burst TTI (10/10 PASS), 7.44 ms Merkle CoW checkpoint + 11.45 ms live CoW fork, 32-vCPU SMP burst in 42.59 ms, 7/7 conformance PASS.
>
> **Runnable Zero-Dep Cookbook #20:** [`examples/agno-autogen-swarm/`](https://github.com/apenugon/chronovm/tree/main/examples/agno-autogen-swarm) (`python3 swarm_agno_autogen.py --dry-run --json` or live with `CHRONOVM_API_KEY` — live-verified 3/3 parallel CoW fork & exec).

You can use ChronoVM with Agno today in two ways:

1. **Hosted Streamable HTTP MCP (`MCPTools`)** — zero extra packages, works immediately without an API key for read-only benchmark & pricing tools.
2. **Direct Python SDK (`pip install chronovm`)** — custom Agno `Toolkit` for full KVM microVM lifecycle, parallel swarm fan-out, and live scaling.

---

## Option 1: Hosted MCP Server (`https://chronovm.com/mcp`)

```python
import asyncio
from agno.agent import Agent
from agno.models.anthropic import Claude
from agno.tools.mcp import MCPTools


async def main() -> None:
    async with MCPTools(
        url="https://chronovm.com/mcp",
        transport="streamable-http",
    ) as chronovm_mcp:
        agent = Agent(
            model=Claude(id="claude-sonnet-4-5"),
            tools=[chronovm_mcp],
            markdown=True,
        )
        await agent.aprint_response(
            "Estimate the monthly cost of a 12-worker coding swarm on ChronoVM "
            "and run a Tier-0 WebAssembly validation check."
        )


if __name__ == "__main__":
    asyncio.run(main())
```

---

## Option 2: Agno `Toolkit` with `chronovm` SDK (`pip install chronovm`)

```python
import os
from typing import Optional
from agno.agent import Agent
from agno.models.anthropic import Claude
from agno.tools import Toolkit
from chronovm import ChronoVMClient


class ChronoVMTools(Toolkit):
    """Hardware-isolated Linux 6.12 KVM microVM sandbox tools for Agno agents."""

    def __init__(self, api_key: Optional[str] = None, cpus: int = 4) -> None:
        super().__init__(name="chronovm_tools")
        self.client = ChronoVMClient(
            base_url="https://chronovm.com",
            api_key=api_key or os.environ["CHRONOVM_API_KEY"],
        )
        self.cpus = cpus
        self.register(self.run_in_sandbox)

    def run_in_sandbox(self, command: str) -> str:
        """Execute a shell command inside a fresh isolated ChronoVM KVM microVM."""
        vm = self.client.create_sandbox(template="base", cpus=self.cpus)
        try:
            res = vm.exec(command)
            return res.stdout or res.stderr or f"exit_code={res.exit_code}"
        finally:
            self.client.stop_vm(vm.vm_id)


if __name__ == "__main__":
    agent = Agent(
        model=Claude(id="claude-sonnet-4-5"),
        tools=[ChronoVMTools(cpus=4)],
        markdown=True,
    )
    agent.print_response("Check the Linux kernel version and CPU count in my ChronoVM sandbox.")
```

---

## Why ChronoVM for Agno Multi-Agent Teams

- **Sub-10 ms Snapshot Forking (`2.75 ms` 4-vCPU / 8 GiB SMP):** Fan out an entire Agno `Team` from one warm repo + dependency state with 95% shared Merkle RAM.
- **50 ms Host-Side 3-Way Merge:** Reconcile parallel worker filesystem edits deterministically without Git merge conflicts.
- **Live Zero-Reboot Scaling:** Scale any worker up to `32 vCPU / 64 GiB` (`virtio-balloon` + `MADV_DONTNEED`) during builds/tests and shrink back instantly.
- **$0.00/hr Idle Freeze:** Freeze sandboxes during LLM latency or human-in-the-loop approvals without paying idle compute.

---

## Links & Onboarding

- **Free Starter (`$0/mo`, `$5` credit, no card):** 1-click GitHub OAuth at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register) or [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register)
- **Builder (`$29/mo`, `$30` credit, 8 VMs):** [chronovm.com/builder](https://chronovm.com/builder)
- **Pro (`$149/mo`, `$150` credit, 32 VMs, up to 32 vCPU / 64 GiB live SMP + Blackwell GPU):** [chronovm.com/pro](https://chronovm.com/pro)
- **Founding Swarm Partners:** [$500 free Pro credits](https://chronovm.com/partners) for builders, researchers, and creators running parallel agent swarms
- **PyPI:** `pip install chronovm` ([pypi.org/project/chronovm](https://pypi.org/project/chronovm/))
- **Official MCP Registry:** `io.github.apenugon/chronovm` (`https://chronovm.com/mcp`)
