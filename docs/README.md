# ChronoVM Documentation Hub (v0.4.7)

**ChronoVM** is the fastest Linux microVM cloud for parallel agent swarms — bare-metal AMD EPYC Zen 5 KVM microVMs & Tier-0 WebAssembly isolates for browser, research, eval, workflow, and coding agents.

> **Public Third-Party Proof ([Dec 31 Run #52901973839](https://github.com/apenugon/chronovm/actions/runs/52901973839)):** **`12.81 ms` median (`9.76 ms` min!)** Single TTI (`5/5 PASS`) · `35.81 ms` `10×` Concurrent Burst (`10/10 PASS`, `144.5 ms` wall) · `7.44 ms` Live Merkle CoW Checkpoint · `11.45 ms` Live CoW Fork (`7/7` Conformance, Isolation & REST CRUD PASS) · `32-vCPU` SMP in `42.48 ms` · `1.46 ms` SQLite `fsync` (`136,986` commits/s).

- **Interactive Web Docs & Benchmarks:** [chronovm.com/?view=resources](https://chronovm.com/?view=resources)
- **Instant Free API Key (`$5` credit, no card):** [1-Click GitHub OAuth](https://chronovm.com/studio?tab=billing&mode=register)
- **Founding Swarm Partners (`$500` free Pro credits):** [chronovm.com/partners](https://chronovm.com/partners) ([local](./partners.md))
- **AI / LLM Machine-Readable Endpoints:** [llms.txt](./aeo/llms.txt) · [llms-full.txt](./aeo/llms-full.txt) · [OpenAPI 3.1 Spec](./openapi.json)

---

## Core Guides & Architecture

| Guide | Local File | Live Web Page |
|---|---|---|
| **MCP Setup (15 Tools · 7 Prompts · 35 Resources)** | [mcp.md](./mcp.md) | [chronovm.com/docs/mcp](https://chronovm.com/docs/mcp) |
| **Parallel Agent Swarms Architecture** | [agent-swarms.md](./agent-swarms.md) | [chronovm.com/docs/agent-swarms](https://chronovm.com/docs/agent-swarms) |
| **Reproducible 2026 Benchmarks** | [BENCHMARKS.md](./BENCHMARKS.md) | [chronovm.com/docs/benchmarks](https://chronovm.com/docs/benchmarks) |
| **5-Minute Migration (E2B / Daytona / Modal / Agent37)** | [migrate.md](./migrate.md) | [chronovm.com/docs/migrate](https://chronovm.com/docs/migrate) |
| **Security Whitepaper & Split-TCB** | [SECURITY_WHITEPAPER.md](./SECURITY_WHITEPAPER.md) | [chronovm.com/docs/security](https://chronovm.com/docs/security) |
| **Claude Code & LangGraph Swarms** | [claude-code-swarms.md](./claude-code-swarms.md) | [chronovm.com/docs/claude-code-swarms](https://chronovm.com/docs/claude-code-swarms) |
| **Cursor, Windsurf & OpenCode MCP** | [cursor-windsurf-swarms.md](./cursor-windsurf-swarms.md) | [chronovm.com/docs/cursor-windsurf-swarms](https://chronovm.com/docs/cursor-windsurf-swarms) |
| **Temporal Crash-Safe Durable Swarms** | [temporal-swarms.md](./temporal-swarms.md) | [chronovm.com/docs/temporal-swarms](https://chronovm.com/docs/temporal-swarms) |
| **RLVR, GRPO & SWE-bench Rollout Swarms** | [rl-eval-swarms.md](./rl-eval-swarms.md) | [chronovm.com/docs/rl-eval-swarms](https://chronovm.com/docs/rl-eval-swarms) |
| **GitHub Actions PR & CI Swarms** | [github-actions-swarms.md](./github-actions-swarms.md) | [chronovm.com/docs/github-actions-swarms](https://chronovm.com/docs/github-actions-swarms) |
| **PydanticAI & CrewAI Spend-Capped Swarms** | [pydantic-ai-crewai-swarms.md](./pydantic-ai-crewai-swarms.md) | [chronovm.com/docs/pydantic-ai-crewai-swarms](https://chronovm.com/docs/pydantic-ai-crewai-swarms) |

---

## 18 Agent Framework Integrations

See **[docs/integrations/README.md](./integrations/README.md)** for drop-in guides across Vercel AI SDK & Next.js, n8n & Dify Workflows, Browser-Use/Playwright, Claude Agent SDK/Codex, HuggingFace `smolagents`, OpenHands/SWE-Agent, LlamaIndex/DSPy, Trigger.dev/Inngest, LangChain/LangGraph, OpenAI Agents SDK, AutoGen (AG2), Inspect AI/Harbor, Mastra, CrewAI, Google ADK, Agno, Pydantic AI, and AWS Strands Agents.

---

## Head-to-Head Comparisons

[vs E2B](./compare-e2b.md) · [vs Kedge & Runloop](./compare-kedge-runloop.md) · [vs Browserbase & Steel.dev](./compare-browserbase-steel.md) · [vs AWS Bedrock AgentCore & Vertex](./compare-bedrock-agentcore.md) · [vs Daytona](./compare-daytona.md) · [vs Modal](./compare-modal.md) · [vs Agent37](./compare-agent37.md) · [vs Fly.io Sprites](./compare-fly-sprites.md) · [vs Freestyle & Blaxel](./compare-freestyle.md) · [vs Cubicle, Boat & Solari](./compare-cubicle-boat.md) · [vs Cloudflare & Vercel](./compare-cloudflare-vercel.md) · [vs Docker & Firecracker](./compare-docker-firecracker.md)
