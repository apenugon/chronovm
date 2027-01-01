# Using ChronoVM with Pydantic AI

[ChronoVM](https://chronovm.com) is **the fastest Linux microVM cloud for parallel agent swarms** — providing bare-metal AMD Zen 5 **KVM microVM** and **Tier-0 WebAssembly** execution sandboxes for [Pydantic AI](https://ai.pydantic.dev/) agents with sub-10 ms snapshot fork/restore, zero-reboot live CPU/RAM scaling up to **32 vCPU / 64 GiB**, hard per-sandbox spend caps (`HTTP 402`), and `$0/hr` frozen snapshots.

> **Public Verified Proof** — [Microsoft GitHub-hosted Runs #52926065715](https://github.com/apenugon/chronovm/actions/runs/52926065715) & [#52926671722](https://github.com/apenugon/chronovm/actions/runs/52926671722): 12.47 ms median single-sandbox TTI (5/5 PASS), 29.98 ms 10× concurrent burst TTI (10/10 PASS), 7.44 ms Merkle CoW checkpoint + 11.45 ms live CoW fork, 32-vCPU SMP burst in 42.59 ms, 7/7 conformance PASS.

You can use ChronoVM with Pydantic AI today in two ways:

1. **Hosted Streamable HTTP MCP (`MCPServerStreamableHTTP`)** — zero extra packages, works immediately without an API key for public tools.
2. **Direct Python SDK (`pip install chronovm`) or HTTPS REST API** — full KVM microVM lifecycle for custom toolsets or workspace capabilities.

---

## Option 1: Hosted MCP Server (`https://chronovm.com/mcp`)

```python
from pydantic_ai import Agent
from pydantic_ai.mcp import MCPServerStreamableHTTP

chronovm_mcp = MCPServerStreamableHTTP("https://chronovm.com/mcp")
agent = Agent("anthropic:claude-sonnet-4-5", toolsets=[chronovm_mcp])


async def main() -> None:
    async with agent:
        result = await agent.run(
            "Estimate the monthly cost of running a 12-worker coding swarm on ChronoVM "
            "and run a Tier-0 WebAssembly validation check."
        )
        print(result.output)
```

---

## Option 2: Pydantic AI Toolset with `chronovm` SDK (`pip install chronovm`)

```python
import os
from pydantic_ai import Agent
from chronovm import ChronoVMClient

client = ChronoVMClient(
    base_url="https://chronovm.com",
    api_key=os.environ.get("CHRONOVM_API_KEY"),
)

agent = Agent("anthropic:claude-sonnet-4-5")


@agent.tool_plain
def run_in_chronovm(command: str, cpus: int = 4) -> str:
    """Run a shell command inside an isolated ChronoVM KVM microVM."""
    vm = client.create_sandbox(template="base", cpus=cpus)
    try:
        res = vm.exec(command)
        return res.stdout or res.stderr or f"exit_code={res.exit_code}"
    finally:
        client.stop_vm(vm.vm_id)
```

---

## Direct HTTPS REST API Reference (for `httpx`-based Workspace Backends)

All sandbox endpoints accept `Authorization: Bearer <CHRONOVM_API_KEY>` and `Content-Type: application/json` at `https://chronovm.com`:

### 1. Create / Fork Sandbox — `POST /edge/v1/sandboxes`

Request:
```json
{"template": "base", "cpus": 4}
```

Response (`200 OK`):
```json
{"ok": true, "vm_id": "sbx-a1b2c3d4", "fork_ms": 2.4}
```

### 2. Execute Command — `POST /edge/v1/sandboxes/{vm_id}/exec`

Request:
```json
{"cmd": "nproc && uname -r"}
```

Response (`200 OK`):
```json
{
  "ok": true,
  "vm_id": "sbx-a1b2c3d4",
  "daemon": {
    "ok": true,
    "exit_code": 0,
    "elapsed_ms": 5.4,
    "clean_stdout": "4\n6.12.0\n",
    "merkle_disk_root": "0x..."
  }
}
```

### 3. Stop / Destroy Sandbox — `POST /edge/v1/sandboxes/{vm_id}/stop`

Request: `{}` -> Response (`200 OK`): `{"ok": true}`

---

## Links & Onboarding

- **Free Starter ($0/mo, $5 credit, no card):** 1-click GitHub OAuth at [chronovm.com/edge/auth/github/start](https://chronovm.com/studio?tab=billing&mode=register) or [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register)
- **Builder ($29/mo, $30 credit)** · **Pro ($149/mo, $150 credit, 32 VMs, up to 32 vCPU / 64 GiB live SMP)**
- **Founding Swarm Partners:** [$500 free Pro credits](https://chronovm.com/partners) for builders, researchers, and creators running parallel agent swarms
- **PyPI:** `pip install chronovm` ([pypi.org/project/chronovm](https://pypi.org/project/chronovm/))
- **Official MCP Registry:** `io.github.apenugon/chronovm` (`https://chronovm.com/mcp`)
