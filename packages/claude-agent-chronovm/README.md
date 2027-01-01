# `claude-agent-chronovm`

Community **[Anthropic Claude Agent SDK (`@anthropic-ai/claude-agent-sdk`)](https://docs.anthropic.com/en/docs/claude-code/sdk)** & **Anthropic Messages API (`@anthropic-ai/sdk`)** integration backed by **[ChronoVM](https://chronovm.com)** — hardware-isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVMs (`12.47 ms` public TTI, `11.45 ms` live Merkle CoW forks, up to `32 vCPU / 64 GiB` zero-reboot scaling, `$0.00/hr` idle freeze).

Zero runtime dependencies (Node 20+ native `fetch`, strict TypeScript `.d.ts` declarations).

## Install

```bash
npm install claude-agent-chronovm
```

Mint a free **`$5.00` starter API key** (no credit card) via [1-click GitHub OAuth](https://chronovm.com/studio?tab=billing&mode=register&utm_source=npm_claude_agent_chronovm), or mint an instant zero-browser `$0.25` 24-hour agent trial key via `POST https://chronovm.com/edge/v1/agent/trial`.

## Quickstart 1: Claude Agent SDK MCP Config (`chronovmMcpServerConfig`)

```ts
import { query } from '@anthropic-ai/claude-agent-sdk';
import { chronovmMcpServerConfig } from 'claude-agent-chronovm';

for await (const msg of query({
  prompt: 'Run `uname -srm && nproc` in a fresh ChronoVM microVM.',
  options: {
    mcpServers: {
      chronovm: chronovmMcpServerConfig(),
    },
  },
})) {
  console.log(msg);
}
```

## Quickstart 2: Anthropic Messages API Tool Runner (`createClaudeChronoVMToolkit`)

```ts
import Anthropic from '@anthropic-ai/sdk';
import { createClaudeChronoVMToolkit } from 'claude-agent-chronovm';

const anthropic = new Anthropic();
const kit = createClaudeChronoVMToolkit({
  apiKey: process.env.CHRONOVM_API_KEY,
  defaultCpus: 4,
  defaultMemMib: 4096,
});

const msg = await anthropic.messages.create({
  model: 'claude-sonnet-4-5',
  max_tokens: 1024,
  tools: kit.tools, // Anthropic Tool[] with strict input_schema
  messages: [{ role: 'user', content: 'Run uname -srm && nproc inside a ChronoVM microVM.' }],
});

for (const block of msg.content) {
  if (block.type === 'tool_use') {
    const toolResultBlock = await kit.handleToolUse(block);
    console.log(toolResultBlock);
  }
}
```

## Links

- Claude Agent SDK Guide: https://chronovm.com/docs/claude-agent-sdk
- Reproducible Benchmarks: https://chronovm.com/docs/benchmarks
- Source: https://github.com/apenugon/chronovm/tree/main/packages/claude-agent-chronovm
- Free Starter (`$5` credit): https://chronovm.com/studio?tab=billing&mode=register&utm_source=npm_claude_agent_chronovm
