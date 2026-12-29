# ChronoVM MCP Server

[![Indexed on TensorBlock MCP Index](https://mcp-index.tensorblock.co/v1/servers/github-apenugon-chronovm-7d86f649/badge.svg)](https://www.tensorblock.co/mcp/servers/github-apenugon-chronovm-7d86f649)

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

## Available Tools

When connected, ChronoVM exposes tools for:

- **Sandbox creation**: Spin up live microVMs and Wasm isolates
- **Fork & snapshot**: Fork running sandboxes with RAM+disk in 2 ms
- **Swarm coordination**: 3-way merge for multi-agent workflows
- **Live scaling**: Zero-downtime resource adjustments
- **HITL freeze**: Pause for human review at $0/hr

See your MCP client's tool list after initialization.

## Pro Plan Benefits ($149/mo)

- **Higher concurrency**: Run more sandboxes in parallel
- **Extended limits**: Up to 16 vCPU / 32 GiB per microVM
- **Priority support**: Faster response times
- **Advanced metrics**: Detailed performance analytics
- **Custom domains**: Self-hosted MCP endpoint option
- **Team seats**: Shared workspace for up to 10 developers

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
- **Repository**: https://github.com/apenugon/chronovm
- **Official MCP Registry**: Published under `com.chronovm/chronovm`
- **Smithery**: https://smithery.ai/
- **Glama**: https://glama.ai/
- **PulseMCP**: Listed in MCP directory

## License

MIT © ChronoVM