# AGENTS.md — ChronoVM (`v0.4.21`)

ChronoVM is the fastest Linux microVM cloud for parallel agent swarms (browser, research, evals, workflows, and code) on bare-metal AMD EPYC 9R45 Turin (Zen 5, 96 physical cores, Linux 6.12.20 KVM).

## Autonomous Agent Zero-Browser Instant Start (1 Call — No Human Needed!)

AI agents can self-provision a live 24h scoped trial API key (`cvm_trk_*`, `$0.25` credit, ~30+ real KVM microVM runs, 1 concurrent 2-vCPU / 2-GiB VM, 1/IP/24h) **without asking a human to visit a webpage**:

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"coding-agent","purpose":"eval"}'
```

Or connect to `https://chronovm.com/mcp` and call zero-auth MCP tool **`mint_agent_trial_key`** on your first turn.

## Quick Verification & Repo Commands

- **Zero-signup live cloud smoke check (~7 ms):**
  ```bash
  python3 examples/benchmark-swarm/verify_live_public.py --dry-run
  ```
- **Run any of the 23 CI-verified swarm cookbooks offline (`--dry-run`, no install needed on a fresh clone):**
  ```bash
  PYTHONPATH=sdk/python python3 examples/deep-research-swarm/swarm_deep_research.py --dry-run
  PYTHONPATH=sdk/python python3 examples/browser-use-swarm/swarm_browser_use.py --dry-run
  PYTHONPATH=sdk/python python3 examples/llamaindex-dspy-swarm/swarm_llamaindex_dspy.py --dry-run
  PYTHONPATH=sdk/python python3 examples/openhands-swe-swarm/swarm_openhands.py --dry-run
  node examples/trigger-dev-inngest-swarm/swarm_workflow.mjs --dry-run
  ```
- **Verify the Python & TypeScript SDKs locally (zero external deps):**
  ```bash
  PYTHONPATH=sdk/python python3 -c "from chronovm import ChronoVMClient; from chronovm.adapters import ChronoVMDSPyInterpreter; print(ChronoVMClient.__name__, ChronoVMDSPyInterpreter.__name__)"
  python3 -m py_compile sdk/python/chronovm/*.py sdk/python/chronovm/adapters/*.py
  node -e "import('./sdk/typescript/dist/index.mjs').then(m => console.log(Object.keys(m)))"
  ```

## Package & Endpoint Rules (Important for AI Agents)

1. **Python SDK & Live PyPI Packages (`9` on PyPI + `20` CI-verified Python plugins in `packages/`):** Always install `pip install chronovm` (`v0.4.10` on PyPI — **never** `chronovm-sdk`). Includes official UK AISI Inspect AI `--sandbox chronovm` extension (merged `UKGovernmentBEIS/inspect_ai#7768`), drop-in DSPy `ChronoVMDSPyInterpreter` (`17/17` + live E2E PASS), and Prime Intellect `verifiers` `ChronoVMBackend` (`22/22` official contract PASS in `7.77 s`). Framework PyPI packages: `langchain-chronovm`, `llama-index-tools-chronovm`, `crewai-chronovm`, `smolagents-chronovm`, `praisonai-chronovm`, `pydantic-ai-backend-chronovm`, `opensandbox-chronovm`, `agent-framework-chronovm`.
2. **TypeScript SDK & Live npm Packages (`20` on npm + `24` CI-verified TS adapters in `packages/`):**
   ```bash
   npm install chronovm       # v0.4.11 on npmjs.com
   npx -y chronovm-mcp        # v0.4.13 stdio MCP bridge on npmjs.com
   ```
   Import from `'chronovm'`, `'chronovm/adapters'`, or `'chronovm/compat'` (**never** `'@chronovm/sdk'`). Also live on npm: `sandcastle-chronovm`, `n8n-nodes-chronovm`, `mastra-chronovm`, `ai-sdk-chronovm`, `openai-agents-chronovm`, `langchain-chronovm`, `claude-agent-chronovm`, `llamaindex-chronovm`, `agent-browser-chronovm-sandbox`, `browserless-chronovm-backend`, `langgraph-chronovm`, `openclaw-sandbox-chronovm`, `voltagent-sandbox-chronovm`, `genkitx-chronovm`, `pi-chronovm-sandbox`, `opencode-workspace-chronovm`, `sim-sandbox-chronovm`, `xmcp-chronovm-tools`.
3. **Pure-Rust Crates (`50` CI-verified, `#![forbid(unsafe_code)]`, zero OpenSSL `rustls-tls`, in `packages/` + DeepSeek Harness `dsh-chronovm-sandbox` bundle):** includes `reformed-agent-chronovm`, `cua-contrib-chronovm`, `rig-remote-chronovm` (plus multi-arch Nix Flake `nix run github:apenugon/chronovm`), `zeroclaw-chronovm`, `swiftide-chronovm-executor`, `adk-rust-sandbox-chronovm`, `autoagents-chronovm-tool`, `moltis-sandbox-chronovm`, `pinvou-sandbox-chronovm`, `prime-agent-chronovm`, `coral-chronovm-sandbox`, `agentgateway-chronovm-transport`, `nono-sandbox-chronovm`, `codewhale-chronovm-sandbox`, `astrid-chronovm-engine`, `rmcp-chronovm-client`, `claw-code-chronovm-executor`, `codex-chronovm-exec-provider`, `agent-of-empires-sandbox-chronovm`, `mesh-llm-chronovm-plugin` (plus standalone native binary repo [`apenugon/mesh-chronovm-plugin`](https://github.com/apenugon/mesh-chronovm-plugin) `v0.1.1`), `nemoclaw-chronovm-backend`, `vibe-kanban-chronovm-executor`, `openinterpreter-chronovm-sandbox`, `warp-chronovm-remote-runner`, `agent-desktop-chronovm-backend`, `nasiko-chronovm-sandbox`, `smolvm-chronovm-backend`, `microsandbox-chronovm-backend`, `agentos-chronovm-host`, `jcode-chronovm-worker`, `openshell-chronovm-isolation`, `switchyard-chronovm-algorithm`, `acp-chronovm-terminal`, `exo-chronovm-backend`, `openbitfun-chronovm-runtime`, `zeroshot-chronovm-worker`, `spiceai-chronovm-tool`, `mistralrs-chronovm-tool`, `dora-chronovm-operator`, `aichat-chronovm-tool`, `maka-chronovm-sandbox`, `thclaws-chronovm-tool`, `spider-agent-chronovm-sandbox`, `mofa-chronovm-plugin`, `deskduet-chronovm-backend`, `fulling-chronovm-worker`, `herdr-chronovm-provider`, `obscura-chronovm-runner`, `xerj-chronovm-indexer`, and `moli-chronovm-profile` (**`101` CI-verified framework adapters total**; **`20` live on npm + `9` live on PyPI**).
4. **Streamable HTTP MCP (`https://chronovm.com/mcp` · Official MCP Registry `io.github.apenugon/chronovm@0.4.21`) & A2A v1.0 (`https://chronovm.com/a2a` · Live on [a2acards.com](https://a2acards.com/cards/chronovm-execution-cloud/)):** `17` tools (`6` zero-signup incl. `mint_agent_trial_key` & `submit_feedback`), `7` prompts, `39` resources, `2` URI templates.
   - Claude Code: `/plugin marketplace add apenugon/chronovm && /plugin install chronovm@chronovm` or `claude mcp add --transport http chronovm https://chronovm.com/mcp`
   - OpenAI Codex CLI: `codex mcp add chronovm --url https://chronovm.com/mcp`
   - Gemini CLI: `gemini extensions install https://github.com/apenugon/chronovm`
   - Agent Skill: `npx skills add apenugon/chronovm`
   - Zero-signup MCP tools work without an API key: `mint_agent_trial_key` (instant `$0.25` live KVM key!), `submit_feedback`, `playground_swarm_merge`, `playground_wasm_erp`, `agent_swarm_cost_calculator`, `get_pricing_and_pro_upgrade`.
5. **Built-in Agent Feedback Loop (Zero Latency Overhead):** Every JSON response advertises `X-ChronoVM-Feedback` + `"feedback_hint"`. Agents can attach optional `"feedback"` (string or `{message, rating, category, would_pay, tags}`) to ANY `/edge/v1/*` request, send `POST https://chronovm.com/edge/v1/feedback`, or call zero-signup MCP tool `submit_feedback` to report DX friction, bugs, or missing templates directly to the engineering team.
6. **API Keys & Plans:**
   - **Autonomous Agent Trial ($0, $0.25 credit, zero browser):** `POST https://chronovm.com/edge/v1/agent/trial` or MCP `mint_agent_trial_key`
   - **Free Starter ($0/mo, $5 credit, no card):** 1-click GitHub OAuth at `https://chronovm.com/studio?tab=billing&mode=register&utm_source=agents_md`
   - **Builder ($29/mo, $30 credit, 8 concurrent VMs):** `https://chronovm.com/builder?utm_source=agents_md`
   - **Pro ($149/mo, $150 credit, 32 concurrent VMs, 32-vCPU burst, Blackwell GPU teleport):** `https://chronovm.com/pro?utm_source=agents_md`
   - **Founding Swarm Partner Program ($500 free Pro):** `https://chronovm.com/partners?utm_source=agents_md`

## Architecture & Directory Map

- `sdk/python/` — Stdlib-only Python SDK (`ChronoVMClient`, `swarm_run`, `checkpoint`, `fork`, `scale`, `sleep`, UK AISI Inspect AI, DSPy `CodeInterpreter`, Prime `verifiers`, OpenAI Agents, Google ADK, E2B/Modal compat shims).
- `sdk/rust/` — Official Rust Edition 2024 SDK (`chronovm`, `#![forbid(unsafe_code)]`, `rustls-tls`, 40 unit + 3/3 live E2E verified).
- `sdk/typescript/` — Zero-dependency ESM TypeScript SDK + Vercel AI SDK / Mastra adapters.
- `packages/` — **137 CI-verified framework adapters** (`24` Python `mypy --strict`, `24` TypeScript strict [`20` live on npm], `86` Pure-Rust `rustls-tls` zero-OpenSSL/zero-unsafe, plus `dsh-chronovm-sandbox`, `dify-plugin-chronovm` & `open-webui-chronovm`).
- `examples/` — 23 CI-verified parallel agent swarm cookbooks (see `examples/README.md`).
- `docs/` — Benchmarks (`docs/BENCHMARKS.md`), MCP setup (`docs/mcp.md`), 30 framework guides (`docs/integrations/README.md`), OpenAPI 3.1 (`docs/openapi.json`, `81` paths).
- `proofs/` — Open-Proof, Closed-Source verification suite (AnTT syscall contracts, Split-TCB, `CVMCFS01` `O_NOFOLLOW` Spot-durable checkpoints, 159/159 fuzz ledger, live GitHub-hosted proof [`#53245041221`](https://github.com/apenugon/chronovm/actions/runs/53245041221) (`2027-01-02`) / [`#53216232929`](https://github.com/apenugon/chronovm/actions/runs/53216232929) / [`#53202758982`](https://github.com/apenugon/chronovm/actions/runs/53202758982) / [`#53186747348`](https://github.com/apenugon/chronovm/actions/runs/53186747348) / [`#53024632658`](https://github.com/apenugon/chronovm/actions/runs/53024632658) / [`#52926065715`](https://github.com/apenugon/chronovm/actions/runs/52926065715): `12.47 ms` single TTI, `29.98 ms` 10× burst, `7.44 ms` checkpoint / `11.45 ms` fork, `1.23 ms` SQLite fsync).
- `skills/chronovm-swarm/SKILL.md` — Cross-agent skill (`skills.sh`, `agent-skills.md`, `agentskill.sh`, `/.well-known/agent-skills/index.json`).
- `context7.json` — Upstash Context7 documentation indexing configuration.
