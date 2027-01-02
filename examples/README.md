# ChronoVM Agent Swarm Cookbooks (23 CI-Verified Examples + Rust SDK Quickstart)

Every cookbook below runs out of the box with **zero signup (`--dry-run` / `--dry-run --json`)** or live against `https://chronovm.com`, and is type-checked (`mypy --strict` / `tsc` / `cargo clippy`) and verified on every push to `main` via [GitHub Actions (`verify.yml`)](https://github.com/apenugon/chronovm/actions/workflows/verify.yml).

> **Public Third-Party Proof ([Jan 2 Run #53314468030](https://github.com/apenugon/chronovm/actions/runs/53314468030) · [#53283483023](https://github.com/apenugon/chronovm/actions/runs/53283483023) · [#52926065715](https://github.com/apenugon/chronovm/actions/runs/52926065715)):** **`12.47 ms`** median (`11.33 ms` min; `9.76 ms` all-time min) Single TTI (`5/5 PASS`) · **`29.98 ms`** `10×` Concurrent Burst (`10/10 PASS`, `142.08 ms` wall) · `7.44 ms` Live Merkle CoW Checkpoint · `11.45 ms` Live CoW Fork (`7/7` Conformance, Isolation & REST CRUD PASS) · `32-vCPU` SMP in `42.59 ms` · **`162,601` SQLite `fsync` commits/s**.

## 10-Second Setup

```bash
# Python SDK (v0.4.10 on PyPI — zero external dependencies, PEP 561 typed)
pip install chronovm==0.4.10

# TypeScript / Node 22+ SDK (v0.4.11 live on npm — zero-dep strict ESM)
npm install chronovm@0.4.11

# Rust SDK (Edition 2024 — #![forbid(unsafe_code)], rustls-tls; auto-mints $0.25 trial key if unset)
cargo run --manifest-path sdk/rust/Cargo.toml --example quickstart

# Hosted Streamable HTTP MCP v0.4.22 (17 tools incl. 6 zero-signup · 7 prompts · 39 live resources)
claude mcp add --transport http chronovm https://chronovm.com/mcp
gemini extensions install https://github.com/apenugon/chronovm  # merged in Piebald-AI/awesome-gemini-cli
```

- **Instant Free API Key (`$5` credit, no card, unlimited seats):** [1-Click GitHub OAuth](https://chronovm.com/edge/auth/github/start?utm_source=examples_readme) · [Open Studio](https://chronovm.com/studio?tab=billing&mode=register) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=examples_readme) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=examples_readme) · [Interactive Cost Calculator](https://chronovm.com/?view=calculator)
- **Founding Swarm Partners (`$500` free Pro credits for builders & researchers):** [chronovm.com/partners](https://chronovm.com/partners)

---

## Browser, Web Research & Evaluation Swarms

| # | Cookbook | Stack | Key Superpowers | Quick Dry Run |
|---|---|---|---|---|
| **16** | [`deep-research-swarm/`](./deep-research-swarm/) | Zero-Dep Python Deep-Research Swarm | Parallel 4-track web/evidence synthesis in isolated Zen 5 KVM VMs, durable SQLite (`136,986` commits/s), `$0/hr` synthesis pause | `PYTHONPATH=sdk/python python3 examples/deep-research-swarm/swarm_deep_research.py --dry-run` |
| **22** | [`aws-strands-swarm/`](./aws-strands-swarm/) | AWS Strands Agents (`@tool` & `MCPClient`, zero-dep stdlib) | 3-role parallel specialist swarm (`analyst`/`verifier`/`reporter`) forked from 1 live Merkle CoW checkpoint, SHA-256 receipts, `$0/hr` idle | `python3 examples/aws-strands-swarm/swarm_strands.py --dry-run` |
| **21** | [`crewai-google-adk-swarm/`](./crewai-google-adk-swarm/) | CrewAI `BaseTool` & Google ADK `FunctionTool` (zero-dep stdlib) | 3-role parallel specialist swarm (`researcher`/`verifier`/`synthesizer`) forked from 1 live Merkle CoW checkpoint, SHA-256 receipts, `$0/hr` idle | `python3 examples/crewai-google-adk-swarm/swarm_crewai_adk.py --dry-run` |
| **20** | [`agno-autogen-swarm/`](./agno-autogen-swarm/) | Agno Toolkit & AutoGen (AG2) (zero-dep stdlib) | 3-role parallel specialist swarm (`researcher`/`verifier`/`synthesizer`) forked from 1 live Merkle CoW checkpoint, SHA-256 receipts, `$0/hr` idle | `python3 examples/agno-autogen-swarm/swarm_agno_autogen.py --dry-run --json` |
| **18** | [`inspect-ai-eval-swarm/`](./inspect-ai-eval-swarm/) | Inspect AI (`SandboxEnvironment` zero-dep stdlib) | Parallel eval swarm adapter (`sample_init`/`exec`/`read_file`/`write_file`/`checkpoint`/`fork`/`sample_cleanup`), SHA-256 receipts, `$0/hr` idle | `python3 examples/inspect-ai-eval-swarm/eval_swarm.py --dry-run` |
| **17** | [`n8n-dify-swarm/`](./n8n-dify-swarm/) | n8n (Importable JSON) & Dify OpenAPI | 1-click importable n8n parallel microVM swarm template (`12.47 ms` TTI, `$0/hr` HITL freeze) + Dify `openapi.json` (`82` paths) | `python3 examples/n8n-dify-swarm/validate_n8n_workflow.py --dry-run` |
| **11** | [`browser-use-swarm/`](./browser-use-swarm/) | Browser-Use / Playwright / Stagehand | `11.45 ms` isolated KVM browser fan-out, zero cookie cross-contamination, VMM SSRF firewall, per-worker spend caps | `PYTHONPATH=sdk/python python3 examples/browser-use-swarm/swarm_browser_use.py --dry-run` |
| **12** | [`huggingface-smolagents-swarm/`](./huggingface-smolagents-swarm/) | HuggingFace `smolagents` (`CodeAgent`) | Hardware KVM isolation replacing local `exec()`, `12.5 ms` dataset checkpoints, per-agent spend caps | `PYTHONPATH=sdk/python python3 examples/huggingface-smolagents-swarm/swarm_smolagents.py --dry-run` |
| **15** | [`llamaindex-dspy-swarm/`](./llamaindex-dspy-swarm/) | LlamaIndex & DSPy | Parallel RAG eval & prompt-optimization branches, `12.5 ms` corpus checkpoint → `16.1 ms` forks, `50 ms` 3-way prompt merge | `PYTHONPATH=sdk/python python3 examples/llamaindex-dspy-swarm/swarm_llamaindex_dspy.py --dry-run` |
| **8** | [`rlvr-swe-bench-swarm/`](./rlvr-swe-bench-swarm/) | RLVR / GRPO & SWE-bench | Best-of-N 4-vCPU SMP rollouts, verifiable DPO preference pairs, live `scale()`, `$0/hr` sleep | `PYTHONPATH=sdk/python python3 examples/rlvr-swe-bench-swarm/rlvr_rollout.py --dry-run` |
| **23** | [`prime-verifiers-rlvr/`](./prime-verifiers-rlvr/) | Prime Intellect `verifiers` (`ChronoVMBackend`, `22/22` Contract PASS) | Isolated bare-metal KVM RLVR/GRPO episode rollouts with CoW checkpoints & `$0/hr` freeze | `CHRONOVM_API_KEY=cvm_... PYTHONPATH=sdk/python python3 examples/prime-verifiers-rlvr/rlvr_verifiers.py` |

## Durable Background Workflows & CI Swarms

| # | Cookbook | Stack | Key Superpowers | Quick Dry Run |
|---|---|---|---|---|
| **19** | [`mastra-workspace-swarm/`](./mastra-workspace-swarm/) | Mastra `WorkspaceSandbox` (Node 22+ ESM) | Parallel 3-branch Mastra workspace fan-out (`7.44 ms` checkpoint + `11.45 ms` CoW forks, `$0/hr` idle freeze) | `node examples/mastra-workspace-swarm/swarm_mastra.mjs --dry-run` |
| **13** | [`trigger-dev-inngest-swarm/`](./trigger-dev-inngest-swarm/) | Trigger.dev & Inngest (Node 22+ ESM) | Idempotent `exec` keys across workflow retries, `16.1 ms` step forks, `$0/hr` sleep on `wait.forToken()` | `node examples/trigger-dev-inngest-swarm/swarm_workflow.mjs --dry-run` |
| **5** | [`temporal-durable-swarm/`](./temporal-durable-swarm/) | Temporal (`TemporalIdempotentActivity`) | Crash-safe durable workflows, Idempotent Action Outbox dedupe, `$0/hr` HITL freeze | `PYTHONPATH=sdk/python python3 examples/temporal-durable-swarm/swarm_temporal.py --dry-run` |
| **10** | [`github-actions-pr-swarm/`](./github-actions-pr-swarm/) | GitHub Actions PR CI | Parallel 4-vCPU fork-PR tests/lint/security swarm, `50 ms` 3-way merge, signed receipts | `PYTHONPATH=sdk/python python3 examples/github-actions-pr-swarm/pr_swarm.py --dry-run` |

## Multi-Agent Frameworks & Autonomous Coding Swarms

| # | Cookbook | Stack | Key Superpowers | Quick Dry Run |
|---|---|---|---|---|
| **1** | [`claude-code-agent-swarm/`](./claude-code-agent-swarm/) | Claude Agent SDK (`ClaudeAgentToolkit`) | Spend-capped worker proxy tokens (`cvm_wrk_*`), live `scale()`, `50 ms` 3-way merge, `$0/hr` HITL | `PYTHONPATH=sdk/python python3 examples/claude-code-agent-swarm/swarm_claude.py --dry-run` |
| **2** | [`openai-agents-swarm/`](./openai-agents-swarm/) | OpenAI Agents SDK (`OpenAIAgentsToolkit`) | Idempotent `chronovm_exec`, Tier-0 Wasm dispatch, live `scale()`, `50 ms` 3-way merge | `PYTHONPATH=sdk/python python3 examples/openai-agents-swarm/swarm_openai.py --dry-run` |
| **3** | [`langgraph-merkle-swarm/`](./langgraph-merkle-swarm/) | LangGraph (`LangGraphSandboxNode`) | Merkle-root state tokens in graph state, `16.1 ms` branch forks, `50 ms` 3-way merge | `PYTHONPATH=sdk/python python3 examples/langgraph-merkle-swarm/swarm_langgraph.py --dry-run` |
| **4** | [`vercel-ai-swarm/`](./vercel-ai-swarm/) | TypeScript / Vercel AI SDK (`createVercelAiTools`) | Zero-dep Node 22+ ESM swarm tools, Tier-0 Wasm, live `scale()`, `50 ms` merge | `node examples/vercel-ai-swarm/swarm_vercel.mjs --dry-run` |
| **9** | [`pydantic-ai-swarm/`](./pydantic-ai-swarm/) | PydanticAI & CrewAI | Hard HTTP 402 per-worker spend caps (`cvm_wrk_*`), Tier-0 Wasm pre-flight, `$0/hr` ChronoGate | `PYTHONPATH=sdk/python python3 examples/pydantic-ai-swarm/swarm_pydantic_ai.py --dry-run` |
| **14** | [`openhands-swe-swarm/`](./openhands-swe-swarm/) | OpenHands & SWE-Agent | Competing candidate patch solvers from `12.5 ms` repo checkpoint, 32-vCPU test bursts, `50 ms` merge | `PYTHONPATH=sdk/python python3 examples/openhands-swe-swarm/swarm_openhands.py --dry-run` |
| **6** | [`agent-swarm-3way-merge/`](./agent-swarm-3way-merge/) | Core SDK (`ChronoVMClient`) | End-to-end 3-way parallel workspace merge without `git merge` conflict loops | `PYTHONPATH=sdk/python python3 examples/agent-swarm-3way-merge/swarm_merge.py --dry-run` |
| **Rust** | [`sdk/rust/examples/quickstart.rs`](../sdk/rust/examples/quickstart.rs) | Official Rust Edition 2024 SDK (`chronovm`, `rustls-tls`) | Auto-trial fallback (`$0.25`), create, `exec`, Merkle CoW checkpoint + child fork (`2.71 ms` exec), destroy | `cargo run --manifest-path sdk/rust/Cargo.toml --example quickstart` |

## Reproducible Live Benchmarks

| # | Cookbook | Stack | What It Verifies | Quick Dry Run |
|---|---|---|---|---|
| **7** | [`benchmark-swarm/`](./benchmark-swarm/) | Zero-Dep Public Verifier (`verify_live_public.py`) | Exact script powering GitHub-hosted Runs `#52901973839` & `#52889476876`: live Single TTI, `10×` Burst, Merkle CoW Checkpoint + Fork, 32-vCPU SMP & `7/7` Conformance + REST CRUD | `python3 examples/benchmark-swarm/verify_live_public.py --dry-run` |
