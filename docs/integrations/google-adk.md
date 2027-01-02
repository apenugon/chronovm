# Using ChronoVM with Google ADK (Agent Development Kit)


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_google_adk) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_google_adk) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_google_adk) · [Cost Calculator](https://chronovm.com/?view=calculator)

[ChronoVM](https://chronovm.com) is **the fastest Linux microVM cloud for parallel agent swarms** — providing bare-metal AMD Zen 5 **KVM microVM** and **Tier-0 WebAssembly** execution sandboxes for [Google ADK (`google-adk`)](https://google.github.io/adk-docs/) agents and `ParallelAgent` swarms with sub-10 ms snapshot fork/restore, 50 ms host-side 3-way Merkle merge, zero-reboot live CPU/RAM scaling up to **32 vCPU / 64 GiB**, hard per-worker spend caps (`HTTP 402`), and `$0/hr` frozen snapshots.

> **Public Verified Proof** — [Microsoft GitHub-hosted Runs #52926065715](https://github.com/apenugon/chronovm/actions/runs/52926065715) & [#52926671722](https://github.com/apenugon/chronovm/actions/runs/52926671722): 12.47 ms median single-sandbox TTI (5/5 PASS), 29.98 ms 10× concurrent burst TTI (10/10 PASS), 7.44 ms Merkle CoW checkpoint + 11.45 ms live CoW fork, 32-vCPU SMP burst in 42.59 ms, 1.23 ms SQLite fsync (162,601 commits/s), 7/7 conformance PASS.
>
> **Runnable Cookbook #21 (Zero-Dep Stdlib, Live 3/3 Verified):** [`examples/crewai-google-adk-swarm/`](https://github.com/apenugon/chronovm/tree/main/examples/crewai-google-adk-swarm) — run `python3 swarm_crewai_adk.py --dry-run` (zero signup) or `--live` against `https://chronovm.com`.

You can use ChronoVM with Google ADK today in two ways:

1. **Hosted Streamable HTTP MCP (`McpToolset`)** — zero extra packages, works immediately without an API key for read-only benchmark & pricing tools (or pass `CHRONOVM_API_KEY` for full KVM microVM execution).
2. **Direct Python SDK (`pip install chronovm`)** — custom typed ADK tool functions for full KVM microVM lifecycle, parallel `ParallelAgent` fan-out, and live scaling.

---

## Option 1: Hosted MCP Server (`https://chronovm.com/mcp`)

```python
import os
from google.adk.agents import LlmAgent
from google.adk.tools.mcp_tool import McpToolset
from google.adk.tools.mcp_tool.mcp_session_manager import (
    StreamableHTTPConnectionParams,
)

api_key = os.environ.get("CHRONOVM_API_KEY", "")
headers = {"Authorization": f"Bearer {api_key}"} if api_key else {}

root_agent = LlmAgent(
    model="gemini-2.5-flash",
    name="chronovm_swarm_agent",
    instruction=(
        "Use ChronoVM tools to run Tier-0 WebAssembly checks, estimate swarm ROI, "
        "or execute code in isolated bare-metal Linux 6.12 KVM microVMs."
    ),
    tools=[
        McpToolset(
            connection_params=StreamableHTTPConnectionParams(
                url="https://chronovm.com/mcp",
                headers=headers,
            )
        )
    ],
)
```

---

## Option 2: Typed ADK Tool Function with `chronovm` SDK (`pip install chronovm`)

```python
import os
from typing import Dict
from google.adk.agents import LlmAgent
from chronovm import ChronoVMClient


def run_in_chronovm(command: str, cpus: int = 4) -> Dict[str, object]:
    """Run a shell command inside a fresh bare-metal ChronoVM KVM microVM.

    Args:
        command: Shell command to execute inside the isolated Linux 6.12 microVM.
        cpus: Number of vCPUs to allocate (1 to 32 on AMD Zen 5).

    Returns:
        Dictionary with exit_code, stdout, stderr, and elapsed_ms.
    """
    client = ChronoVMClient(
        base_url="https://chronovm.com",
        api_key=os.environ["CHRONOVM_API_KEY"],
    )
    vm = client.create_sandbox(template="base", cpus=cpus)
    try:
        res = vm.exec(command)
        return {
            "vm_id": vm.vm_id,
            "exit_code": res.exit_code,
            "stdout": res.stdout,
            "stderr": res.stderr,
            "elapsed_ms": res.elapsed_ms,
        }
    finally:
        client.stop_vm(vm.vm_id)


root_agent = LlmAgent(
    model="gemini-2.5-flash",
    name="chronovm_coder",
    instruction="Execute and verify code changes inside ChronoVM KVM microVMs.",
    tools=[run_in_chronovm],
)
```

---

## Option 3: Async `ChronoVMEnvironment` (`BaseEnvironment` for `EnvironmentToolset` & `ParallelAgent`)

`chronovm.adapters.ChronoVMEnvironment` implements Google ADK's async `BaseEnvironment` lifecycle (`initialize`, `execute`, `read_file`, `read_file_stream`, `write_file`, `checkpoint`, `fork`, `close`) using `asyncio.to_thread` with zero third-party dependencies and strict `working_dir` path-traversal guards:

```python
import asyncio, os
from chronovm.adapters import ChronoVMEnvironment


async def run_parallel_adk_swarm() -> None:
    async with ChronoVMEnvironment(
        base_url="https://chronovm.com",
        api_key=os.environ["CHRONOVM_API_KEY"],
        vcpus=4,
        memory_mb=2048,
    ) as env:
        await env.write_file("brief.json", '{"task":"adk-parallel-eval"}')
        ckpt = await env.checkpoint()  # 7.44 ms Merkle CoW snapshot
        child_a, child_b = await asyncio.gather(env.fork(ckpt), env.fork(ckpt))
        try:
            res_a, res_b = await asyncio.gather(
                child_a.read_file("brief.json"),
                child_b.execute("echo ADK_OK:$(nproc)"),
            )
            print(res_a.decode(), res_b.stdout.strip())
        finally:
            await asyncio.gather(child_a.close(), child_b.close())
```

---

## Why ChronoVM for Google ADK `ParallelAgent` Swarms

- **Sub-10 ms Snapshot Forking (`2.75 ms` 4-vCPU / 8 GiB SMP):** Fork an entire `ParallelAgent` fan-out from one warm repository + dependency state with 95% shared Merkle RAM.
- **50 ms Host-Side 3-Way Merge:** Reconcile parallel worker filesystem edits deterministically without Git merge conflicts.
- **Live Zero-Reboot Scaling:** Scale any worker up to `32 vCPU / 64 GiB` (`virtio-balloon` + `MADV_DONTNEED`) during heavy builds/tests and shrink back instantly.
- **$0.00/hr Idle Freeze:** Freeze sandboxes during LLM latency or human-in-the-loop approvals without paying idle compute.

---

## Links & Onboarding

- **Free Starter (`$0/mo`, `$5` credit, no card):** 1-click GitHub OAuth at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register) or [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register)
- **Builder (`$29/mo`, `$30` credit, 8 VMs):** [chronovm.com/builder](https://chronovm.com/builder)
- **Pro (`$149/mo`, `$150` credit, 32 VMs, up to 32 vCPU / 64 GiB live SMP + Blackwell GPU):** [chronovm.com/pro](https://chronovm.com/pro)
- **Founding Swarm Partners:** [$500 free Pro credits](https://chronovm.com/partners) for builders, researchers, and creators running parallel agent swarms
- **PyPI:** `pip install chronovm` ([pypi.org/project/chronovm](https://pypi.org/project/chronovm/))
- **Official MCP Registry:** `io.github.apenugon/chronovm` (`https://chronovm.com/mcp`)
