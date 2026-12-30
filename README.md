# ChronoVM — Live Linux MicroVMs Built for Agent Swarms

![ChronoVM — Live computers that branch like Git](./assets/og-chronovm.png)

**Fork live Linux 6.12 microVMs (including 4-vCPU / 8 GiB SMP) in ~2.7 ms with 95% shared Merkle RAM. 3-way merge parallel swarm edits in 50 ms. Resize CPU & RAM live with zero reboot. Freeze at $0/hr during LLM or human waits.**

[![CI Verify](https://github.com/apenugon/chronovm/actions/workflows/verify.yml/badge.svg)](https://github.com/apenugon/chronovm/actions/workflows/verify.yml)
[![PyPI](https://img.shields.io/pypi/v/chronovm?color=34d399)](https://pypi.org/project/chronovm/)
[![Live Playground](https://img.shields.io/badge/Try_Live_30s-chronovm.com-34d399)](https://chronovm.com/#playground)
[![Official MCP Registry](https://img.shields.io/badge/MCP_Registry-io.github.apenugon%2Fchronovm-blue)](https://registry.modelcontextprotocol.io/v0/servers?search=chronovm)
[![ChronoVM MCP connector](https://glama.ai/mcp/connectors/io.github.apenugon/chronovm/badges/score.svg)](https://glama.ai/mcp/connectors/io.github.apenugon/chronovm)
[![Security Whitepaper](https://img.shields.io/badge/Open_Proof-159%2F159_Fuzz_Pass-brightgreen)](https://chronovm.com/docs/security)
[![ComputeSDK Adapter](https://img.shields.io/badge/ComputeSDK-PR_%231609-6366f1)](https://github.com/computesdk/computesdk/pull/1609)

---

## Why Agent Swarms Run on ChronoVM

| Capability | ChronoVM | E2B | Daytona | Agent37 | Modal |
|---|---|---|---|---|---|
| **Live Full-State Fork (RAM + Disk)** | **1.54 ms (1 vCPU) / 2.75 ms (4 vCPU / 8 GiB)** | ~150 ms | ~90–200 ms | ~30,000 ms (disk reboot) | ~300–1,000 ms |
| **3-Way Parallel Swarm Merge** | **~50 ms** (`9 µs` host Merkle diff) | — | — | Manual / Git | — |
| **Zero-Downtime Live CPU + RAM Scaling** | **Yes (`1↔8` vCPU + `virtio-balloon` `MADV_DONTNEED`)** | Reboot | Reboot | Reboot | Container restart |
| **Memory Bandwidth (4 vCPU / 8 GiB)** | **97,890.7 MB/s** STREAM Triad (`3.15×` Agent37) | — | — | 31,055 MB/s | — |
| **In-VM HTTPS (`github.com` / `api.github.com`)** | **11.52 ms / 10.01 ms** (`2.3×–3.0×` faster) | — | — | 34.3 ms / 22.71 ms | — |
| **Tier 0 Wasm Capability Isolate** | **<0.5 ms** (`$0` idle, `$0.50/1M` calls) | — | — | — | — |
| **Idle Cost During LLM / HITL Waits** | **$0.00/hr** (Merkle freeze) | Billed | Billed | Auto-pause | Scale-to-zero |
| **Per-Worker LLM Spend Caps** | **Yes (`cvm_wrk_*` hard HTTP 402)** | — | — | — | — |
| **Active 4-vCPU / 8 GiB KVM Rate** | **$0.015/hr** (50% cheaper) | $0.05+/hr | $0.05+/vCPU-hr | $0.0301/hr | $0.071+/hr |

### Verified AWS `us-east-1` ComputeSDK Benchmarks ([Full Methodology](./docs/BENCHMARKS.md))

| Benchmark | ChronoVM (`https://chronovm.com`) | Standing |
|---|---|---|
| **Filesystem API Throughput (`40 KiB → 128 MiB`)** | **`100.00 / 100`** (`rankScore 200.0`, `128 MiB` in `1.98 s`) | **`#1` worldwide** (`+12.46` pts) |
| **Burst Survival (`5×`, `60 s` idle)** | **`99.99`** (`100%` alive, `7.1 ms` med wake, `2.1 ms` destroy) | **`#1` worldwide** (`+0.07` pts) |
| **Burst TTI (`10×` concurrent)** | **`99.90`** (`9.7 ms` med, `11.5 ms` p95, `13.6 ms` wall, `10/10`) | **`#1` worldwide** (`+0.30` pts) |
| **OCI Boot TTI (`ubuntu:24.04`)** | **`99.83`** (`9.8 ms` med, `11.4 ms` p95, `1.8–3.2 ms` create) | **`#1` worldwide** (`+0.04` pts) |
| **Snapshot / FS Snapshot / Pause-Resume / Fidelity** | **`99.93`** · **`99.94`** · **`99.91`** · **`99.84`** (`100%` state) | **`#1` worldwide** (4×) |
| **Reliability (`20×` create → exec → destroy)** | **`100.0%`** (`20/20`, `63.4 ms` p50) | **`#1` worldwide** (`5.8×` faster) |
| **Filesystem I/O (`fsync` durable SQLite)** | **`94.61`** (`453.7 ms`) | **`#1` worldwide** (`+2.01` pts) |
| **OS & CI Capabilities (Docker-in-KVM) + Conformance** | **`60/60` PASS** · **`5/5` Docker** · **`28/28` Conformance PASS** (`3.27 s`) | **Tied `#1`** |

---

## 1-Command MCP Setup (Zero Signup Required to Benchmark)

### Claude Code
```bash
claude mcp add --transport http chronovm https://chronovm.com/mcp
```

### Cursor / Windsurf / Claude Desktop (`mcp.json`)
```json
{
  "mcpServers": {
    "chronovm": {
      "url": "https://chronovm.com/mcp"
    }
  }
}
```

Or run the local zero-dependency stdio bridge (`mcp-server/bin/chronovm-mcp.mjs`). Full guide: **[chronovm.com/docs/mcp](https://chronovm.com/docs/mcp)**.

---

## Quickstart SDKs (v0.4.0)

### Python (`chronovm` — Live on PyPI · Claude Agent SDK, OpenAI Agents SDK, LangGraph, Temporal)
```bash
pip install chronovm
```
*(1-click GitHub OAuth API key at **[chronovm.com/studio](https://chronovm.com/studio)** — Builder `$29/mo` w/ `$30` credit · Pro `$149/mo` w/ `$150` credit + RTX PRO 6000 Blackwell GPU teleportation.)*
```python
import os
from chronovm import ChronoVM

cvm = ChronoVM(api_key=os.environ["CHRONOVM_API_KEY"])
sbx = cvm.create_sandbox(template="smp-4vcpu", vcpus=4, mem_mib=8192)  # 2.75 ms live SMP fork
sbx.exec("pytest -n 4")
sbx.scale(vcpus=1, mem_mib=2048, net_mbps=50)  # live zero-reboot shrink (reclaims 6 GiB)
sbx.sleep()  # $0/hr while waiting on LLM
```

### TypeScript (`@chronovm/sdk` — Vercel AI SDK, OpenAI Agents SDK, Claude Agent SDK)
```bash
npm i github:apenugon/chronovm
```
```ts
import { ChronoVM, createVercelAiTools } from '@chronovm/sdk';

const cvm = new ChronoVM({ edgeUrl: 'https://chronovm.com', token: process.env.CHRONOVM_API_KEY });
const { tools } = createVercelAiTools(cvm);
```

---

## Runnable Agent Swarm Cookbooks (`mypy --strict`, zero-dep `--dry-run` or live)

| Cookbook | Framework | Superpowers Demonstrated |
|---|---|---|
| [`examples/claude-code-agent-swarm/`](./examples/claude-code-agent-swarm/) | Claude Agent SDK (`ClaudeAgentToolkit`) | 2.75 ms SMP fan-out, spend-capped worker proxy tokens, live `scale()`, 50 ms 3-way merge, `$0/hr` HITL freeze |
| [`examples/openai-agents-swarm/`](./examples/openai-agents-swarm/) | OpenAI Agents SDK (`OpenAIAgentsToolkit`) | Idempotent `chronovm_exec` + `auto_sleep`, Tier 0 Wasm dispatch, live `scale()`, 50 ms 3-way merge |
| [`examples/langgraph-merkle-swarm/`](./examples/langgraph-merkle-swarm/) | LangGraph (`LangGraphSandboxNode`, `MerkleCheckpoint`) | Merkle-root state tokens in graph state, ~2.75 ms branch forks, live `scale()`, 3-way merge |
| [`examples/vercel-ai-swarm/`](./examples/vercel-ai-swarm/) | TypeScript / Vercel AI SDK (`createVercelAiTools`) | Dynamic ESM zero-dep `--dry-run` or live: 2.75 ms SMP fan-out, Tier 0 Wasm, live `scale()`, 50 ms merge |
| [`examples/temporal-durable-swarm/`](./examples/temporal-durable-swarm/) | Temporal (`TemporalIdempotentActivity`) | Crash-safe durable workflows, Idempotent Action Outbox dedupe, 2.75 ms SMP forks, live `scale()`, `$0/hr` HITL freeze |
| [`examples/agent-swarm-3way-merge/`](./examples/agent-swarm-3way-merge/) | Core SDK (`ChronoVMClient`) | End-to-end 3-way parallel repo merge without `git merge` conflicts |
| [`examples/benchmark-swarm/`](./examples/benchmark-swarm/) | Self-Benchmark Harness (`bench_swarm.py`) | Reproduce live 4-vCPU SMP fork, Tier 0 Wasm, live `scale()`, 3-way merge & Pro ROI (`--dry-run` / `--json` / live) |
| [`examples/rlvr-swe-bench-swarm/`](./examples/rlvr-swe-bench-swarm/) | RLVR / GRPO & SWE-bench (`rlvr_rollout.py`) | Best-of-N 4-vCPU SMP patch rollouts, verifiable DPO preference pairs, live `scale()`, `$0/hr` sleep & Pro ROI |
| [`examples/pydantic-ai-swarm/`](./examples/pydantic-ai-swarm/) | PydanticAI & CrewAI (`swarm_pydantic_ai.py`) | Spend-capped worker proxy tokens (`cvm_wrk_*`), Tier-0 Wasm pre-flight, 2.75 ms SMP 3-way merge, `$0/hr` ChronoGate HITL |
| [`examples/github-actions-pr-swarm/`](./examples/github-actions-pr-swarm/) | GitHub Actions PR CI (`pr_swarm.py` + `.yml`) | Parallel 4-vCPU fork-PR tests/lint/security/fix swarm, 50 ms 3-way merge, `$GITHUB_STEP_SUMMARY` signed receipt & CI ROI |

Full multi-framework guide: **[chronovm.com/docs/claude-code-swarms](https://chronovm.com/docs/claude-code-swarms)** · Cursor / Windsurf / OpenCode MCP guide: **[chronovm.com/docs/cursor-windsurf-swarms](https://chronovm.com/docs/cursor-windsurf-swarms)** ([local](./docs/cursor-windsurf-swarms.md)) · RLVR / GRPO / SWE-bench Rollout Swarms: **[chronovm.com/docs/rl-eval-swarms](https://chronovm.com/docs/rl-eval-swarms)** ([local](./docs/rl-eval-swarms.md)) · 5-Minute Migration from E2B / Daytona / Modal / Agent37: **[chronovm.com/docs/migrate](https://chronovm.com/docs/migrate)** ([local](./docs/migrate.md)) · GitHub Actions PR & CI Swarms: **[chronovm.com/docs/github-actions-swarms](https://chronovm.com/docs/github-actions-swarms)** ([local](./docs/github-actions-swarms.md)) · PydanticAI & CrewAI Spend-Capped Swarms: **[chronovm.com/docs/pydantic-ai-crewai-swarms](https://chronovm.com/docs/pydantic-ai-crewai-swarms)** ([local](./docs/pydantic-ai-crewai-swarms.md)) · Agent Swarm architecture: **[chronovm.com/docs/agent-swarms](https://chronovm.com/docs/agent-swarms)**.

---

## Plans Built for Swarm Scale

- **Free Starter ($0/mo — No Credit Card):** `$5` starter credit · 2 concurrent sandboxes · up to 4 vCPU / 8 GiB · `$0/hr` idle sleep ([1-Click GitHub OAuth Start](https://chronovm.com/edge/auth/github/start))
- **Builder ($29/mo — Solo & Small Swarms):** **`$30/mo` included compute credit** · **8 concurrent sandboxes** · **4 vCPU / 8 GiB live SMP forks (`2.75 ms`)** · **8-worker swarms + 50 ms 3-way merge** · **live zero-reboot scaling & `$0/hr` HITL freeze** ([Start Builder](https://chronovm.com/builder))
- **Pro ($149/mo — Most Popular):** **`$150/mo` included compute credit** · **32 concurrent sandboxes** · **4–8 vCPU / 8–16 GiB live SMP forks** · **live zero-downtime `virtio-balloon` scaling** · **16-worker parallel swarms + 50 ms 3-way merge** · **Blackwell GPU teleport** · **ChronoGate `$0`-idle HITL freeze** ([Start Pro](https://chronovm.com/pro))
- **Scale ($999/mo):** `$1,000/mo` credit · 128 concurrent sandboxes · dedicated warm pools · priority Blackwell GPUs

Start in 30 seconds at **[chronovm.com](https://chronovm.com)** · Read our candid **[Security Whitepaper](https://chronovm.com/docs/security)** · Full LLM reference: **[chronovm.com/llms-full.txt](https://chronovm.com/llms-full.txt)**.

---

## Open Proof, Closed Source

ChronoVM keeps its core VMM and Merkle OS runtime proprietary while publishing our **AnTT machine-checked syscall contracts, formal verification verdict, deployed binary hash, and live 159-check adversarial fuzz suite** in [`proofs/`](./proofs/) and at **[chronovm.com/docs/security](https://chronovm.com/docs/security)**.
