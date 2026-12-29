# ChronoVM MCP Server

[![Indexed on TensorBlock MCP Index](https://mcp-index.tensorblock.co/v1/servers/github-apenugon-chronovm-7d86f649/badge.svg)](https://www.tensorblock.co/mcp/servers/github-apenugon-chronovm-7d86f649)
[![ChronoVM MCP connector](https://glama.ai/mcp/connectors/io.github.apenugon/chronovm/badges/score.svg)](https://glama.ai/mcp/connectors/io.github.apenugon/chronovm)
[![Official MCP Registry](https://img.shields.io/badge/MCP_Registry-io.github.apenugon%2Fchronovm-blue)](https://registry.modelcontextprotocol.io/v0/servers?search=chronovm)

Zero-dependency Model Context Protocol server for ChronoVM — live Linux microVMs and Wasm isolates for AI agents.

## Features

- **Live Linux microVMs**: Fork RAM+disk in 2 ms (up to 8 vCPU / 16 GiB)
- **Tier 0 Wasm isolates**: <0.5 ms cold start
- **3-way swarm merge**: Coordinate multiple agents seamlessly
- **Zero-downtime live scaling**: Scale without interrupting execution
- **$0/hr HITL freeze**: Pause for human-in-the-loop review at zero cost

## Installation

```bash
npm install @chronovm/mcp
```

Or run directly without installation:

```bash
npx @chronovm/mcp
```

## Configuration

### Environment Variables

- `CHRONOVM_MCP_URL`: MCP endpoint URL (default: `https://chronovm.com/mcp`)
- `CHRONOVM_API_KEY`: Your ChronoVM API key (optional for playground/pricing tools)

## MCP Client Setup

### Claude Code

```bash
claude mcp add --transport http chronovm https://chronovm.com/mcp
```

Or for stdio transport with API key:

```json
{
  "mcpServers": {
    "chronovm": {
      "command": "npx",
      "args": ["@chronovm/mcp"],
      "env": {
        "CHRONOVM_API_KEY": "your-api-key-here"
      }
    }
  }
}
```

### Claude Desktop

Add to your Claude Desktop config (`claude_desktop_config.json`):

**macOS**: `~/Library/Application Support/Claude/claude_desktop_config.json`
**Windows**: `%APPDATA%\Claude\claude_desktop_config.json`
**Linux**: `~/.config/Claude/claude_desktop_config.json`

```json
{
  "mcpServers": {
    "chronovm": {
      "command": "npx",
      "args": ["@chronovm/mcp"],
      "env": {
        "CHRONOVM_API_KEY": "your-api-key-here"
      }
    }
  }
}
```

Restart Claude Desktop to load the server.

### Cursor

Create or edit `.cursor/mcp.json` in your project root:

```json
{
  "mcpServers": {
    "chronovm": {
      "command": "npx",
      "args": ["@chronovm/mcp"],
      "env": {
        "CHRONOVM_API_KEY": "your-api-key-here"
      }
    }
  }
}
```

### Windsurf

Add to your Windsurf MCP config:

```json
{
  "mcpServers": {
    "chronovm": {
      "command": "npx",
      "args": ["@chronovm/mcp"],
      "env": {
        "CHRONOVM_API_KEY": "your-api-key-here"
      }
    }
  }
}
```

### Codex

Configure in your Codex MCP settings:

```json
{
  "mcpServers": {
    "chronovm": {
      "command": "npx",
      "args": ["@chronovm/mcp"],
      "env": {
        "CHRONOVM_API_KEY": "your-api-key-here"
      }
    }
  }
}
```

### Cline (VS Code)

Add to Cline's MCP config:

```json
{
  "mcpServers": {
    "chronovm": {
      "command": "npx",
      "args": ["@chronovm/mcp"],
      "env": {
        "CHRONOVM_API_KEY": "your-api-key-here"
      }
    }
  }
}
```

## Usage

### With API Key (Full Access)

```bash
CHRONOVM_API_KEY=your-key npx @chronovm/mcp
```

### Without API Key (Zero-Signup Playground)

Playground and pricing tools work without authentication:

```bash
npx @chronovm/mcp
```

### Custom Endpoint

```bash
CHRONOVM_MCP_URL=https://your-endpoint.example.com/mcp npx @chronovm/mcp
```

## Available Tools, Prompts & Resources

When connected to `https://chronovm.com/mcp`, ChronoVM exposes **15 tools**, **3 Agent Swarm prompts**, and **5 live `chronovm://` resources**:

- **Zero-signup tools (no API key):** `playground_wasm_erp`, `playground_swarm_merge`, `agent_swarm_cost_calculator`, `get_pricing_and_pro_upgrade`
- **Authenticated compute & swarm tools:** `vm_fork`, `vm_exec`, `vm_checkpoint`, `vm_stop`, `sandbox_scale` (live vCPU + `virtio-balloon` RAM), `wasm_run`, `chronofs_diff`, `chronofs_merge`, `simulation_run`, `rl_rollout`, `gpu_status`
- **Interactive prompts:** `launch_coding_swarm`, `estimate_swarm_pro_roi`, `audit_open_proof_security`
- **Live resources:** `chronovm://docs/agent-swarms`, `chronovm://docs/claude-code-swarms`, `chronovm://docs/benchmarks`, `chronovm://docs/proofs`, `chronovm://pricing`

## Pro Plan ($149/mo with $150/mo Included Compute Credit)

- **32 concurrent sandboxes** & 16-worker parallel swarms with ~50 ms 3-way Merkle merge
- **4–8 vCPU / 8–16 GiB live SMP forks** (`2.75 ms`) + live zero-reboot `virtio-balloon` scaling
- **Blackwell GPU teleport** & `$0/hr` ChronoGate HITL approval freezes
- **`$0.015/hr`** active 4-vCPU / 8 GiB KVM rate (50% under E2B/Agent37) · Upgrade at [chronovm.com/#pricing](https://chronovm.com/#pricing)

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

- **Docs**: https://chronovm.com/docs/mcp
- **Repository & 6 Swarm Cookbooks**: https://github.com/apenugon/chronovm
- **Official MCP Registry**: [`io.github.apenugon/chronovm@0.4.0`](https://registry.modelcontextprotocol.io/v0/servers?search=chronovm)
- **Glama Verified Connector**: https://glama.ai/mcp/connectors/io.github.apenugon/chronovm
- **TensorBlock MCP Index**: https://www.tensorblock.co/mcp/servers/github-apenugon-chronovm-7d86f649

## License

MIT © ChronoVM