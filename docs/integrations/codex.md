# OpenAI Codex CLI + ChronoVM Bare-Metal Zen 5 KVM MicroVMs

Give [OpenAI Codex CLI (`openai/codex`)](https://github.com/openai/codex) isolated **bare-metal AMD Zen 5 Linux 6.12 KVM microVMs** (`~80 ms` cold create, `~12 ms` Merkle CoW forks, 32-vCPU burst SMP, `$0/hr` auto-sleep, and conflict-free 3-way `chronofs_merge`) via Codex's native Streamable HTTP MCP client.

## 1-Line Setup

### Zero-Auth Quickstart (Codex self-mints a trial key)

```bash
codex mcp add chronovm --url https://chronovm.com/mcp
```

ChronoVM exposes 5 zero-auth tools — including `mint_agent_trial_key` — so Codex can run live sandbox benchmarks or mint an instant trial key without leaving the terminal.

### Authenticated Setup (Free $5 Credit, Persistent Sandboxes)

1. Get a free API key ($5 starter credit, no card required for Hobby tier, `$0/hr` auto-sleep):
   **https://chronovm.com/studio?tab=billing&mode=register&utm_source=codex**
2. Register the Streamable HTTP MCP server with `bearer_token_env_var`:

```bash
export CHRONOVM_API_KEY="cvm_..."
codex mcp add chronovm --url https://chronovm.com/mcp --bearer-token-env-var CHRONOVM_API_KEY
```

Or add directly to `~/.codex/config.toml`:

```toml
[mcp_servers.chronovm]
url = "https://chronovm.com/mcp"
bearer_token_env_var = "CHRONOVM_API_KEY"
```

Verify registration:

```bash
codex mcp get chronovm
```

## Available MCP Tools (16)

| Category | Tools |
|---|---|
| MicroVM Lifecycle & Merkle CoW | `vm_fork`, `vm_exec`, `vm_checkpoint`, `vm_stop`, `sandbox_scale` |
| Parallel Branch Diff & Merge | `chronofs_diff`, `chronofs_merge`, `simulation_run`, `rl_rollout` |
| Tier-0 Wasm & GPU | `wasm_run`, `gpu_status` |
| Zero-Auth Discovery & Trial | `mint_agent_trial_key`, `playground_wasm_erp`, `playground_swarm_merge`, `agent_swarm_cost_calculator`, `get_pricing_and_pro_upgrade` |

## Example Codex Prompt

> "Use `chronovm` to fork two bare-metal Zen 5 sandboxes (`vm_fork`), test Refactor A and Refactor B in parallel with `vm_exec`, inspect changes with `chronofs_diff`, and merge the winning branch."
