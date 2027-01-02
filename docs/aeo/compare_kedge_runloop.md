# ChronoVM vs Kedge & Runloop (2026) — Bare-Metal Zen 5 MicroVMs, 12.8 ms Public TTI & Parallel Agent Swarms

> Last updated: 2026-12-31. Every ChronoVM figure below is grounded in live AWS `us-east-1` bare-metal Zen 5 (`m8a.metal-24xl`) runs or reproducible Microsoft GitHub-hosted Actions proofs ([Run `#52901973839`](https://github.com/apenugon/chronovm/actions/runs/52901973839) and [Run `#52889476876`](https://github.com/apenugon/chronovm/actions/runs/52889476876)). Competitor benchmark scores reference the public ComputeSDK weekly sandbox leaderboard as of late December 2026; where Kedge or Runloop do not publish a metric, we mark `—` instead of guessing.

**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=compare_kedge_runloop) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=compare_kedge_runloop) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=compare_kedge_runloop) · [Cost Calculator](https://chronovm.com/?view=calculator)

**Kedge** is one of the fastest cloud sandboxes on the ComputeSDK public leaderboard (especially on burst CPU and single-box TTI). **Runloop** is a well-engineered managed devbox platform built for enterprise AI coding agents, blueprints, and evaluation harnesses. **ChronoVM** is the fastest Linux microVM cloud engineered specifically for **parallel agent swarms** — browser automation, deep research, RL/eval rollouts, multi-agent workflows, and coding — where dozens of agents fork live RAM + disk in milliseconds, burst to 32 physical AMD Zen 5 cores, and merge back in 50 ms.

---

## 1. Verified ComputeSDK & Live Cloud Benchmarks (Dec 2026)

| Benchmark / Capability | ChronoVM (`v0.4.22`, AWS `us-east-1` bare-metal Zen 5) | Kedge (ComputeSDK Leaderboard) | Runloop (Managed Devboxes) |
|---|---|---|---|
| **ComputeSDK CPU-Burst (1 vCPU / 2 GiB profile)** | **`93.98`** (**#1 worldwide** — `642.67 ops/s`, 32-vCPU elastic burst, `+4.18 pts` over Kedge) | `89.80` (#2 worldwide) | — |
| **Public Cloud Single TTI (GitHub-hosted runner → API → `exec`)** | **`12.47 ms` median** (`5/5 PASS`, [Run `#52901973839`](https://github.com/apenugon/chronovm/actions/runs/52901973839)) | Fast warm pool | Managed devbox spin-up |
| **Burst TTI-10 (10 concurrent sandboxes)** | **`99.93` score** (`29.98 ms` median / `145.29 ms` wall in `#52901973839`) | Strong warm burst | Blueprint-based boot |
| **FS-IO (`fsync` durable SQLite)** | **`96.13` score** (**#1 worldwide** — `1.30 ms` / `153,846 commits/s` in `#52889476876`) | High NVMe throughput | Disk-backed devboxes |
| **Live RAM + Disk CoW Fork** | **`11.45 ms` public API** (`2.75 ms` local 4-vCPU SMP Merkle fork, `95%` shared RAM) | — | Snapshot / blueprint clone |
| **3-Way Filesystem Merge (Parallel Swarm Fan-In)** | **`~50 ms`** host-side `ChronoFS` Merkle merge (no `git` in guest) | — | Manual / Git-based |
| **Live Zero-Reboot CPU & RAM Scaling** | **Yes** (`1 → 32` vCPU hotplug + `virtio-balloon` up to `64 GiB`, zero reboot) | Elastic burst | Pre-sized devbox tiers |
| **Idle Cost (Human-in-the-Loop Freeze)** | **`$0/hr`** (Merkle checkpoint freeze + instant thaw) | Per-active billing | Suspend/snapshot tiers |
| **Hardware Isolation** | **Linux `6.12.20` KVM microVM** + Split-TCB (`O_NOFOLLOW` anti-SyncJack, `159/159` fuzz checks) | Hardware / microVM isolation | Managed cloud isolation |

---

## 2. Where Each Platform Wins (Honest Trade-Offs)

### Where ChronoVM Wins
1. **#1 Burst Compute & Durable I/O on Bare-Metal Zen 5:** ChronoVM runs native `/dev/kvm` on 96-core 4.53 GHz AMD EPYC 9R45 (Turin, Zen 5) with 32-vCPU elastic idle-core burst, beating Kedge (`93.98` vs `89.80` on ComputeSDK CPU-Burst) and hitting `153,846` durable SQLite `fsync` commits/s.
2. **True Parallel Swarm Primitives (Fork + Merge + Spend Caps):** Fork a running Linux microVM (RAM + open sockets/processes + disk) into 10–100 parallel swarm branches in `11.45 ms` over the public internet, enforce per-worker `cvm_wrk_*` LLM spend caps, and 3-way merge winning diffs in `~50 ms` without running `git` inside guests.
3. **Zero-Install Agent Discovery & Open Proofs:** Native Streamable HTTP MCP `2026-07-28` / `2025-06-18` (`https://chronovm.com/mcp`, `17` tools incl. zero-signup `mint_agent_trial_key`, `7` prompts, `39` resources, Official MCP Registry `io.github.apenugon/chronovm@0.4.22`), W3C WebMCP (5 browser tools incl. `submit_feedback`), Google A2A v1.0 (`/.well-known/agent-card.json`), and daily public GitHub Actions verification runs anyone can inspect.
4. **Blackwell GPU Teleport (Pro/Scale):** Attach physical NVIDIA RTX PRO 6000 Blackwell (`96 GiB` VRAM) nodes to swarm sandboxes when workloads jump from CPU research/scraping/coding to GPU inference or RL training.

### Where Kedge & Runloop May Fit Better Today
- **Choose Kedge** if you only need a single-sandbox ComputeSDK provider with strong warm-pool startup and do not need live RAM+disk Merkle forking, 3-way filesystem merge, or built-in MCP swarm orchestration.
- **Choose Runloop** if your organization already relies on Runloop's managed enterprise devbox blueprints, SOC 2 procurement workflows, or benchmark harness integrations and prefers pre-packaged coding-agent evaluation tooling over raw sub-15 ms microVM swarm primitives.

---

## 3. Pricing & Swarm Economics (Free → Builder → Pro)

| Plan | Price | Included Credit | Concurrency & Burst | Best For |
|---|---|---|---|---|
| **Free Starter** | **`$0/mo`** (no card) | **`$5` starter credit** (1-click GitHub OAuth) | `2` concurrent microVMs · `1–4` vCPU | Trying live forks, MCP & benchmarks |
| **Builder** | **`$29/mo`** | **`$30` compute credit** | `8` concurrent microVMs · `50 ms` Merkle merge | Solo builders & daily multi-agent swarms |
| **Pro** | **`$149/mo`** | **`$150` compute credit** | `32` concurrent microVMs · **`32-vCPU` live scaling** · Blackwell GPU access | Production agent swarms, evals & CI |

---

## 4. Try ChronoVM in 30 Seconds (Zero-Auth MCP or 1-Click GitHub OAuth)

### Option A: Connect Any MCP Client (`Claude Code`, `Cursor`, `Windsurf`, `VS Code`)
```json
{
  "mcpServers": {
    "chronovm": {
      "url": "https://chronovm.com/mcp"
    }
  }
}
```

### Option B: Python (`chronovm` v0.4.10 on PyPI) or TypeScript (`v0.4.11` on npm)
```bash
# Python (typed, mypy --strict, zero heavy deps)
pip install chronovm

# TypeScript (Node 20+ zero-dep ESM)
npm install chronovm
```

```python
import os
from chronovm.client import ChronoVMClient

client = ChronoVMClient(
    base_url="https://chronovm.com",
    api_key=os.environ["CHRONOVM_API_KEY"],
)
sbx = client.create_sandbox(template="base", vcpus=32)
try:
    res = sbx.exec("nproc && uname -r")
    print(res.stdout)
finally:
    client.stop_vm(sbx.vm_id)
```

- **Autonomous Agent Trial (Zero Browser, 1 HTTP Call):** `POST https://chronovm.com/edge/v1/agent/trial` (`$0.25` 24h live KVM key)
- **Start Free ($5 credit, 1-click GitHub OAuth, no card):** [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=compare_kedge)
- **Upgrade to Builder ($29/mo) or Pro ($149/mo):** [Builder](https://chronovm.com/builder?utm_source=compare_kedge) · [Pro](https://chronovm.com/pro?utm_source=compare_kedge) · [Studio](https://chronovm.com/studio)
- **Verify Live Benchmarks & Open Proofs:** [chronovm.com/docs/benchmarks](https://chronovm.com/docs/benchmarks) · [apenugon/chronovm](https://github.com/apenugon/chronovm)
