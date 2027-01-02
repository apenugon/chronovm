# ChronoVM MCP Integration Guide (1-Minute Setup)

> Remote Streamable HTTP MCP server (`2026-07-28` / `2025-11-25` / `2025-06-18`, full CORS + `DELETE /mcp`) for Claude.ai, Claude Code, Cursor, Windsurf, OpenAI Codex CLI, Gemini CLI, and Cline.
> Endpoint: `https://chronovm.com/mcp` · Registry: `io.github.apenugon/chronovm@0.4.22` (`npx -y chronovm-mcp@0.4.13`) · **17 tools · 7 prompts · 39 resources** (incl. 6 zero-signup tools: `mint_agent_trial_key`, `submit_feedback`, live playground) ·
> Verified on [UK AISI Inspect AI](https://inspect.aisi.org.uk/extensions.html#sandboxes) · [ProtoGrid (94/100, 8/8 Claude PASS)](https://protogrid.dev/servers/io.github.apenugon/chronovm) · [Glama](https://glama.ai/mcp/connectors/io.github.apenugon/chronovm) · [Awesome WebMCP (5 tools)](https://github.com/LF3551/awesome-webmcp-sites).

**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_mcp) · [Manage Active MicroVMs & Keys in Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_mcp) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_mcp) · [Cost Calculator](https://chronovm.com/calculator)

---

## 1. One-Minute Setup

### 1.1 Connect immediately (zero signup required for discovery & benchmarks)

**1-Click Install:** [Add to Claude](https://claude.ai/customize/connectors?modal=add-custom-connector&connectorName=ChronoVM&connectorUrl=https%3A%2F%2Fchronovm.com%2Fmcp) · [Add to Cursor](https://cursor.com/en/install-mcp?name=chronovm&config=eyJ1cmwiOiJodHRwczovL2Nocm9ub3ZtLmNvbS9tY3AifQ%3D%3D) · [Install in VS Code](https://vscode.dev/redirect/mcp/install?name=chronovm&config=%7B%22type%22%3A%22http%22%2C%22url%22%3A%22https%3A%2F%2Fchronovm.com%2Fmcp%22%7D)

**Claude Code (Native Plugin Marketplace or Remote HTTP MCP):**

```bash
# Option A: Install native Claude Code plugin (MCP server + chronovm-swarm skill)
/plugin marketplace add apenugon/chronovm
/plugin install chronovm@chronovm

# Option B: Add remote HTTP MCP directly
claude mcp add --transport http chronovm https://chronovm.com/mcp
```

**OpenAI Codex CLI (1 command — zero-auth or authenticated):**

```bash
# Zero-auth discovery & trial (includes mint_agent_trial_key):
codex mcp add chronovm --url https://chronovm.com/mcp

# Authenticated with free $5 Studio key ($0/hr auto-sleep):
codex mcp add chronovm --url https://chronovm.com/mcp --bearer-token-env-var CHRONOVM_API_KEY
```

**Pi Coding Agent (`earendil-works/pi`) & Rig (`0xPlaygrounds/rig`, Pure Rust):**

```bash
# Pi Coding Agent extension (read/write/edit/bash + /chronovm-fork in Zen 5 KVM):
pi -e ./packages/pi-chronovm-sandbox/extensions/chronovm.ts --chronovm new

# Rig pure-Rust [remote.hosts] transport (cargo install --path packages/rig-remote-chronovm):
# [remote.hosts] -> zen5 = ["chronovm-rig-exec", "sbx-1234abcd", "--sh"]
```

**Flowise (`Tools (MCP)` → `Custom MCP` node, Streamable HTTP):**

```json
{
  "url": "https://chronovm.com/mcp",
  "headers": {
    "Authorization": "Bearer {{$vars.CHRONOVM_API_KEY}}"
  }
}
```

**Google Gemini CLI Extension (`gemini-extension.json` + `GEMINI.md`, 1 command):**

```bash
gemini extensions install https://github.com/apenugon/chronovm
```

Automatically wires the Streamable HTTP MCP server (`https://chronovm.com/mcp`, including 6 zero-signup tools such as `mint_agent_trial_key` & `submit_feedback`) and loads `GEMINI.md` swarm context.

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

**Cherry Studio (Settings → MCP → Import from JSON, or Official MCP Registry `io.github.apenugon/chronovm`):**

```json
{
  "mcpServers": {
    "chronovm": {
      "type": "streamableHttp",
      "baseUrl": "https://chronovm.com/mcp",
      "headers": {
        "Authorization": "Bearer ${CHRONOVM_API_KEY}"
      }
    }
  }
}
```

**LibreChat (`librechat.yaml`, native `streamable-http`):**

```yaml
mcpServers:
  chronovm:
    type: streamable-http
    url: https://chronovm.com/mcp
    headers:
      Authorization: "Bearer ${CHRONOVM_API_KEY}"
```

**Kilo Code (`kilo.jsonc`, native `remote` Streamable HTTP):**

```json
{
  "mcp": {
    "chronovm": {
      "type": "remote",
      "url": "https://chronovm.com/mcp",
      "enabled": true,
      "headers": {
        "Authorization": "Bearer {env:CHRONOVM_API_KEY}"
      }
    }
  }
}
```

**Goose (`~/.config/goose/config.yaml`, native `streamable_http`):**

```yaml
extensions:
  chronovm:
    name: ChronoVM
    type: streamable_http
    uri: https://chronovm.com/mcp
    enabled: true
    timeout: 300
```

**Anthropic MCP Inspector (Browser — Full CORS Enabled):**

```bash
npx @modelcontextprotocol/inspector
# Select Transport: Streamable HTTP · URL: https://chronovm.com/mcp -> Connect (zero signup required!)
```

### 1.2 Add your API key for full live KVM microVMs & swarms

**1-click GitHub OAuth (Free Starter, `$0/mo`, `$5` starter credit, no credit card):** [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_mcp&utm_medium=docs)

**Autonomous AI Agents (Zero Browser — 1 Call):** Call MCP tool `mint_agent_trial_key` or `POST https://chronovm.com/edge/v1/agent/trial` to immediately receive a 24h `cvm_trk_*` API key with **`$0.25` credit** (1 concurrent 2-vCPU / 2-GiB KVM microVM, ~30+ sandbox runs, 1/IP/24h) — no human navigation required.

Create a free workspace (`$5` starter credit) at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_mcp) — or launch [Builder ($29/mo w/ $30 credit)](https://chronovm.com/builder?utm_source=docs_mcp) or [Pro ($149/mo w/ $150 credit)](https://chronovm.com/pro?utm_source=docs_mcp) directly — mint a scoped API key under **API Keys**, and pass `Authorization: Bearer ${CHRONOVM_API_KEY}`:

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

For stdio-only clients, run the Official MCP Registry verified npm stdio bridge (`chronovm-mcp@0.4.13`):

```bash
CHRONOVM_API_KEY=your-key npx -y chronovm-mcp
```

**Browser AI Agents (W3C WebMCP):** Every page on `chronovm.com` (homepage, Studio, and all 35+ `/docs/*` & `/compare/*` pages) automatically registers 5 live WebMCP tools via `document.modelContext.registerTool()` and `navigator.modelContext` (`mint_agent_trial_key`, `run_live_playground`, `estimate_swarm_cost`, `get_pricing_and_benchmarks`, `submit_feedback`) — verified live on [Awesome WebMCP Sites](https://lf3551.github.io/awesome-webmcp-sites/).

### 1.3 Verify in 10 seconds

Ask your agent: *"Use ChronoVM to estimate the monthly cost of a 20-agent swarm (browser, research, evals, or code) active 4 hours/day."*
It will immediately call `agent_swarm_cost_calculator` and `get_pricing_and_pro_upgrade` with zero signup required.

---

## 2. All 16 Live MCP Tools

### 2.1 Zero-Signup Discovery, Trial, Benchmark & Cost Tools (No API Key Required)

| Tool | Purpose |
|---|---|
| `mint_agent_trial_key` | **Zero-browser autonomous agent self-signup:** instantly provisions a live 24h `cvm_trk_*` API key with `$0.25` credit (~30+ bare-metal Linux 6.12 KVM microVM runs, 1 concurrent 2-vCPU/2-GiB VM, 1/IP/24h) |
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
| `run_deep_research_or_n8n_swarm` | `topic`, `num_workers`, `orchestrator` | Fan out a non-coding deep-research, data-extraction, or n8n/Dify workflow swarm across isolated Linux 6.12 KVM workers (`12.47 ms` TTI, `$0/hr` HITL freeze) |
| `estimate_swarm_pro_roi` | `num_agents`, `active_hours_per_day` | Call `agent_swarm_cost_calculator` + `get_pricing_and_pro_upgrade` and produce a head-to-head cost breakdown |
| `audit_open_proof_security` | *(none)* | Read `chronovm://docs/proofs` and summarize Split-TCB, AnTT syscall contracts, and the 159/159 fuzz report |
| `migrate_from_e2b_or_daytona` | `current_provider` (`e2b` \| `daytona` \| `modal` \| `agent37`) | Read `chronovm://docs/migrate`, run `agent_swarm_cost_calculator`, and generate a drop-in 5-minute migration diff + Builder/Pro ROI breakdown |
| `design_spend_capped_swarm` | `framework`, `budget_usd`, `num_workers` | Architect a PydanticAI / CrewAI / Claude / OpenAI multi-agent swarm with per-worker `cvm_wrk_*` HTTP 402 spend caps, Tier-0 Wasm pre-flight, and 2 ms KVM forks |

### 3.2 Live MCP Resources (`resources/list`, `resources/read` — 38 Total)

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
- `chronovm://compare/bedrock-agentcore` (`text/markdown`) — ChronoVM vs AWS Bedrock AgentCore & Vertex Agent Engine (`12.47 ms` bare-metal AWS Zen 5 swarms)
- `chronovm://compare/morph-koyeb` (`text/markdown`) — ChronoVM vs Morph Cloud (Infinibranch) & Koyeb Sandboxes (`12.47 ms` TTI, `29.98 ms` `10×` burst, `11.45 ms` live CoW forks, `50 ms` 3-way merge)
- `chronovm://compare/codespaces-gitpod` (`text/markdown`) — ChronoVM vs GitHub Codespaces, Gitpod (Ona) & CodeSandbox (`12×–24×` lower cost, `12.47 ms` TTI vs `30–90 s` devbox boots)
- `chronovm://compare/runpod-prime-together` (`text/markdown`) — ChronoVM vs RunPod, Prime Intellect & Together (parallel agent swarms, RLVR verifier rollouts & on-demand Blackwell GPU teleport)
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
| **Free Starter** | `$0/mo` | `$5` starter credit, 2 concurrent sandboxes (up to 4 vCPU / 8 GiB), unlimited team seats, hard per-worker spend caps, Tier 0 Wasm, `$0/hr` idle sleep, 1-click GitHub OAuth: [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_mcp&utm_medium=pricing) |
| **Builder** | **`$29/mo`** | **`$30/mo` included compute credit**, 8 concurrent sandboxes (up to 4 vCPU / 8 GiB SMP), unlimited team seats, hard HTTP 402 spend caps, 8-worker swarms + 50 ms 3-way merge, live zero-downtime scaling, `$0/hr` ChronoGate HITL freeze (`$0.015/hr` active 4-vCPU/8 GiB KVM) |
| **Pro (Most Popular)** | **`$149/mo`** | **`$150/mo` included compute credit**, 32 concurrent sandboxes, up to 32 vCPU / 64 GiB live SMP forks, unlimited team seats & hard HTTP 402 spend caps, live zero-downtime `virtio-balloon` scaling, 16-worker swarms + 50 ms 3-way merge, Blackwell GPU teleport, `$0/hr` ChronoGate HITL freeze (`$0.015/hr` active 4-vCPU/8 GiB KVM) |
| **Scale** | `$999/mo` | `$1,000/mo` credit, 128 concurrent sandboxes, unlimited team seats, dedicated warm pools, priority Blackwell GPUs |

Get started at [chronovm.com/studio](https://chronovm.com/studio?utm_source=docs_mcp), 1-click GitHub OAuth Free Start at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_mcp&utm_medium=footer), launch [Builder ($29/mo)](https://chronovm.com/builder?utm_source=docs_mcp), or upgrade to [Pro ($149/mo)](https://chronovm.com/pro?utm_source=docs_mcp).

Python SDK: `pip install chronovm` · Rust SDK (Edition 2024): `chronovm = { git = "https://github.com/apenugon/chronovm", package = "chronovm" }`

---

## 6. Links & Verification

- Official MCP Registry: [`io.github.apenugon/chronovm@0.4.22`](https://registry.modelcontextprotocol.io/v0/servers?search=chronovm) · Awesome Agent-Native Services: [`haoruilee/awesome-agent-native-services`](https://github.com/haoruilee/awesome-agent-native-services/blob/main/services/code-execution/chronovm.md) (merged `#683`) · A2A Cards: [a2acards.com/cards/chronovm-execution-cloud/](https://a2acards.com/cards/chronovm-execution-cloud/)
- UK AISI Inspect AI Official Extensions Directory (`Sandboxes`): [inspect.aisi.org.uk/extensions.html#sandboxes](https://inspect.aisi.org.uk/extensions.html#sandboxes)
- ProtoGrid Autonomous MCP Registry: [protogrid.dev/servers/io.github.apenugon/chronovm](https://protogrid.dev/servers/io.github.apenugon/chronovm) (`Trust 94/100`, `Tool Hygiene 100/100`, `8/8` Claude Connectors Directory PASS)
- Glama Verified Connector: [glama.ai/mcp/connectors/io.github.apenugon/chronovm](https://glama.ai/mcp/connectors/io.github.apenugon/chronovm)
- HOL AI & Codex Plugins: [hashgraph-online/awesome-codex-plugins](https://github.com/hashgraph-online/awesome-codex-plugins) · llms.txt Hub: [llmstxthub.com/websites/chronovm-llms-txt](https://llmstxthub.com/websites/chronovm-llms-txt) · Agent Skill (`npx skills add apenugon/chronovm`): [skills.sh](https://www.skills.sh/apenugon/chronovm/chronovm-swarm) · [agent-skills.md](https://agent-skills.md/skills/apenugon/chronovm/chronovm-swarm)
- PyPI Python Packages (**`9` live on PyPI** — `chronovm`, `langchain-chronovm`, `llama-index-tools-chronovm`, `crewai-chronovm`, `smolagents-chronovm`, `praisonai-chronovm`, `pydantic-ai-backend-chronovm`, `opensandbox-chronovm`, `agent-framework-chronovm`): [pypi.org/project/chronovm](https://pypi.org/project/chronovm/)
- TensorBlock MCP Index: [tensorblock.co/mcp/servers/github-apenugon-chronovm-7d86f649](https://www.tensorblock.co/mcp/servers/github-apenugon-chronovm-7d86f649)
- SDKs, **23 CI-Verified Agent Swarm Cookbooks**, **137 Verified Framework Adapters (86 Pure-Rust · DeepSeek Harness Bundle · 20 Live on npm · 9 Live on PyPI · v0.4.22)** & Open Proofs: [github.com/apenugon/chronovm](https://github.com/apenugon/chronovm)
- **Built-in Agent Feedback:** Every JSON API response advertises `X-ChronoVM-Feedback` + `"feedback_hint"` — attach optional `"feedback"` to any API/MCP call, POST `https://chronovm.com/edge/v1/feedback`, or call zero-signup MCP tool `submit_feedback`.
- Machine Discovery Manifests: [`/.well-known/mcp.json`](https://chronovm.com/.well-known/mcp.json) · [`/.well-known/ard.json`](https://chronovm.com/.well-known/ard.json) (ARD 1.0 Grade `A`, `#1` on WellKnown & Neuronto) · [`/.well-known/ai-catalog.json`](https://chronovm.com/.well-known/ai-catalog.json) · [`/.well-known/agent-card.json`](https://chronovm.com/.well-known/agent-card.json) (A2A v1.0) · [`/.well-known/agent-skills/index.json`](https://chronovm.com/.well-known/agent-skills/index.json) (2 SHA-256 RFC v0.2.0 skills: `chronovm-swarm` & `chronovm-browser-swarm`) · [`/openapi.json`](https://chronovm.com/openapi.json) (`82` paths) · [`/llms.txt`](https://chronovm.com/llms.txt) · [`/AGENTS.md`](https://chronovm.com/AGENTS.md) · [`/context7.json`](https://chronovm.com/context7.json)
- Framework Integration Guides (**30 total**): [Sim Studio](/docs/sim-studio) · [Microsoft Agent Framework](/docs/microsoft-agent-framework) · [Codex CLI](/docs/codex) · [Future AGI Omega](/docs/omega) · [OpenSandbox](/docs/opensandbox) · [Google Genkit](/docs/genkit) · [ZeroClaw (Pure Rust)](/docs/zeroclaw) · [Flowise](/docs/flowise) · [Pi Coding Agent](/docs/pi) · [Rig (Pure Rust)](/docs/rig) · [Sandcastle](/docs/sandcastle) · [DSPy](/docs/dspy) · [Vercel AI SDK & Next.js](/docs/vercel-ai) · [n8n & Dify Workflows](/docs/n8n) · [Browser-Use & Playwright](/docs/browser-use) · [Claude Agent SDK & Codex](/docs/claude-agent-sdk) · [HF smolagents](/docs/smolagents) · [OpenHands & SWE-Agent](/docs/openhands) · [LlamaIndex](/docs/llamaindex) · [Trigger.dev & Inngest](/docs/trigger-dev) · [LangChain & LangGraph](/docs/langchain) · [OpenAI Agents SDK](/docs/openai-agents) · [AutoGen (AG2)](/docs/autogen) · [Inspect AI & Harbor](/docs/inspect-ai) · [CrewAI](/docs/crewai) · [Google ADK](/docs/google-adk) · [Agno](/docs/agno) · [Pydantic AI](/docs/pydantic-ai) · [AWS Strands Agents](/docs/strands) · [Mastra](/docs/mastra)
- Guides: [Agent Swarms](./docs_agent_swarms.md) · [Claude & LangGraph Swarms](./docs_claude_code_swarms.md) · [Temporal Swarms](./docs_temporal_swarms.md) · [Benchmarks](./docs_benchmarks.md) · [Full LLM Reference](./llms-full.txt)
- Comparisons (**15 guides**): [vs E2B](./compare_e2b.md) · [vs Kedge & Runloop](./compare_kedge_runloop.md) · [vs Morph & Koyeb](./compare_morph_koyeb.md) · [vs Codespaces & Gitpod](./compare_codespaces_gitpod.md) · [vs RunPod & Prime Intellect](/compare/runpod) · [vs Browserbase & Steel](./compare_browserbase_steel.md) · [vs Bedrock AgentCore](./compare_bedrock_agentcore.md) · [vs Daytona](./compare_daytona.md) · [vs Modal](./compare_modal.md) · [vs Agent37](./compare_agent37.md) · [vs Fly.io Sprites](./compare_fly_sprites.md) · [vs Freestyle & Blaxel](./compare_freestyle.md)

**Public Third-Party Proof (Microsoft GitHub-Hosted, 2027-01-02):** [Run #53296736095](https://github.com/apenugon/chronovm/actions/runs/53296736095), [Run #53283483023](https://github.com/apenugon/chronovm/actions/runs/53283483023), [Run #53262102813](https://github.com/apenugon/chronovm/actions/runs/53262102813), [Run #53256109692](https://github.com/apenugon/chronovm/actions/runs/53256109692), [Run #53245041221](https://github.com/apenugon/chronovm/actions/runs/53245041221), [Run #53227767010](https://github.com/apenugon/chronovm/actions/runs/53227767010), [Run #53216232929](https://github.com/apenugon/chronovm/actions/runs/53216232929), [Run #53202758982](https://github.com/apenugon/chronovm/actions/runs/53202758982), [Run #53186747348](https://github.com/apenugon/chronovm/actions/runs/53186747348), [Run #53061644862](https://github.com/apenugon/chronovm/actions/runs/53061644862), [Run #53024632658](https://github.com/apenugon/chronovm/actions/runs/53024632658), [Run #52926065715](https://github.com/apenugon/chronovm/actions/runs/52926065715) & [Run #52926671722](https://github.com/apenugon/chronovm/actions/runs/52926671722) (**`12.47 ms`** median single TTI / `11.33 ms` min `5/5`, **`9.76 ms`** all-time min on `#52901973839`, **`29.98 ms`** `10×` burst median `10/10` / `142.08 ms` wall, `7.44 ms` checkpoint + `11.45 ms` live CoW fork, `7/7` conformance + FORCE-RLS `GET`/`DELETE`, `nproc=32` in `42.59 ms`, **`1.23 ms` (`162,601` commits/s)** SQLite `fsync`, `550 ms` cold boot + `CVMCFS01` Spot-durable checkpoints, `1.25 ms` zero-auth playground, live MCP `v0.4.22` `2026-07-28`/`2025-06-18` `OPTIONS`/`DELETE` CORS — `17` tools / `7` prompts / `39` resources / `2` templates).

**Founding Swarm Partners Program:** Builders, researchers, and creators running parallel agent swarms can request **$500 free Pro credits** at [chronovm.com/partners](https://chronovm.com/partners).
