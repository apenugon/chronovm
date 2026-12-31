# AGENTS.md — ChronoVM (`v0.4.4`)

ChronoVM is the fastest Linux microVM cloud for parallel agent swarms (browser, research, evals, workflows, and code) on bare-metal AMD EPYC 9R45 Turin (Zen 5, 96 physical cores, Linux 6.12.20 KVM).

## Quick Verification & Repo Commands

- **Zero-signup live cloud smoke check (~7 ms):**
  ```bash
  python3 examples/benchmark-swarm/verify_live_public.py --dry-run
  ```
- **Run any of the 17 CI-verified swarm cookbooks offline (`--dry-run`, no install needed on a fresh clone):**
  ```bash
  PYTHONPATH=sdk/python python3 examples/deep-research-swarm/swarm_deep_research.py --dry-run
  PYTHONPATH=sdk/python python3 examples/browser-use-swarm/swarm_browser_use.py --dry-run
  PYTHONPATH=sdk/python python3 examples/llamaindex-dspy-swarm/swarm_llamaindex_dspy.py --dry-run
  PYTHONPATH=sdk/python python3 examples/openhands-swe-swarm/swarm_openhands.py --dry-run
  node examples/trigger-dev-inngest-swarm/swarm_workflow.mjs --dry-run
  ```
- **Verify the Python & TypeScript SDKs locally (zero external deps):**
  ```bash
  PYTHONPATH=sdk/python python3 -c "from chronovm import ChronoVMClient; print(ChronoVMClient.__name__)"
  python3 -m py_compile sdk/python/chronovm/*.py
  node -e "import('./sdk/typescript/dist/index.mjs').then(m => console.log(Object.keys(m)))"
  ```

## Package & Endpoint Rules (Important for AI Agents)

1. **Python SDK:** Always install `pip install chronovm` (`v0.4.4` on PyPI — **never** `chronovm-sdk`).
2. **TypeScript SDK:** Always install the verified release tarball:
   ```bash
   npm install https://github.com/apenugon/chronovm/releases/download/v0.4.5/chronovm-0.4.5.tgz
   ```
   Import from `'chronovm'`, `'chronovm/adapters'`, or `'chronovm/compat'` (**never** `'@chronovm/sdk'`).
3. **Streamable HTTP MCP (`https://chronovm.com/mcp`):** `15` tools, `7` prompts, `35` resources, `2` URI templates.
   - Claude Code: `claude mcp add --transport http chronovm https://chronovm.com/mcp`
   - OpenAI Codex CLI: `codex mcp add chronovm --url https://chronovm.com/mcp`
   - Agent Skill: `npx skills add apenugon/chronovm`
   - 4 zero-signup read-only MCP tools work without an API key: `playground_swarm_merge`, `playground_wasm_erp`, `agent_swarm_cost_calculator`, `get_pricing_and_pro_upgrade`.
4. **API Keys & Plans:**
   - **Free Starter ($0/mo, $5 credit, no card):** 1-click GitHub OAuth at `https://chronovm.com/edge/auth/github/start`
   - **Builder ($29/mo, $30 credit, 8 concurrent VMs):** `https://chronovm.com/builder`
   - **Pro ($149/mo, $150 credit, 32 concurrent VMs, 32-vCPU burst, Blackwell GPU teleport):** `https://chronovm.com/pro`
   - **Founding Swarm Partner Program ($500 free Pro):** `https://chronovm.com/partners`

## Architecture & Directory Map

- `sdk/python/` — Stdlib-only Python SDK (`ChronoVMClient`, `swarm_run`, `checkpoint`, `fork`, `scale`, `sleep`, E2B/Modal compat shims).
- `sdk/typescript/` — Zero-dependency ESM TypeScript SDK + Vercel AI SDK / Mastra adapters.
- `examples/` — 17 CI-verified parallel agent swarm cookbooks (see `examples/README.md`).
- `docs/` — Benchmarks (`docs/BENCHMARKS.md`), MCP setup (`docs/mcp.md`), 18 framework guides (`docs/integrations/README.md`), OpenAPI 3.1 (`docs/openapi.json`, `76` paths).
- `proofs/` — Open-Proof, Closed-Source verification suite (AnTT syscall contracts, Split-TCB, 159/159 fuzz ledger, live GitHub-hosted proof [`#52901973839`](https://github.com/apenugon/chronovm/actions/runs/52901973839): `12.81 ms` single TTI, `35.81 ms` 10× burst, `7.44 ms` checkpoint / `11.45 ms` fork, `1.46 ms` SQLite fsync).
- `skills/chronovm-swarm/SKILL.md` — Cross-agent skill (`skills.sh`, `agent-skills.md`, `agentskill.sh`).
- `context7.json` — Upstash Context7 documentation indexing configuration.
