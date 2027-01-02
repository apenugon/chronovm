# Flowise + ChronoVM Bare-Metal Zen 5 KVM MicroVMs


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_flowise) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_flowise) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_flowise) · [Cost Calculator](https://chronovm.com/?view=calculator)

Give [Flowise (`FlowiseAI/Flowise`)](https://github.com/FlowiseAI/Flowise) Agentflows and Tool Agents isolated **bare-metal AMD Zen 5 Linux 6.12 KVM microVMs** (`~80–115 ms` cold create, `~12 ms` Merkle CoW forks, 32-vCPU burst SMP, `$0/hr` auto-sleep, and 3-way `chronofs_merge`) using Flowise's built-in **`Tools (MCP)` -> `Custom MCP`** node (`customMCP`) over Streamable HTTP — no local Docker daemon or stdio bridge required.

## 3-Step Setup in Flowise (`Custom MCP` Node)

### 1. Create a Flowise Variable (`CHRONOVM_API_KEY`)

Get a free Starter API key (**$5 credit (~330 active VM hours), no card required**, `$0/hr` auto-sleep) at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=flowise).

In Flowise, go to **Variables** and add `CHRONOVM_API_KEY` with your `cvm_...` key.

### 2. Add `Tools (MCP)` -> `Custom MCP` (`customMCP`)

Drag **Custom MCP** onto your Agentflow or Chatflow canvas and set **MCP Server Config**:

```json
{
  "url": "https://chronovm.com/mcp",
  "headers": {
    "Authorization": "Bearer {{$vars.CHRONOVM_API_KEY}}"
  }
}
```

Flowise's `MCPToolkit` connects directly via `StreamableHTTPClientTransport` when `url` is provided.

> **Zero-auth discovery:** You can also start with `{"url": "https://chronovm.com/mcp"}` (no `headers`) to load all 16 tool schemas immediately; agents can invoke `mint_agent_trial_key` to self-provision a temporary trial key.

### 3. Select Actions (`listActions`)

Click **Refresh** on **Available Actions** and enable the tools your agent needs:

| Category | Tools |
|---|---|
| MicroVM Lifecycle & Merkle CoW | `vm_fork`, `vm_exec`, `vm_checkpoint`, `vm_stop`, `sandbox_scale` |
| Parallel Branch Diff & Merge | `chronofs_diff`, `chronofs_merge`, `simulation_run`, `rl_rollout` |
| Tier-0 Wasm & GPU | `wasm_run`, `gpu_status` |
| Zero-Auth Discovery & Trial | `mint_agent_trial_key`, `playground_wasm_erp`, `playground_swarm_merge`, `agent_swarm_cost_calculator`, `get_pricing_and_pro_upgrade` |

## Example Flowise Agent Prompt

> "Use `vm_fork` to create two isolated Linux microVMs from a base checkpoint (`vm_checkpoint`), run our test suite against Candidate A and Candidate B in parallel via `vm_exec`, inspect the diff with `chronofs_diff`, and merge the passing branch with `chronofs_merge`."

## Links

- **Free Starter ($5 credit, no card):** https://chronovm.com/studio?tab=billing&mode=register&utm_source=flowise
- **Remote MCP Docs:** https://chronovm.com/docs/mcp
- **Open-Source SDKs & Adapters (MIT):** https://github.com/apenugon/chronovm
