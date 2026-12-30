# Using ChronoVM with Claude Agent SDK & Codex CLI Swarms (2026)

Give every subagent in a **Claude Agent SDK**, **Claude Code**, or **OpenAI Codex CLI** swarm its own **hardware-isolated Linux 6.12 KVM microVM** on bare-metal AMD EPYC Zen 5 — booting in **19.04 ms** over the public internet, live-forking running state in **16.07 ms**, bursting to **32 vCPU / 64 GiB** with zero reboot, and 3-way merging parallel workspaces in **50 ms** with zero `git worktree` conflicts.

> **Verified Public Proof ([GitHub Actions Run #52823652667](https://github.com/apenugon/chronovm/actions/runs/52823652667)):** `19.04 ms` Single TTI (`5/5`) · `51.69 ms` `10×` Concurrent Burst (`10/10`, `189.7 ms` wall) · `12.47 ms` Live Merkle CoW Checkpoint · `16.07 ms` Live CoW Fork (`6/6` Conformance & Branch Isolation PASS) · `nproc=32` in `60.53 ms`.

---

## 1-Command MCP Setup (Claude Code, Claude Agent SDK & Codex CLI)

ChronoVM exposes a zero-install Remote Streamable HTTP MCP server (`https://chronovm.com/mcp`, `2025-03-26` spec) with 15 tools, 5 prompts, and 26 live resources.

### Claude Code / Claude Agent SDK
```bash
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

Grab a free `$5` API key in 5 seconds via 1-click GitHub OAuth: **[chronovm.com/edge/auth/github/start](https://chronovm.com/edge/auth/github/start)** (or apply for Free Pro + `$500` credits at **[chronovm.com/partners](https://chronovm.com/partners)**).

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
            "mcp__chronovm__create_sandbox",
            "mcp__chronovm__exec_command",
            "mcp__chronovm__checkpoint_sandbox",
            "mcp__chronovm__swarm_fanout_merge",
            "mcp__chronovm__scale_sandbox",
            "mcp__chronovm__stop_sandbox",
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

* **Free Starter (`$0/mo`):** `$5` starter credit · No card · 2 concurrent 4-vCPU KVM VMs → [Start Free with GitHub](/edge/auth/github/start)
* **Builder (`$29/mo`):** `$30/mo` included credit · 8 concurrent VMs · 8-worker swarms → [/builder](/builder)
* **Pro (`$149/mo`):** `$150/mo` included credit · 32 concurrent VMs · 32-vCPU burst · Blackwell GPU → [/pro](/pro)
* **Founding Swarm Partner:** Free Pro (6 mo) + `$500` credits for creators & power swarm builders → [/partners](/partners)
