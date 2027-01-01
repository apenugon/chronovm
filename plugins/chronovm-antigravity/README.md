# ChronoVM Swarm Plugin for Google Antigravity

Connect Google Antigravity (`agy` CLI and Antigravity 2.0 Desktop) to **ChronoVM** — bare-metal AMD Zen 5 Linux 6.12 KVM microVM sandboxes with `~2 ms` Merkle RAM+disk forks, 3-way filesystem swarm merge, fuel-metered Tier 0 Wasm isolates, and `$0/hr` HITL freeze checkpoints over remote Streamable HTTP MCP (`https://chronovm.com/mcp`).

## Quick Install

```bash
git clone https://github.com/apenugon/chronovm.git
mkdir -p ~/.gemini/config/plugins
ln -s "$(pwd)/chronovm/plugins/chronovm-antigravity" ~/.gemini/config/plugins/chronovm-swarm
agy plugin enable chronovm-swarm
```

Or install workspace-locally:

```bash
mkdir -p .agents/plugins
ln -s /path/to/chronovm/plugins/chronovm-antigravity .agents/plugins/chronovm-swarm
```

## Zero-Signup Test vs Authenticated Sandboxes

- **Zero signup (`0` credentials):** Four read-only tools (`playground_wasm_erp`, `playground_swarm_merge`, `agent_swarm_cost_calculator`, `get_pricing_and_pro_upgrade`) work immediately over HTTPS with no account.
- **Full Linux 6.12 KVM microVMs & parallel swarms:** Set `CHRONOVM_API_KEY` in your shell environment (Free Starter includes `$5` starter credit via 1-click GitHub OAuth at `https://chronovm.com/studio?tab=billing&mode=register`; paid plans are Builder `$29/mo` and Pro `$149/mo`).

## Scope & Security Notes

- **Network access:** Connects over TLS 1.3 to `https://chronovm.com/mcp` (`io.github.apenugon/chronovm` in the Official MCP Registry). Does not modify local system settings or run a local background daemon.
- **License:** Plugin bundle, SDKs, MCP packaging, Agent Skill, and Open Proof verification suite are Apache-2.0 (`apenugon/chronovm`); the bare-metal KVM runtime is hosted on `chronovm.com`.
