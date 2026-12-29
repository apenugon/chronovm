# Contributing to ChronoVM (SDKs, Cookbooks, MCP & Open Proofs)

Welcome! This repository hosts ChronoVM's public **Python & TypeScript SDKs**, **Remote MCP stdio bridge**, **runnable Agent Swarm cookbooks**, **documentation & benchmarks**, and **Open-Proof verification artifacts**.

> **Note:** ChronoVM uses an **Open Proof, Closed Source** model — the proprietary KVM VMM, ChronoFS engine, and multi-tenant edge runtime are closed-source, while all client SDKs, MCP adapters, swarm cookbooks, and formal proof/fuzz artifacts live here.

## High-Value Contributions

1. **Agent Swarm Cookbooks (`examples/`):** New runnable examples for emerging agent frameworks (CrewAI, AutoGen, Mastra, PydanticAI, Codex, OpenCode, etc.).
   - Python examples MUST pass `mypy --strict` and include a zero-dependency `--dry-run` mode.
   - TypeScript/Node examples MUST run cleanly on Node 22+ with `--dry-run` and pass `node --check`.
2. **SDK & MCP Bridge Improvements (`sdk/python`, `sdk/typescript`, `mcp-server`):** Typed wrappers, ergonomic helpers, and zero-dependency reliability improvements.
3. **Benchmarks & Open-Proof Checks (`examples/benchmark-swarm`, `proofs/`):** Reproducible swarm latency, memory bandwidth, or security verification checks.

## Local Verification Before Opening a PR

All pull requests are automatically validated by `.github/workflows/verify.yml`:

```bash
# 1. Strict Python type checking
MYPYPATH=sdk/python mypy --strict sdk/python/chronovm examples/*/*.py

# 2. Zero-signup cookbook dry runs
PYTHONPATH=sdk/python python3 examples/benchmark-swarm/bench_swarm.py --dry-run --json
PYTHONPATH=sdk/python python3 examples/rlvr-swe-bench-swarm/rlvr_rollout.py --dry-run --json
node examples/vercel-ai-swarm/swarm_vercel.mjs --dry-run

# 3. TypeScript SDK build & MCP bridge syntax check
(cd sdk/typescript && npm install && npm run build)
node --check mcp-server/bin/chronovm-mcp.mjs
```

## Questions & Live Sandbox

- Try ChronoVM live in 30s (zero signup): [chronovm.com/#playground](https://chronovm.com/#playground)
- Connect via Remote MCP: `claude mcp add --transport http chronovm https://chronovm.com/mcp`
- Security disclosures: see [SECURITY.md](./SECURITY.md) (`security@chronovm.com`).
