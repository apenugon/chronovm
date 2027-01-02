# Using ChronoVM with Claude Agent SDK & Codex CLI Swarms (2026)


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_claude_agent_sdk) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_claude_agent_sdk) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_claude_agent_sdk) · [Cost Calculator](https://chronovm.com/?view=calculator)

Give every subagent in a **Claude Agent SDK**, **Claude Code**, or **OpenAI Codex CLI** swarm its own **hardware-isolated Linux 6.12 KVM microVM** on bare-metal AMD EPYC Zen 5 — booting in **12.47 ms** over the public internet, live-forking running state in **11.45 ms**, bursting to **32 vCPU / 64 GiB** with zero reboot, and 3-way merging parallel workspaces in **50 ms** with zero `git worktree` conflicts.

> **Verified Public Proof ([GitHub Actions Runs #52926065715](https://github.com/apenugon/chronovm/actions/runs/52926065715) & [#53042286215](https://github.com/apenugon/chronovm/actions/runs/53042286215)):** `12.47 ms` Single TTI (`5/5`) · `29.98 ms` `10×` Concurrent Burst (`10/10`, `142.08 ms` wall) · `7.44 ms` Live Merkle CoW Checkpoint · `11.45 ms` Live CoW Fork (`7/7` Conformance & Branch Isolation PASS) · `nproc=32` in `42.59 ms`.
>
> **Dedicated npm Package (`claude-agent-chronovm@0.1.0`, Zero Runtime Dependencies, Live E2E Verified in `308.9 ms`):** [`npm install claude-agent-chronovm`](https://www.npmjs.com/package/claude-agent-chronovm) — `chronovmMcpServerConfig()` for `@anthropic-ai/claude-agent-sdk` + `createClaudeChronoVMToolkit()` (7 Anthropic `Tool` definitions & `handleToolUse` dispatcher) for `@anthropic-ai/sdk`.

---

## Option 0 (TypeScript): Drop-In `claude-agent-chronovm` Package (`npm install claude-agent-chronovm`)

Install the zero-dependency npm package (Node 20+ native `fetch`, strict `.d.ts` types):

```bash
npm install claude-agent-chronovm
```

Mint a free **`$5.00` starter API key** (no credit card) via [1-click GitHub OAuth](https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_claude_agent_sdk), or mint an instant zero-browser `$0.25` 24-hour autonomous agent trial key via:

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"claude-agent-worker"}'
```

### `@anthropic-ai/claude-agent-sdk` (TypeScript)

```ts
import { query } from '@anthropic-ai/claude-agent-sdk';
import { chronovmMcpServerConfig } from 'claude-agent-chronovm';

for await (const msg of query({
  prompt: 'Run `uname -srm && nproc` inside a fresh ChronoVM Linux 6.12 microVM.',
  options: {
    mcpServers: {
      chronovm: chronovmMcpServerConfig(),
    },
  },
})) {
  console.log(msg);
}
```

### `@anthropic-ai/sdk` Messages API (`createClaudeChronoVMToolkit`)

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
  tools: kit.tools,
  messages: [{ role: 'user', content: 'Run uname -srm && nproc inside a ChronoVM microVM.' }],
});

for (const block of msg.content) {
  if (block.type === 'tool_use') {
    const toolResult = await kit.handleToolUse(block);
    console.log(toolResult);
  }
}
```

- **Source & Tests:** [`packages/claude-agent-chronovm`](https://github.com/apenugon/chronovm/tree/main/packages/claude-agent-chronovm) (`tsc --strict`, `2/2` `node:test`, live E2E PASS in `308.9 ms`).

---

## 1-Command MCP & Plugin Setup (Claude Code, Claude Agent SDK & Codex CLI)

ChronoVM exposes a zero-install Remote Streamable HTTP MCP server (`https://chronovm.com/mcp`, `2026-07-28` / `2025-06-18` spec) with `16` annotated tools (including 5 zero-signup tools such as `mint_agent_trial_key`), `7` prompts, and `39` live resources.

### Claude Code (Native Plugin Marketplace or Remote HTTP MCP)
```bash
# Native Claude Code plugin (MCP server + chronovm-swarm skill)
/plugin marketplace add apenugon/chronovm
/plugin install chronovm@chronovm

# Or add Remote HTTP MCP directly
claude mcp add --transport http chronovm https://chronovm.com/mcp
```

### OpenAI Codex CLI
```bash
codex mcp add chronovm --url https://chronovm.com/mcp
```

### Agent Skill (Claude Code, Codex, Cursor, Windsurf)
```bash
npx skills add apenugon/chronovm
```

---

## Claude Agent SDK (Python) — Isolated 10-Worker Swarm with Live Merkle CoW Fork

```python
from __future__ import annotations

import os
from claude_agent_sdk import ClaudeAgentOptions, query


async def run_parallel_swarm_agent(task_prompt: str) -> None:
    options = ClaudeAgentOptions(
        mcp_servers={
            "chronovm": {
                "type": "http",
                "url": "https://chronovm.com/mcp",
                "headers": {
                    "Authorization": f"Bearer {os.environ['CHRONOVM_API_KEY']}",
                },
            }
        },
        allowed_tools=[
            "mcp__chronovm__mint_agent_trial_key",
            "mcp__chronovm__vm_fork",
            "mcp__chronovm__vm_exec",
            "mcp__chronovm__vm_checkpoint",
            "mcp__chronovm__chronofs_diff",
            "mcp__chronovm__chronofs_merge",
            "mcp__chronovm__sandbox_scale",
            "mcp__chronovm__vm_stop",
        ],
    )
    async for msg in query(prompt=task_prompt, options=options):
        print(msg)
```

---

## Why Replace Local `git worktree` / Ralph Loops with Bare-Metal KVM MicroVMs?

| Pain Point in Local Swarms | ChronoVM Bare-Metal Zen 5 KVM |
|---|---|
| Prompt injection reads `~/.ssh`, `~/.aws`, `~/.env` | **Zero host secrets in VM** — dedicated Linux 6.12 kernel + Split-TCB proxy |
| 6+ parallel agents OOM or thermal-throttle your laptop | **32 concurrent KVM microVMs**, up to **32 vCPU / 64 GiB** elastic burst |
| `git worktree` branch conflicts across parallel workers | **50 ms 3-way Merkle workspace merge** (`9 µs` host diff) |
| Idle VMs burn money while waiting on LLM tokens or HITL | **$0.00/hr Merkle freeze**, waking in `7.1 ms` |
| Unbounded subagent loops blow up API budgets | **Per-worker hard spend caps (`cvm_wrk_*` HTTP 402)** |

---

## Pricing for Agent Swarm Builders

- **Free Starter (`$0/mo`):** `$5` starter credit · No card · 2 concurrent 4-vCPU KVM VMs → [Start Free with GitHub](https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_claude_agent_sdk)
- **Builder (`$29/mo`):** `$30/mo` included credit · 8 concurrent VMs · 8-worker swarms → [chronovm.com/builder](https://chronovm.com/builder?utm_source=docs_claude_agent_sdk)
- **Pro (`$149/mo`):** `$150/mo` included credit · 32 concurrent VMs · 32-vCPU burst · Blackwell GPU → [chronovm.com/pro](https://chronovm.com/pro?utm_source=docs_claude_agent_sdk)
- **Founding Swarm Partner:** Free Pro (6 mo) + `$500` credits for creators & power swarm builders → [chronovm.com/partners](https://chronovm.com/partners)
- **npm Package:** `npm install claude-agent-chronovm` ([npmjs.com/package/claude-agent-chronovm](https://www.npmjs.com/package/claude-agent-chronovm))
