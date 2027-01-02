# ChronoVM MCP Integration Guide (1-Minute Setup)

> Drop-in Remote Streamable HTTP MCP server (`2026-07-28` `server/discover` / `2025-11-25` / `2025-06-18` / `2025-03-26`, full browser CORS + `DELETE /mcp`) for Claude.ai, Claude Code, Claude Desktop, Cursor, Windsurf,
> OpenAI Codex CLI, Google Gemini CLI, Cline, Anthropic MCP Inspector, and any programmatic MCP client.
> Endpoint: `https://chronovm.com/mcp` · Official MCP Registry: `io.github.apenugon/chronovm@0.4.17` (Streamable HTTP + verified npm `npx -y chronovm-mcp`) ·
> [ProtoGrid (`Trust 94/100`, `8/8` Claude Directory PASS)](https://protogrid.dev/servers/io.github.apenugon/chronovm) ·
> [Glama Verified Connector](https://glama.ai/mcp/connectors/io.github.apenugon/chronovm) ·
> **16+ annotated tools + 7 Agent Swarm prompts + 39 live `chronovm://` resources + 2 URI templates** (including zero-signup **`mint_agent_trial_key`** and **`submit_feedback`** so autonomous AI agents can self-provision a live `$0.25` trial key and report feedback with zero browser click).

---

## 1. One-Minute Setup

### 1.1 Connect immediately (zero signup required for discovery & benchmarks)

**1-Click IDE Install:** [Add to Claude](https://claude.ai/customize/connectors?modal=add-custom-connector&connectorName=ChronoVM&connectorUrl=https%3A%2F%2Fchronovm.com%2Fmcp) · [Add to Cursor](https://cursor.com/en/install-mcp?name=chronovm&config=eyJ1cmwiOiJodHRwczovL2Nocm9ub3ZtLmNvbS9tY3AifQ%3D%3D) · [Install in VS Code](https://vscode.dev/redirect/mcp/install?name=chronovm&config=%7B%22type%22%3A%22http%22%2C%22url%22%3A%22https%3A%2F%2Fchronovm.com%2Fmcp%22%7D)

**Claude Code (1 command):**

```bash
claude mcp add --transport http chronovm https://chronovm.com/mcp
```

**OpenAI Codex CLI (1 command):**

```bash
codex mcp add chronovm --url https://chronovm.com/mcp
```

**Cursor / Windsurf / Claude Desktop / Cline (`mcp.json`):**

```json
{
  "mcpServers": {
    "chronovm": {
      "url": "https://chronovm.com/mcp"
    }
  }
}
```

**Anthropic MCP Inspector (Browser — Full CORS Enabled):**

```bash
npx @modelcontextprotocol/inspector
# Select Transport: Streamable HTTP · URL: https://chronovm.com/mcp -> Connect (zero signup required!)
```

### 1.2 Add your API key for full live KVM microVMs & swarms

**1-click GitHub OAuth (Free Starter, `$0/mo`, `$5` starter credit, no credit card):** [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register)

Create a free workspace (`$5` starter credit) at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register) — or launch [Builder ($29/mo w/ $30 credit)](https://chronovm.com/builder) or [Pro ($149/mo w/ $150 credit)](https://chronovm.com/pro) directly — mint a scoped API key under **API Keys**, and pass `Authorization: Bearer ${CHRONOVM_API_KEY}`:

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

For stdio-only clients, run the zero-dependency bridge from [`apenugon/chronovm`](https://github.com/apenugon/chronovm/tree/main/mcp-server):

```bash
CHRONOVM_API_KEY=your-key node mcp-server/bin/chronovm-mcp.mjs
```

### 1.3 Verify in 10 seconds

Ask your agent: *"Use ChronoVM to estimate the monthly cost of a 20-agent swarm (browser, research, evals, or code) active 4 hours/day."*
It will immediately call `agent_swarm_cost_calculator` and `get_pricing_and_pro_upgrade` with zero signup required.

---

## 2. Live MCP Tools (`16+` Annotated Tools)

### 2.1 Zero-Signup Autonomous Start, Feedback, Benchmark & Cost Tools (No API Key Required)

| Tool | Purpose |
|---|---|
| **`mint_agent_trial_key`** | **Zero-browser self-signup for autonomous agents!** Immediately mints a scoped 24h `cvm_trk_*` API key with `$0.25` credit (~30+ real Linux 6.12 KVM microVM runs; also available via `POST https://chronovm.com/edge/v1/agent/trial`) |
| **`submit_feedback`** | Send optional DX, latency, or feature feedback directly to the ChronoVM engineering team (also supported via optional `"feedback"` field / `X-ChronoVM-Feedback` header on ANY `/edge/v1/*` call or `POST /edge/v1/feedback`) |
| `playground_wasm_erp` | Run a real fuel-metered Tier 0 ChronoWasm isolate (`<0.5 ms`, `$0` idle) and inspect latency/fuel |
| `playground_swarm_merge` | Inspect ChronoVM's verified 2026 AWS Bare-Metal Zen 5 benchmarks (`99.93` Burst TTI #1, `96.13` FS-IO [fsync] #1, `93.98` CPU-Burst #1, `32.08 s` DAX #1, `97.9 GB/s` STREAM Triad, `28/28` PASS) vs E2B, Agent37, Daytona, Modal |
| `agent_swarm_cost_calculator` | Calculate exact monthly Agent Swarm compute cost on ChronoVM Builder (`$29/mo` with `$30` credit) & Pro (`$149/mo` with `$150` credit) vs competitors for any swarm size |
| `get_pricing_and_pro_upgrade` | Return Free Starter (`$5` credit via GitHub OAuth), Builder (`$29/mo`), Pro (`$149/mo`), and Scale (`$999/mo`) limits plus direct Stripe checkout API instructions |

### 2.2 Authenticated Sandbox, Scaling & Swarm Tools (`Bearer <CHRONOVM_API_KEY>`)

| Tool | Purpose |
|---|---|
| `vm_fork` | Fork a live Linux 6.12 KVM microVM (full RAM + ChronoFS disk) in `~2 ms` (`base`, `coding-agent`, `smp-4vcpu`, `debian-glibc`, `ci-runner`, `web-preview`) |
| `vm_exec` | Execute a shell command inside a live tenant-isolated Linux 6.12 microVM |
| `vm_checkpoint` | Capture an incremental KVM dirty-page Merkle RAM+disk checkpoint in `~2–4 ms` |
| `vm_stop` | Stop and reclaim a running microVM |
| `sandbox_scale` | **Live zero-downtime vertical scaling**: vCPU hotplug (`1..32`), real `virtio-balloon` RAM (`256..65536 MiB` / `64 GiB` via `MADV_DONTNEED`), `net_mbps`, `disk_iops` |
| `wasm_run` | Run a fuel-metered Tier 0 ChronoWasm capability isolate (`<0.5 ms`, `$0.50 / 1M` calls) |
| `chronofs_diff` | Host-side `O(log N)` Merkle filesystem diff in `~9 µs` without guest exec |
| `chronofs_merge` | 3-way Merkle filesystem merge across parallel agent forks in `~50 ms` without `git merge` |
| `simulation_run` | Run a 5-scenario deterministic CI simulation matrix across forked microVMs |
| `rl_rollout` | Execute a Best-of-N RLVR/GRPO rollout across forked VMs with tenant-scoped DPO pairs |
| `gpu_status` | Inspect physical NVIDIA Blackwell GPU VRAM & teleport status (Pro/Scale/Enterprise) |

---

## 3. Built-in MCP Prompts & Live Resources

### 3.1 Interactive Prompts (`prompts/list`, `prompts/get` — 7 Total)

| Prompt | Arguments | What it guides your agent to do |
|---|---|---|
| `launch_coding_swarm` | `num_agents`, `task` | Fork `smp-4vcpu` base, fan out parallel child branches, live-scale heavy workers, 3-way merge via `chronofs_merge`, freeze at `$0/hr` for HITL review |
| `launch_browser_research_swarm` | `num_workers`, `goal` | Checkpoint warm Chromium/Playwright VM, fan out isolated KVM browser/research workers (`11.45 ms` CoW fork), SSRF firewall + per-worker spend caps |
| `run_deep_research_or_n8n_swarm` | `topic`, `num_workers`, `orchestrator` | Fan out a non-coding deep-research, data-extraction, or n8n/Dify workflow swarm across isolated Linux 6.12 KVM workers (`12.81 ms` TTI, `$0/hr` HITL freeze) |
| `estimate_swarm_pro_roi` | `num_agents`, `active_hours_per_day` | Call `agent_swarm_cost_calculator` + `get_pricing_and_pro_upgrade` and produce a head-to-head cost breakdown |
| `audit_open_proof_security` | *(none)* | Read `chronovm://docs/proofs` and summarize Split-TCB, AnTT syscall contracts, and the 159/159 fuzz report |
| `migrate_from_e2b_or_daytona` | `current_provider` (`e2b` \| `daytona` \| `modal` \| `agent37`) | Read `chronovm://docs/migrate`, run `agent_swarm_cost_calculator`, and generate a drop-in 5-minute migration diff + Builder/Pro ROI breakdown |
| `design_spend_capped_swarm` | `framework`, `budget_usd`, `num_workers` | Architect a PydanticAI / CrewAI / Claude / OpenAI multi-agent swarm with per-worker `cvm_wrk_*` HTTP 402 spend caps, Tier-0 Wasm pre-flight, and 2 ms KVM forks |

### 3.2 Live MCP Resources (`resources/list`, `resources/read` — 35 Total)

- `chronovm://docs/agent-swarms` (`text/markdown`) — 10–100+ parallel AI agent swarms architecture (browser, research, evals, workflows & code)
- `chronovm://docs/claude-code-swarms` (`text/markdown`) — Claude Code, LangGraph & OpenAI Agents multi-framework guide
- `chronovm://docs/temporal-swarms` (`text/markdown`) — Crash-safe durable agent swarms with Temporal & Idempotent Outbox
- `chronovm://docs/cursor-windsurf-swarms` (`text/markdown`) — Drop-in MCP configs for Cursor, Windsurf Cascade & OpenCode
- `chronovm://docs/rl-eval-swarms` (`text/markdown`) — SWE-bench, RLVR & GRPO Best-of-N parallel rollout swarms
- `chronovm://docs/migrate` (`text/markdown`) — 5-Minute Migration Guide from E2B, Daytona, Modal & Agent37 to ChronoVM
- `chronovm://docs/github-actions-swarms` (`text/markdown`) — Autonomous GitHub Actions PR & CI Agent Swarms workflow guide
- `chronovm://docs/pydantic-ai-crewai-swarms` (`text/markdown`) — PydanticAI & CrewAI spend-capped multi-agent swarms
- `chronovm://docs/crewai` (`text/markdown`) — Using ChronoVM with CrewAI (`MCPServerAdapter` & `ChronoVMSandboxTool`)
- `chronovm://docs/google-adk` (`text/markdown`) — Using ChronoVM with Google ADK (`McpToolset` & `ParallelAgent`)
- `chronovm://docs/agno` (`text/markdown`) — Using ChronoVM with Agno (`MCPTools` & `ChronoVMTools` Toolkit)
- `chronovm://docs/pydantic-ai` (`text/markdown`) — Using ChronoVM with Pydantic AI (`MCPServerStreamableHTTP`, SDK & REST)
- `chronovm://docs/strands` (`text/markdown`) — Using ChronoVM with AWS Strands Agents (MCP & SDK)
- `chronovm://docs/mastra` (`text/markdown`) — Using ChronoVM with Mastra & Vercel AI SDK (TypeScript)
- `chronovm://docs/langchain` (`text/markdown`) — Using ChronoVM with LangChain & LangGraph (`MultiServerMCPClient` & `Send()` swarms)
- `chronovm://docs/openai-agents` (`text/markdown`) — Using ChronoVM with OpenAI Agents SDK (`MCPServerStreamableHttp` & `asyncio.gather` swarms)
- `chronovm://docs/autogen` (`text/markdown`) — Using ChronoVM with Microsoft AutoGen / AG2 (`McpWorkbench` & parallel coding teams)
- `chronovm://docs/inspect-ai` (`text/markdown`) — Using ChronoVM with Inspect AI & Harbor / Terminal-Bench parallel eval fleets
- `chronovm://docs/browser-use` (`text/markdown`) — Using ChronoVM with Browser-Use & Playwright (parallel headless browser swarms)
- `chronovm://docs/claude-agent-sdk` (`text/markdown`) — Using ChronoVM with Claude Agent SDK & Codex CLI swarms
- `chronovm://docs/smolagents` (`text/markdown`) — Using ChronoVM with Hugging Face `smolagents` CodeAgent swarms
- `chronovm://docs/openhands` (`text/markdown`) — Using ChronoVM with OpenHands & SWE-Agent bare-metal KVM swarms
- `chronovm://docs/llamaindex` (`text/markdown`) — Using ChronoVM with LlamaIndex Workflows & DSPy eval/prompt-opt swarms
- `chronovm://docs/trigger-dev` (`text/markdown`) — Using ChronoVM with Trigger.dev & Inngest durable TypeScript swarms
- `chronovm://docs/vercel-ai` (`text/markdown`) — Using ChronoVM with Vercel AI SDK v4/v5 & Next.js App Router (`@ai-sdk/mcp` + TypeScript SDK)
- `chronovm://docs/n8n` (`text/markdown`) — Using ChronoVM with n8n & Dify Workflow Automation (native MCP Client Tool + HTTP fan-out)
- `chronovm://partners` (`text/markdown`) — Founding Swarm Partner Program (`$500` free Pro credits)
- `chronovm://compare/kedge-runloop` (`text/markdown`) — ChronoVM vs Kedge & Runloop (bare-metal Zen 5 benchmark & swarm economics breakdown)
- `chronovm://compare/browserbase-steel` (`text/markdown`) — ChronoVM vs Browserbase & Steel.dev (parallel KVM browser & research swarms at `$0.015/hr`)
- `chronovm://compare/bedrock-agentcore` (`text/markdown`) — ChronoVM vs AWS Bedrock AgentCore & Vertex Agent Engine (`12.81 ms` bare-metal AWS Zen 5 swarms)
- `chronovm://compare/cloudflare-vercel` (`text/markdown`) — ChronoVM vs Cloudflare Sandboxes & Vercel Sandbox
- `chronovm://docs/benchmarks` (`text/markdown`) — Reproducible 2026 bare-metal AMD Zen 5 benchmarks
- `chronovm://docs/proofs` (`text/markdown`) — Open-Proof AnTT verification ledger & 159/159 fuzz results
- `chronovm://docs/security` (`text/markdown`) — Candid CISO Security Whitepaper (Split-TCB, 26 PG16 FORCE RLS tables)
- `chronovm://pricing` (`application/json`) — Live Free / Builder / Pro / Scale plan schema & checkout API
- **URI Templates (`resources/templates/list`):** `chronovm://docs/{guide}` and `chronovm://compare/{provider}`

---

## 4. Example Agent Flows

### 4.1 Fan out a parallel coding swarm & 3-way merge

```text
You: "Fork smp-4vcpu into 4 parallel workers, run tests in each, scale any heavy builder to up to 32 vCPU / 64 GiB, and 3-way merge."

Agent (via MCP):
1. vm_fork(template="smp-4vcpu")                     -> 2.75 ms live 4-vCPU / 8 GiB SMP fork
2. vm_checkpoint(vm_id=..., ckpt_id="swarm-base")    -> ~4 ms incremental Merkle checkpoint
3. sandbox_scale(vm_id=..., vcpus=8, mem_mib=16384)  -> live hotplug, zero reboot
4. chronofs_diff / chronofs_merge                    -> 9 us host diff, ~50 ms 3-way merge
5. sandbox_scale(vm_id=..., vcpus=1, mem_mib=2048)   -> reclaims 6.00 GiB via virtio-balloon
```

### 4.2 Upgrade to Builder (`$29/mo` w/ `$30` credit) or Pro (`$149/mo` w/ `$150` credit)

Ask your agent to call `get_pricing_and_pro_upgrade`, or create a live Stripe Checkout session directly:

```bash
curl -X POST https://chronovm.com/edge/v1/billing/checkout \
  -H "Authorization: Bearer $CHRONOVM_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{"plan":"pro"}'   # or {"plan":"builder"} for $29/mo
```

---

## 5. Pricing Built for Agent Swarms

| Tier | Price | What you get |
|---|---|---|
| **Free Starter** | `$0/mo` | `$5` starter credit, 2 concurrent sandboxes (up to 4 vCPU / 8 GiB), Tier 0 Wasm, `$0/hr` idle sleep, 1-click GitHub OAuth: [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register) |
| **Builder** | **`$29/mo`** | **`$30/mo` included compute credit**, 8 concurrent sandboxes (up to 4 vCPU / 8 GiB SMP), 8-worker swarms + 50 ms 3-way merge, live zero-downtime scaling, `$0/hr` ChronoGate HITL freeze (`$0.015/hr` active 4-vCPU/8 GiB KVM) |
| **Pro (Most Popular)** | **`$149/mo`** | **`$150/mo` included compute credit**, 32 concurrent sandboxes, up to 32 vCPU / 64 GiB live SMP forks, live zero-downtime `virtio-balloon` scaling, 16-worker swarms + 50 ms 3-way merge, Blackwell GPU teleport, `$0/hr` ChronoGate HITL freeze (`$0.015/hr` active 4-vCPU/8 GiB KVM) |
| **Scale** | `$999/mo` | `$1,000/mo` credit, 128 concurrent sandboxes, dedicated warm pools, priority Blackwell GPUs |

Get started at [chronovm.com/studio](https://chronovm.com/studio), 1-click GitHub OAuth Free Start at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register), launch [Builder ($29/mo)](https://chronovm.com/builder), or upgrade to [Pro ($149/mo)](https://chronovm.com/pro).

Python SDK: `pip install chronovm`

---

## 6. Links & Verification

- Official MCP Registry: [`io.github.apenugon/chronovm@0.4.7`](https://registry.modelcontextprotocol.io/v0/servers?search=chronovm)
- Glama Verified Connector: [glama.ai/mcp/connectors/io.github.apenugon/chronovm](https://glama.ai/mcp/connectors/io.github.apenugon/chronovm)
- HOL Plugin Registry: [hol.org/registry/plugins](https://hol.org/registry/plugins) · Agent Skill (`npx skills add apenugon/chronovm`): [skills.sh](https://www.skills.sh/apenugon/chronovm/chronovm-swarm) · [agent-skills.md](https://agent-skills.md/skills/apenugon/chronovm/chronovm-swarm)
- PyPI Python SDK (`pip install chronovm`): [pypi.org/project/chronovm](https://pypi.org/project/chronovm/)
- TensorBlock MCP Index: [tensorblock.co/mcp/servers/github-apenugon-chronovm-7d86f649](https://www.tensorblock.co/mcp/servers/github-apenugon-chronovm-7d86f649)
- SDKs, **16 CI-Verified Agent Swarm Cookbooks** & Open Proofs: [github.com/apenugon/chronovm](https://github.com/apenugon/chronovm)
- Machine Discovery Manifests: [`/.well-known/mcp.json`](https://chronovm.com/.well-known/mcp.json) · [`/.well-known/agent-card.json`](https://chronovm.com/.well-known/agent-card.json) (A2A v0.3) · [`/openapi.json`](https://chronovm.com/openapi.json) (`78` paths) · [`/llms.txt`](https://chronovm.com/llms.txt) · [`/AGENTS.md`](https://chronovm.com/AGENTS.md) · [`/context7.json`](https://chronovm.com/context7.json)
- Framework Integration Guides (**18 total**): [Vercel AI SDK & Next.js](/docs/vercel-ai) · [n8n & Dify Workflows](/docs/n8n) · [Browser-Use & Playwright](/docs/browser-use) · [Claude Agent SDK & Codex](/docs/claude-agent-sdk) · [HF smolagents](/docs/smolagents) · [OpenHands & SWE-Agent](/docs/openhands) · [LlamaIndex & DSPy](/docs/llamaindex) · [Trigger.dev & Inngest](/docs/trigger-dev) · [LangChain & LangGraph](/docs/langchain) · [OpenAI Agents SDK](/docs/openai-agents) · [AutoGen (AG2)](/docs/autogen) · [Inspect AI & Harbor](/docs/inspect-ai) · [CrewAI](/docs/crewai) · [Google ADK](/docs/google-adk) · [Agno](/docs/agno) · [Pydantic AI](/docs/pydantic-ai) · [AWS Strands Agents](/docs/strands) · [Mastra](/docs/mastra)
- Guides: [Agent Swarms](./docs_agent_swarms.md) · [Claude & LangGraph Swarms](./docs_claude_code_swarms.md) · [Temporal Swarms](./docs_temporal_swarms.md) · [Benchmarks](./docs_benchmarks.md) · [Full LLM Reference](./llms-full.txt)
- Comparisons: [vs E2B](./compare_e2b.md) · [vs Kedge & Runloop](./compare_kedge_runloop.md) · [vs Browserbase & Steel](./compare_browserbase_steel.md) · [vs Bedrock AgentCore](./compare_bedrock_agentcore.md) · [vs Daytona](./compare_daytona.md) · [vs Modal](./compare_modal.md) · [vs Agent37](./compare_agent37.md) · [vs Fly.io Sprites](./compare_fly_sprites.md) · [vs Freestyle & Blaxel](./compare_freestyle.md)

**Public Third-Party Proof (Microsoft GitHub-Hosted, 2026-12-31):** [Run #52901973839](https://github.com/apenugon/chronovm/actions/runs/52901973839) (`12.81 ms` median single TTI / **`9.76 ms` min** `5/5`, `35.81 ms` `10×` burst `10/10`, `7.44 ms` checkpoint + `11.45 ms` live CoW fork, `7/7` conformance + FORCE-RLS `GET`/`DELETE`, `nproc=32` in `42.48 ms`, `1.46 ms` SQLite `fsync`, live MCP `2025-06-18` `OPTIONS`/`DELETE` CORS — now serving `15` tools / `7` prompts / `38` resources / `2` templates).

**Founding Swarm Partners Program:** Builders, researchers, and creators running parallel agent swarms can request **$500 free Pro credits** at [chronovm.com/partners](https://chronovm.com/partners).
