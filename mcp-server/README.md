# ChronoVM MCP Server

[![Indexed on TensorBlock MCP Index](https://mcp-index.tensorblock.co/v1/servers/github-apenugon-chronovm-7d86f649/badge.svg)](https://www.tensorblock.co/mcp/servers/github-apenugon-chronovm-7d86f649)
[![ChronoVM MCP connector](https://glama.ai/mcp/connectors/io.github.apenugon/chronovm/badges/score.svg)](https://glama.ai/mcp/connectors/io.github.apenugon/chronovm)
[![Official MCP Registry](https://img.shields.io/badge/MCP_Registry-io.github.apenugon%2Fchronovm-blue)](https://registry.modelcontextprotocol.io/v0/servers?search=chronovm)

Zero-dependency Model Context Protocol server for ChronoVM — live Linux microVMs and Wasm isolates for AI agents.

## Features

- **Live Linux 6.12 KVM microVMs on bare-metal AMD Zen 5**: Verified `12.47 ms` median (`9.76 ms` min!) public Single TTI & `11.45 ms` live Merkle CoW memory+disk fork on Microsoft GitHub-hosted `ubuntu-latest` ([Runs #53296736095 (`2027-01-02`)](https://github.com/apenugon/chronovm/actions/runs/53296736095), [#52926065715](https://github.com/apenugon/chronovm/actions/runs/52926065715) & [#52926671722](https://github.com/apenugon/chronovm/actions/runs/52926671722)), live zero-reboot scaling up to **32 vCPU / 64 GiB**
- **Tier 0 Wasm isolates**: `<0.5 ms` cold start (`$0.50 / 1M` calls)
- **3-way Merkle swarm merge**: Merge parallel agent swarm workspaces in `~50 ms` (`9 µs` host diff)
- **Zero-downtime live scaling**: vCPU hotplug + `virtio-balloon` RAM scaling (`MADV_DONTNEED`) without rebooting
- **`$0/hr` HITL freeze**: Pause for human-in-the-loop approval at `$0/hr` and wake in `~2 ms`

## Zero-Install Remote Streamable HTTP (Recommended)

ChronoVM hosts a production MCP `2026-07-28` / `2025-11-25` / `2025-06-18` Streamable HTTP endpoint (full browser CORS + `DELETE /mcp`) at **`https://chronovm.com/mcp`** — no local container required. **6 zero-signup tools work immediately without an API key, including `mint_agent_trial_key` (instant zero-browser `$0.25` 24h trial key) and `submit_feedback`.**

[![Add to Cursor](https://img.shields.io/badge/Add_to_Cursor-MCP_1--Click-111827?logo=cursor&logoColor=white)](https://cursor.com/en/install-mcp?name=chronovm&config=eyJ1cmwiOiJodHRwczovL2Nocm9ub3ZtLmNvbS9tY3AifQ%3D%3D)
[![Install in VS Code](https://img.shields.io/badge/Install_in_VS_Code-MCP_1--Click-007ACC?logo=visualstudiocode&logoColor=white)](https://vscode.dev/redirect/mcp/install?name=chronovm&config=%7B%22type%22%3A%22http%22%2C%22url%22%3A%22https%3A%2F%2Fchronovm.com%2Fmcp%22%7D)

Start free in 5 seconds via [1-click GitHub OAuth (`$5` starter credit, no card)](https://chronovm.com/studio?tab=billing&mode=register&utm_source=npm_mcp) to mint a permanent API key, or let your agent self-provision a `$0.25` trial key via `mint_agent_trial_key`.

### Claude Code (1 command)

```bash
claude mcp add --transport http chronovm https://chronovm.com/mcp
```

### OpenAI Codex CLI (1 command)

```bash
codex mcp add chronovm --url https://chronovm.com/mcp
```

### Cursor / Windsurf / Claude Desktop / Cline / Roo Code (`mcp.json`)

```json
{
  "mcpServers": {
    "chronovm": {
      "url": "https://chronovm.com/mcp",
      "headers": {
        "Authorization": "Bearer ${CHRONOVM_API_KEY}"
      }
    }
  }
}
```

### Block Goose (`~/.config/goose/config.yaml`) & n8n (`MCP Client Tool`)

- **Goose:** Add a `streamable_http` extension pointing to `https://chronovm.com/mcp` with `Authorization: Bearer ${CHRONOVM_API_KEY}`.
- **n8n:** Attach **MCP Client Tool** (Transport: `HTTP Streamable`, Endpoint: `https://chronovm.com/mcp`) to any AI Agent node — or import our ready-to-run workflow [`examples/n8n-dify-swarm/chronovm_parallel_swarm.n8n.json`](../examples/n8n-dify-swarm/chronovm_parallel_swarm.n8n.json).

*(Omit `"headers"` to test the 6 zero-signup discovery, trial, feedback, playground, and ROI tools immediately.)*

## Local Stdio Bridge (`npx -y chronovm-mcp@0.4.13` — For Stdio-Only Clients)

If your MCP host only supports stdio transport, run the verified zero-dependency npm package directly via `npx`:

```bash
CHRONOVM_API_KEY=your-key npx -y chronovm-mcp@0.4.13
```

### Environment Variables

- `CHRONOVM_MCP_URL`: MCP endpoint URL (default: `https://chronovm.com/mcp`)
- `CHRONOVM_API_KEY`: Your ChronoVM API key (optional — call `mint_agent_trial_key` for an instant `$0.25` 24h trial key, or use the 6 zero-signup discovery/playground/pricing/feedback tools)

### Stdio `mcp.json` Example

```json
{
  "mcpServers": {
    "chronovm": {
      "command": "npx",
      "args": ["-y", "chronovm-mcp@0.4.13"],
      "env": {
        "CHRONOVM_API_KEY": "your-api-key-here"
      }
    }
  }
}
```

## Available Tools, Prompts & Resources

When connected to `https://chronovm.com/mcp`, ChronoVM exposes **17 annotated tools**, **7 Agent Swarm prompts**, **39 live `chronovm://` resources**, and **2 URI templates**:

- **Zero-signup tools (6, no API key):** `mint_agent_trial_key`, `submit_feedback`, `playground_wasm_erp`, `playground_swarm_merge`, `agent_swarm_cost_calculator`, `get_pricing_and_pro_upgrade`
- **Authenticated compute & swarm tools (11):** `vm_fork`, `vm_exec`, `vm_checkpoint`, `vm_stop`, `sandbox_scale` (live `1..32` vCPU + `256..65536 MiB` `virtio-balloon` RAM), `wasm_run`, `chronofs_diff`, `chronofs_merge`, `simulation_run`, `rl_rollout`, `gpu_status`
- **Interactive prompts (7):** `launch_coding_swarm`, `launch_browser_research_swarm`, `run_deep_research_or_n8n_swarm`, `estimate_swarm_pro_roi`, `audit_open_proof_security`, `migrate_from_e2b_or_daytona`, `design_spend_capped_swarm`
- **Live resources (39):** `chronovm://docs/agent-swarms`, `chronovm://docs/claude-code-swarms`, `chronovm://docs/temporal-swarms`, `chronovm://docs/cursor-windsurf-swarms`, `chronovm://docs/rl-eval-swarms`, `chronovm://docs/migrate`, `chronovm://docs/github-actions-swarms`, `chronovm://docs/pydantic-ai-crewai-swarms`, `chronovm://docs/vercel-ai`, `chronovm://docs/n8n`, `chronovm://docs/claude-agent-sdk`, `chronovm://docs/browser-use`, `chronovm://docs/openhands`, `chronovm://docs/llamaindex`, `chronovm://docs/trigger-dev`, `chronovm://docs/smolagents`, `chronovm://docs/langchain`, `chronovm://docs/openai-agents`, `chronovm://docs/autogen`, `chronovm://docs/inspect-ai`, `chronovm://docs/crewai`, `chronovm://docs/google-adk`, `chronovm://docs/agno`, `chronovm://docs/pydantic-ai`, `chronovm://docs/strands`, `chronovm://docs/mastra`, `chronovm://docs/dspy`, `chronovm://docs/a2a`, `chronovm://docs/benchmarks`, `chronovm://docs/proofs`, `chronovm://docs/security`, `chronovm://compare/kedge-runloop`, `chronovm://compare/browserbase-steel`, `chronovm://compare/bedrock-agentcore`, `chronovm://compare/cloudflare-vercel`, `chronovm://compare/morph-koyeb`, `chronovm://compare/codespaces-gitpod`, `chronovm://partners`, `chronovm://pricing`

## Plans & Pricing (Unlimited Team Seats · Hard HTTP 402 Spend Caps)

- **Free Starter (`$0/mo`):** `$5` starter credit via [1-click GitHub OAuth](https://chronovm.com/studio?tab=billing&mode=register), 2 concurrent sandboxes, up to 4 vCPU / 8 GiB, unlimited team seats, hard per-worker spend caps, `$0/hr` idle sleep
- **Builder (`$29/mo` with `$30/mo` included credit):** 8 concurrent sandboxes, 8-worker swarms + 50 ms 3-way Merkle merge, unlimited team seats, hard HTTP 402 spend caps, live zero-reboot scaling, `$0/hr` HITL freeze · [Start Builder](https://chronovm.com/builder)
- **Pro (`$149/mo` with `$150/mo` included credit):** 32 concurrent sandboxes, live SMP scaling up to **32 vCPU / 64 GiB** on bare-metal AMD Zen 5, 16-worker parallel swarms, unlimited team seats & spend caps, Blackwell GPU teleport, `$0/hr` HITL freeze (`$0.015/hr` active 4-vCPU/8 GiB KVM) · [Start Pro](https://chronovm.com/pro) · [Cost Calculator](https://chronovm.com/?view=calculator)
- **Founding Swarm Partners (`$0/mo` for 6 mo + `$500` credits):** Free Pro + `$500` bare-metal Zen 5 & Blackwell GPU credits for creators, OSS maintainers & power swarm builders · [chronovm.com/partners](https://chronovm.com/partners)

## Docker

Run with Docker for Glama/Smithery verification:

```bash
docker build -t chronovm-mcp .
docker run -e CHRONOVM_API_KEY=your-key chronovm-mcp
```

## Development

```bash
# Check syntax
node --check bin/chronovm-mcp.mjs

# Test locally
echo '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}' | node bin/chronovm-mcp.mjs

# Validate JSON files
jq . package.json
jq . server.json
```

## Links

- **Docs**: https://chronovm.com/docs/mcp · [Cost Calculator](https://chronovm.com/?view=calculator)
- **Repository, Official SDKs (Python, TypeScript, Rust 2024) & 23 Swarm Cookbooks**: https://github.com/apenugon/chronovm
- **Official MCP Registry**: [`io.github.apenugon/chronovm@0.4.22`](https://registry.modelcontextprotocol.io/v0/servers?search=chronovm)
- **Glama Verified Connector**: https://glama.ai/mcp/connectors/io.github.apenugon/chronovm
- **TensorBlock MCP Index**: https://www.tensorblock.co/mcp/servers/github-apenugon-chronovm-7d86f649

## License

MIT © ChronoVM