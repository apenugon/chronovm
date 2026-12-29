# ChronoVM MCP Integration Guide (1-Minute Setup)

> Drop-in MCP server for Claude Code, Claude Desktop, Cursor, Windsurf, Codex, Cline,
> and any programmatic MCP HTTP client. Endpoint: `https://chronovm.com/mcp`.
> Package: `@chronovm/mcp`. 25 tools total, including zero-signup playground tools
> and `billing_upgrade_pro`.

---

## 1. One-Minute Setup

### 1.1 Get an API key

Sign up at [chronovm.com/studio](https://chronovm.com/studio) (or use the zero-signup playground at [chronovm.com/#playground](https://chronovm.com/#playground) — no API key
first 5 minutes — no API key required). Free Starter tier gives you `$5` credit and
2 concurrent 1-2 vCPU / 2 GiB sandboxes.

### 1.2 Add the MCP server to your client

**Claude Code** (`~/.claude/mcp.json` or project `.mcp.json`):

```json
{
  "mcpServers": {
    "chronovm": {
      "url": "https://chronovm.com/mcp",
      "transport": "streamable-http",
      "headers": {
        "Authorization": "Bearer ${CHRONOVM_API_KEY}"
      }
    }
  }
}
```

**Claude Desktop** (`claude_desktop_config.json`):

```json
{
  "mcpServers": {
    "chronovm": {
      "url": "https://chronovm.com/mcp",
      "transport": "streamable-http",
      "headers": {
        "Authorization": "Bearer ${CHRONOVM_API_KEY}"
      }
    }
  }
}
```

**Cursor** (Settings -> MCP -> Add Server):

```json
{
  "chronovm": {
    "url": "https://chronovm.com/mcp",
    "transport": "streamable-http",
    "headers": {
      "Authorization": "Bearer ${CHRONOVM_API_KEY}"
    }
  }
}
```

**Windsurf, Codex, Cline**: same JSON shape — point at `https://chronovm.com/mcp`
with `streamable-http` transport and the `Authorization` header.

**Programmatic MCP HTTP clients** (Python, TS, any MCP library):

```python
from mcp import ClientSession
from mcp.types import ServerParameters

server = ServerParameters(
    name="chronovm",
    url="https://chronovm.com/mcp",
    transport="streamable-http",
    headers={"Authorization": "Bearer " + os.environ["CHRONOVM_API_KEY"]},
)
```

### 1.3 Verify

Ask your agent: *"List your ChronoVM tools."* You should see 25 tools. Try the
zero-signup playground tool `sandbox_create_playground` — no API key needed for the
first 5 minutes.

---

## 2. All 25 Tools

### 2.1 Zero-Signup Playground Tools (no API key, first 5 minutes)

| Tool                        | Purpose                                              |
|-----------------------------|------------------------------------------------------|
| `sandbox_create_playground` | Create a temporary 1-vCPU / 2 GiB sandbox (free)     |
| `sandbox_fork_playground`   | Fork a playground sandbox (free, `2.751 ms` median)  |
| `wasm_invoke_playground`    | Invoke a Tier 0 Wasm module (free, `0.083 ms`)       |
| `sandbox_scale_playground`  | Live-scale a playground sandbox (free)               |
| `sandbox_merge_playground`  | 3-way Merkle merge a playground sandbox (free)       |

### 2.2 Sandbox Lifecycle

| Tool                        | Purpose                                              |
|-----------------------------|------------------------------------------------------|
| `sandbox_create`            | Create a KVM microVM or Tier 0 Wasm sandbox          |
| `sandbox_get`               | Inspect sandbox state                                |
| `sandbox_fork`              | Merkle fork (RAM + disk CoW)                         |
| `sandbox_scale`             | **Live zero-downtime scale** (vCPU hotplug, RAM balloon, IOPS) |
| `sandbox_freeze`            | ChronoGate HITL freeze (`$0` idle)                   |
| `sandbox_unfreeze`          | Resume from freeze                                   |
| `sandbox_destroy`           | Terminate a sandbox                                  |

### 2.3 Wasm + Merge

| Tool                        | Purpose                                              |
|-----------------------------|------------------------------------------------------|
| `wasm_invoke`               | Tier 0 Wasm invoke (fuel-metered, `$0.50 / 1M`)      |
| `sandbox_merge`             | ChronoFS 3-way Merkle merge (`~50 ms` E2E)           |

### 2.4 Billing

| Tool                        | Purpose                                              |
|-----------------------------|------------------------------------------------------|
| `billing_get`               | Current billing state                                |
| `billing_upgrade_pro`       | **Upgrade to Pro (`$149/mo`)** from inside the agent loop |

### 2.5 Benchmarks + Docs

| Tool                        | Purpose                                              |
|-----------------------------|------------------------------------------------------|
| `benchmark_fork`            | Run a fork latency benchmark                         |
| `benchmark_stream`          | Run a STREAM Triad benchmark                         |
| `benchmark_scale`           | Run a live-scale benchmark                           |
| `docs_search`               | Search ChronoVM docs                                 |

### 2.6 Swarms

| Tool                        | Purpose                                              |
|-----------------------------|------------------------------------------------------|
| `swarm_fork`                | Fork 16 workers in parallel                          |
| `swarm_merge`               | Merge 16 worker results                              |

**Total: 25 tools.**

---

## 3. Example Agent Flows

### 3.1 "Fork this sandbox 16 ways and merge the results"

```
You: "Fork sandbox sb-123 16 ways, run `npm test` in each, merge the results."

Agent (via MCP):
1. swarm_fork(base=sb-123, count=16)        -> 16 child sandboxes
2. For each child: sandbox_execute(cmd="npm test")
3. swarm_merge(base=sb-123, children=[...])  -> ~50 ms E2E
4. Returns merged test results.
```

### 3.2 "Scale this sandbox to 8 vCPU and shrink RAM to 2 GiB"

```
You: "Scale sb-123 to 8 vCPU and shrink RAM to 2048 MiB."

Agent (via MCP):
1. sandbox_scale(id=sb-123, op=vcpu_hotplug, target=8)    -> 5.7 ms
2. sandbox_scale(id=sb-123, op=balloon_shrink, target_mib=2048)  -> 6.00 GiB reclaimed
3. sandbox_scale(id=sb-123, op=balloon_grow, target_mib=8192)    -> 323 ms (optional)
```

### 3.3 "Freeze this sandbox for human review"

```
You: "Freeze sb-123 until I approve the PR."

Agent (via MCP):
1. sandbox_freeze(id=sb-123)    -> $0 idle (ChronoGate)
2. (wait for human approval)
3. sandbox_unfreeze(id=sb-123)  -> resume
```

### 3.4 "Upgrade to Pro"

```
You: "Upgrade to Pro."

Agent (via MCP):
1. billing_get()                -> shows current tier (Free)
2. billing_upgrade_pro()        -> flips to Pro ($149/mo), applies $150 credit
```

---

## 4. Zero-Signup Playground

For the first 5 minutes after your agent connects to `https://chronovm.com/mcp`,
the following tools work **without an API key**:

- `sandbox_create_playground`
- `sandbox_fork_playground`
- `wasm_invoke_playground`
- `sandbox_scale_playground`
- `sandbox_merge_playground`

This lets you (or your agent) try ChronoVM before signing up. After 5 minutes, the
playground tools require an API key.

---

## 5. Pricing + Upgrade

| Tier             | Price          | What you get                                                                                                                                  |
|------------------|----------------|----------------------------------------------------------------------------------------------------------------------------------------------|
| **Free Starter** | `$0/mo`        | `$5` starter credit, 2 concurrent 1-2 vCPU / 2 GiB sandboxes, Tier 0 Wasm, MCP playground                                                    |
| **Pro**          | **`$149/mo`**  | `$150` included compute credit, 32 concurrent sandboxes, 4-8 vCPU / 8-16 GiB live SMP forks, live zero-downtime scaling, 16-worker swarms + 3-way merge, Blackwell GPU teleport, ChronoGate HITL freeze |
| **Scale**        | `$999/mo`      | Everything in Pro + higher concurrency caps, priority support, dedicated edge gateway                                                        |
| **Enterprise**   | custom         | Dedicated single-tenant nodes, BYOC, SLA, custom compliance                                                                                   |

Upgrade from inside the agent loop with `billing_upgrade_pro` or via REST:
`POST /edge/v1/billing/upgrade-pro`.

---

## 6. Links

- Full LLM reference: [llms-full.txt](./llms-full.txt)
- Benchmarks: [docs_benchmarks.md](./docs_benchmarks.md)
- Comparison: E2B — [compare_e2b.md](./compare_e2b.md)
- Comparison: Daytona — [compare_daytona.md](./compare_daytona.md)
- Comparison: Modal — [compare_modal.md](./compare_modal.md)
- Comparison: Agent37 — [compare_agent37.md](./compare_agent37.md)
- Python SDK: `chronovm` v0.4.0 on PyPI
- TypeScript SDK: `@chronovm/sdk` v0.4.0 on npm
- MCP package: `@chronovm/mcp` on npm
- MCP endpoint: `https://chronovm.com/mcp`