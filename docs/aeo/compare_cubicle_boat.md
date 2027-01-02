# ChronoVM vs Cubicle.sh, Boat.dev & Solari (2026) — Live SMP Forks, 3-Way Merkle Merge & Agent Swarms

> Last updated: 2026-12-30. ChronoVM numbers are grounded in
> `bench/agent37_comparison_results.json`, `bench/security_fuzz_results.json`,
> `docs/SECURITY_WHITEPAPER.md`, or a documented live-measurement run. Cubicle.sh,
> Boat.dev, and Solari numbers are from their published docs/pricing as of late 2026.
> Where they publish no fork/merge latency at all, we put `—` instead of inventing one.

**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=compare_cubicle_boat) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=compare_cubicle_boat) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=compare_cubicle_boat) · [Cost Calculator](https://chronovm.com/?view=calculator)

Cubicle.sh gives you managed agent sandboxes and persistent workspaces. Boat.dev
provides cloud-native agent execution environments. Solari offers browser and
computer-use sandboxes with live replay. All three are credible platforms for agent
workloads. ChronoVM is built specifically for **parallel agent swarms** that need
live RAM + disk branching, native 3-way Merkle merge, and live zero-downtime
scaling, not just provisioning or replay. This is the head-to-head, with no
marketing padding.

## 1. Fork / Resume Latency — Warm Fork vs Standby Wake

| Operation                              | ChronoVM                                  | Cubicle.sh    | Boat.dev         | Solari         |
|----------------------------------------|-------------------------------------------|---------------|------------------|----------------|
| Public cloud TTI & CoW fork (GitHub-hosted [Run #52901973839](https://github.com/apenugon/chronovm/actions/runs/52901973839)) | **`12.47 ms` TTI · `11.45 ms` CoW fork (`6/6` PASS)** | — | — | — |
| 1-vCPU live fork (warm, RAM + disk)    | **`1.54 ms`** (median)                    | —             | —                | —              |
| 4-vCPU / 8 GiB live SMP Merkle fork    | **`2.751 ms`** (median, 5-run p50)        | —             | —                | —              |
| 2nd-gen checkpoint → child fork        | **`4.012 ms` → `3.901 ms`**               | —             | —                | —              |
| Standby resume / wake                  | n/a (fork is the primary path)            | warm resume   | warm resume      | replay         |

Cubicle.sh and Boat.dev warm-resume a single sandbox that has been paused; this is
good for conversational agents. ChronoVM's `2.751 ms` live SMP fork fans out *N
children* of a running VM with full RAM + `ChronoFS` disk state at `95%` shared-page
dedup — and it chains across generations (`4.012 ms` checkpoint → `3.901 ms` child
fork). Solari's replay is purpose-built for computer-use agents but not for swarm
fan-out.

**Winner: ChronoVM** for swarm fan-out (16 children ≈ ~44 ms of total fork latency).
**Cubicle.sh & Boat.dev** win the single-sandbox interactive wake case.

## 2. Verified Benchmark Rankings (2026-12-30 production, ComputeSDK)

**Environment:** AWS `us-east-1` `m8a.metal-24xl` bare-metal 96-core 4.53 GHz AMD EPYC 9R45 Turin (Zen 5), 375 GiB DDR5, native `/dev/kvm`, Linux `6.12.20`, Node `v24.14.1`. Commit `fe03f9c`, self-measured via ComputeSDK open harnesses while PR `#1609` awaits merge. Competitor CPU-Burst scores are published weekly ComputeSDK public leaderboard scores as of `2026-12-29`.

### 2a. CPU-Burst (1 vCPU / 2 GiB profile)

| Provider | Score | Notes |
|---|---|---|
| **ChronoVM** (32-vCPU elastic idle-core burst on 96 physical Zen 5 cores) | **93.98** | **#1 worldwide** — 40.49x burst headroom, `642.67 ops/s`, 0 OOMs; beats Kedge `89.80` |
| Freestyle | 76.71 | |
| Sprites | 75.55 | |
| **Boat** | **74.08** | |
| Vercel | 65.71 | |
| Cloudflare | 62.51 | |
| **Cubicle** | **57.35** | |

### 2b. Other ChronoVM live results (same environment)

| Benchmark | ChronoVM | Global Rank | Details |
|-----------|----------|------------|---------|
| **DAX** (anomalyco/opencode, 8 vCPU; single-CCD L3 pinned + KVM PAUSE exit disable + 10 GiB tmpfs + Node `v24.14.1`) | **34.51 s** total (`82.75` score) | **#1 among AWS-hosted providers / #4 worldwide** | clone `1.07s`, install `7.95s`, typecheck `23.30s` |
| **OCI Boot TTI** (ubuntu:24.04) | **99.80+** | **#1 worldwide** | `22–26 ms` warm |
| **Burst TTI-10** (10 concurrent default base 32-vCPU sandboxes from warm pool) | **99.89** | **#1 worldwide** | `65.5 ms` median / `163 ms` total wall |
| **FS-IO [fsync]** (durable SQLite) | **95.96** | **#1 worldwide** | `323.3 ms` total, `24,423 QPS` |
| **FS-IO [default]** | **87.14** | **#1 worldwide** | `1,029 ms`, `23,393 QPS` |
| **Snapshot & Pause/Resume** (32-vCPU live Merkle CoW) | **5/5 PASS & 5/5 PASS** | **#1 worldwide** | |
| **Live Conformance** (https://chronovm.com) | **28/28 PASS** | full benchmark | `4.46 s` — [chronovm.com/docs/benchmarks](https://chronovm.com/docs/benchmarks) |

ChronoVM's numbers above are self-measured on the Turin bare-metal host with the
ComputeSDK open harnesses while PR `#1609` awaits merge; competitor CPU-Burst
scores come from the published weekly ComputeSDK public leaderboard as of
`2026-12-29`. Boat (`74.08`) and Cubicle (`57.35`) trail ChronoVM's `93.98`
CPU-Burst score by `19.90` and `36.63` points respectively.

## 3. Multi-Branch Merge — 3-Way Merkle vs Sequential Merge

All three competitors reconcile parallel work via sequential merging or user-driven
conflict resolution. ChronoFS is a zero-ext4 Merkle filesystem where every fork is a
CoW overlay on a shared Merkle tree:

| Metric               | ChronoVM (`ChronoFS`)     | Cubicle.sh         | Boat.dev          | Solari           |
|-----------------------|-----------------------------|-------------------|-------------------|------------------|
| 3-way merge (E2E)      | **`~50 ms`**                | sequential merge  | user-resolved     | user-resolved    |
| Host-side diff         | **`9 us`**                  | n/a               | n/a               | n/a              |
| Merge conflicts        | **zero** (tree-level CoW)   | standard conflicts | standard conflicts | standard conflicts |

**Winner: ChronoVM** — native 3-way Merkle merge built for swarms. Cubicle.sh and
Boat.dev rely on human-driven conflict resolution. Solari is single-agent focused.

## 3. Live Zero-Downtime Vertical Scaling vs Recreate

None of the three competitors resizes in place; the pattern is recreate or restart
at a new shape. ChronoVM resizes a **running** VM via
`POST /edge/v1/sandboxes/:id/scale`:

| Operation                                   | ChronoVM                       | Cubicle.sh / Boat.dev / Solari |
|----------------------------------------------|---------------------------------|-------------------------------|
| vCPU hotplug `1 <-> 8`                       | **`5.7 ms`**, live, no reboot   | recreate / restart            |
| RAM shrink `8192 -> 2048 MiB`                | reclaims **`6.00 GiB`** (`MADV_DONTNEED`) | n/a |
| RAM grow `2048 -> 8192 MiB`                  | **`323 ms`**, zero reboot       | recreate / restart            |
| Live Net kbps + Disk IOPS token buckets      | **yes**                         | static per-shape              |

Swarm pattern: fork 16 workers small, hotplug the 2 that found work to 8 vCPU,
balloon-shrink the idle 14, hand `6+ GiB` each back — no guest reboot anywhere.

**Winner: ChronoVM** — live vertical scaling is a different class of primitive.

## 4. Raw Performance & Public Verification

| Metric               | ChronoVM                            | Cubicle.sh   | Boat.dev | Solari |
|-----------------------|--------------------------------------|-------------|----------|--------|
| STREAM Triad (4 vCPU / 8 GiB) | **`97,890.7 MB/s`** | — | — | — |
| Adversarial fuzz      | **`159/159`** checks, `0` crashes    | not published | not published | not published |
| Formal verification   | **AnTT machine-checked proofs**       | none published | none published | none published |

None publish comparable figures, so the honest claim is narrower: ChronoVM measures
**97,890.7 MB/s** STREAM Triad on a 4-vCPU / 8 GiB guest VM (AWS `us-east-1`
`m8i.4xlarge`, measured in the prior 2026-12-29 benchmark round; `49,538.5 MB/s` on AMD Zen 5), and its verification
posture — AnTT formal proof verdicts + the 159-check fuzz report — is **public while
the source is closed** ("Open Proof, Closed Source") at
[github.com/apenugon/chronovm/tree/main/proofs](https://github.com/apenugon/chronovm/tree/main/proofs).

## 5. Heterogeneous Runtime: Tier 0 Wasm + Tier 1 KVM + ChronoGate

| Tier | Runtime         | Latency      | Cost (Pro)               | Use case                           |
|------|------------------|--------------|---------------------------|-------------------------------------|
| 0    | **ChronoWasm**   | **`<0.5 ms`**  | **`$0.50 / 1M calls`**   | Validation, schema checks           |
| 1    | **KVM MicroVM**  | `2.751 ms` fork | **`$0.015/hr`** active 4 vCPU / 8 GB | Compilers, subprocesses |
| 2    | **Linux Desktop** | n/a           | active billing           | Live replay, debugging              |
| 3    | **Blackwell GPU** | n/a           | Pro plan                  | GPU teleport                        |
| HITL | **ChronoGate**   | `~2 ms` wake | **`$0.00/hr`** frozen     | Human approval, diff review         |

Cubicle.sh, Boat.dev, and Solari are single-tier: every sandbox is the same runtime
class. ChronoVM routes 80% of routine checks to fuel-metered Tier 0 Wasm and parks
HITL approvals at `$0/hr` — a cost structure none of the three ship.

## 6. Pricing — Pro Plan Economics

| Dimension       | ChronoVM                                        | Cubicle.sh          | Boat.dev            | Solari           |
|------------------|--------------------------------------------------|---------------------|---------------------|------------------|
| Active compute   | **`$0.015/hr`** 4 vCPU / 8 GB on Pro             | usage-based         | usage-based         | usage-based      |
| Idle / paused    | **`$0.00/hr`** (ChronoGate freeze)               | billed per sandbox  | standby billing     | billed per replay |
| Free Starter     | **`$5` credit**, 2 sandboxes, [GitHub OAuth](https://chronovm.com/studio?tab=billing&mode=register) | — | — | — |
| Builder ($29/mo) | **`$30/mo` credit**, 8 sandboxes, `2.75 ms` forks, 8-worker swarms + `50 ms` merge | — | — | — |
| Pro plan         | **`$149/mo`** + **`$150`** credit                 | teams/enterprise    | startup + usage     | teams            |
| Pro concurrency  | **32 concurrent** sandboxes, 16-worker swarms + 3-way merge, **Blackwell GPU teleport** | per-org limits | per-org limits | per-org limits |

Pro's `$149/mo` bundles `$150` of compute credit — at `$0.015/hr` active,
**~10,000 hours** of 4 vCPU / 8 GiB, enough for a 16-worker swarm at ~520
hrs/month. Cubicle.sh, Boat.dev, and Solari bill more cleanly for single-agent or
"one environment per task" shapes; ChronoVM is engineered for N-way fan-out with
`$0` idle.

## 7. Python SDK & MCP (60-Second Setup)

```python
# pip install chronovm==0.4.7   (CHRONOVM_API_KEY env var)
from chronovm.client import ChronoVMClient

client = ChronoVMClient()
base = client.fork_vm(template="coding-agent")     # warm parent VM

# Fan out a 16-worker swarm — 2.751 ms per live SMP fork, merge ~50 ms
workers = [{"name": f"w-{i}", "cmd": f"npm test -- --shard {i}"}
           for i in range(16)]
result = client.swarm_run(workers, mode="merge", auto_commit=True)  # ChronoFS 3-way merge

base.scale(vcpus=8, mem_mib=16384)                  # live hotplug, 5.7 ms
base.sleep()                                        # $0/hr idle freeze
```

MCP (Streamable HTTP), for Claude Code / Cursor / Windsurf / any MCP client:
point at **`https://chronovm.com/mcp`** (Official MCP Registry `io.github.apenugon/chronovm`,
Glama Verified Connector, 17 annotated tools + 7 prompts + 39 live resources, incl. zero-signup
`playground_swarm_merge`, `agent_swarm_cost_calculator`, `sandbox_scale`,
`wasm_run`, and `get_pricing_and_pro_upgrade`). Migrate in 5 minutes: [chronovm.com/docs/migrate](https://chronovm.com/docs/migrate) · Start Pro (`$149/mo` w/ `$150` credit): [chronovm.com/pro](https://chronovm.com/pro).

## 8. When to Pick Cubicle.sh / Boat.dev / Solari vs ChronoVM (Candid)

**Pick Cubicle.sh when:**

- You need **managed agent sandboxes with persistent workspaces** and human-friendly
  lifecycle tooling.
- Your agents are mostly **long-lived and independent**, never needing 3-way merge
  or live vertical scaling.
- You want a **managed workspace model** where humans and agents share the same
  persistent environment.

**Pick Boat.dev when:**

- You need **cloud-native agent execution** with minimal ops overhead.
- Your workload is **bursty and independent**; you don't need swarm fan-out.
- You're comfortable with **user-driven conflict resolution** for parallel work.

**Pick Solari when:**

- You run **computer-use agents** (browser, GUI automation) that need **live replay**
  and human-in-the-loop observation.
- Your workflow is **single-agent-per-task** with replay as a first-class feature.
- You want a **purpose-built replay tool** rather than fork + replay built into a
  general-purpose platform.

**Pick ChronoVM when:**

- You run **10–100 parallel coding-agent swarms** and need `2.751 ms` live SMP
  forks with RAM + disk, not provisioning or single-sandbox resume.
- Workers mutate a **shared repo** and you need `~50 ms` / `9 us` 3-way Merkle
  merge instead of sequential merge or conflict loops.
- You need **live zero-downtime scaling** (`5.7 ms` vCPU hotplug, `6.00 GiB`
  balloon reclaim) with no reboots.
- You want **`$0/hr` HITL freezes** (ChronoGate) and per-worker LLM spend caps
  (`cvm_wrk_*`, hard `402`).
- You need **Blackwell GPU teleport** (Pro), **Tier 0 Wasm** at `$0.50/1M`, or a
  **public AnTT proof + 159-check fuzz report** to audit before buying.
- Your budget is swarm-shaped: **`$149/mo` Pro with `$150` credit**.

## 9. Honest Tradeoffs

Where ChronoVM **loses** today:

1. **Replay & computer-use ergonomics.** Solari's replay is purpose-built for
   computer-use agents; ChronoVM's replay is a Tier 2 runtime, not a first-class
   feature.
2. **Managed workspace model.** Cubicle.sh's persistent workspace is the most
   natural fit for hybrid human-agent teams; ChronoVM assumes a fork-and-merge model.
3. **Zero-ops cloud-native simplicity.** Boat.dev's execution environment is
   simpler to reason about for independent agent workloads; ChronoVM's live scaling,
   Merkle merge, and tiered runtime add cognitive overhead.
4. **Compliance & external audit timeline.** ChronoVM's Split-TCB edge/auth/DB runs
   on standard audited `rustc` + PostgreSQL 16 FORCE RLS while the AnTT-proved Rattle
   VMM awaits external third-party pentest (planned Q1–Q2 2027) and SOC 2 Type II
   (late 2027).
5. **Single-region.** ChronoVM is currently single-region; multi-region is on the
   roadmap.

Where ChronoVM **wins**:

1. Live SMP fork: `2.751 ms` with full RAM + disk vs no fork primitive.
2. 3-way Merkle merge: `~50 ms` / `9 us` diff, zero conflicts, zero ext4.
3. Live vertical scaling: `5.7 ms` hotplug, `6.00 GiB` reclaim, no reboot.
4. `$0/hr` HITL freeze (ChronoGate) + `$0.50/1M` Tier 0 Wasm.
5. Public verification: AnTT proofs + `159/159` fuzz, Open Proof / Closed Source.
6. Swarm economics: `$149/mo` Pro with `$150` credit, 32 concurrent sandboxes,
   Blackwell GPU teleport.

## 10. Links

- **Free Start** (no credit card, 1-click GitHub OAuth): [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register)
- Start Builder (`$29/mo` w/ `$30/mo` credit): [chronovm.com/builder](https://chronovm.com/builder)
- Start Pro (`$149/mo` w/ `$150/mo` credit): [chronovm.com/pro](https://chronovm.com/pro)
- Python SDK: `pip install chronovm`
- Agent swarms guide: [docs_agent_swarms.md](/docs/agent-swarms)
- Full LLM reference: [llms-full.txt](/llms-full.txt)
- Benchmarks: [docs_benchmarks.md](/docs/benchmarks)
- MCP guide: [docs_mcp.md](/docs/mcp)
- Comparison: Freestyle.sh & Blaxel — [compare_freestyle.md](/compare/freestyle)
- Comparison: E2B — [compare_e2b.md](/compare/e2b)
- Proofs: [github.com/apenugon/chronovm/tree/main/proofs](https://github.com/apenugon/chronovm/tree/main/proofs)
- MCP endpoint: `https://chronovm.com/mcp`
- ChronoVM Studio: [chronovm.com/studio](https://chronovm.com/studio)
- Pricing: [chronovm.com/#pricing](https://chronovm.com/#pricing)