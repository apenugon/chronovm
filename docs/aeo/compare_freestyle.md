# ChronoVM vs Freestyle.sh & Blaxel (2026) — Agent Swarms, 2 ms Live SMP Forks & 3-Way Merkle Merge

> Last updated: 2026-12-30. ChronoVM numbers are grounded in
> `bench/agent37_comparison_results.json`, `bench/security_fuzz_results.json`,
> `docs/SECURITY_WHITEPAPER.md`, or a documented live-measurement run. Freestyle.sh
> and Blaxel numbers are from their published docs/pricing as of late 2026. Where
> they publish no fork/merge latency at all, we put `—` instead of inventing one.

**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=compare_freestyle) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=compare_freestyle) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=compare_freestyle) · [Cost Calculator](https://chronovm.com/?view=calculator)

Freestyle.sh gives you ephemeral dev VMs and Git-backed web preview
environments. Blaxel gives you fast-resume (~25 ms) standby agent sandboxes.
Both are credible platforms aimed at agent workloads. ChronoVM is built
specifically for **parallel agent swarms** that need live RAM + disk branching, not
just fast cold starts. This is the head-to-head, with no marketing padding.

## 1. Fork / Resume Latency — Warm Fork vs Fast Wake

| Operation                              | ChronoVM                                  | Freestyle.sh   | Blaxel                 |
|----------------------------------------|-------------------------------------------|-----------------|------------------------|
| Public cloud TTI & CoW fork (GitHub-hosted [Run #52901973839](https://github.com/apenugon/chronovm/actions/runs/52901973839)) | **`12.47 ms` TTI · `11.45 ms` CoW fork (`6/6` PASS)** | — | — |
| 1-vCPU live fork (warm, RAM + disk)    | **`1.54 ms`** (median)                    | —               | —                      |
| 4-vCPU / 8 GiB live SMP Merkle fork    | **`2.751 ms`** (median, 5-run p50)        | —               | —                      |
| 2nd-gen checkpoint → child fork        | **`4.012 ms` → `3.901 ms`**               | —               | —                      |
| Standby resume / wake                  | n/a (fork is the primary path)            | dev-VM create   | **`~25 ms`** fast resume |

Blaxel's ~25 ms fast resume is a genuinely good number for the wake problem: a
warmed, paused sandbox coming back. But a resume is not a fork. Resuming one
sandbox restores *that* sandbox; ChronoVM's `2.751 ms` live SMP fork fans out *N
children* of a running VM with full RAM + `ChronoFS` disk state at `95%`
shared-page dedup — and it chains across generations (`4.012 ms` checkpoint →
`3.901 ms` child fork). Freestyle's primitive is environment provisioning, not
fork latency.

**Winner: ChronoVM** for swarm fan-out (16 children ≈ ~44 ms of total fork
latency). **Blaxel wins** the single-sandbox interactive wake case at `~25 ms`,
on a shipping product.

## 2. Verified Benchmark Rankings (2026-12-30 production, ComputeSDK)

**Environment:** AWS `us-east-1` `m8a.metal-24xl` bare-metal 96-core 4.53 GHz AMD EPYC 9R45 Turin (Zen 5), 375 GiB DDR5, native `/dev/kvm`, Linux `6.12.20`, Node `v24.14.1`. Commit `fe03f9c`, self-measured via ComputeSDK open harnesses while PR `#1609` awaits merge. Competitor CPU-Burst scores are published weekly ComputeSDK public leaderboard scores as of `2026-12-29`.

### 2a. CPU-Burst (1 vCPU / 2 GiB profile)

| Provider | Score | Notes |
|---|---|---|
| **ChronoVM** (32-vCPU elastic idle-core burst on 96 physical Zen 5 cores) | **93.98** | **#1 worldwide** — 40.49x burst headroom, `642.67 ops/s`, 0 OOMs; beats Kedge `89.80` |
| **Freestyle** | **76.71** | |
| Sprites | 75.55 | |
| Boat | 74.08 | |
| Vercel | 65.71 | |
| Cloudflare | 62.51 | |
| Cubicle | 57.35 | |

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
`2026-12-29`. Freestyle (`76.71`) is the closest competitor in this field but
still trails ChronoVM's `93.98` CPU-Burst score by `17.27` points — an honest gap,
though Freestyle leads every competitor we share a leaderboard with.

## 3. Multi-Branch Merge — 3-Way Merkle vs Git Backplanes

Both reconcile parallel work through Git: Freestyle's whole model is Git-backed
preview environments (branch → environment); Blaxel agent state that must be
combined is typically committed/pushed. For a 16-worker coding swarm all mutating
one repo, that means conflict markers land on humans. ChronoFS is a zero-ext4
Merkle filesystem where every fork is a CoW overlay on a shared Merkle tree:

| Metric               | ChronoVM (`ChronoFS`)     | Freestyle.sh         | Blaxel                |
|-----------------------|-----------------------------|-----------------------|------------------------|
| 3-way merge (E2E)      | **`~50 ms`**                | Git branch / PR flow  | app code + Git         |
| Host-side diff         | **`9 us`**                  | n/a                   | n/a                    |
| Merge conflicts        | **zero** (tree-level CoW)   | standard Git conflicts | standard Git conflicts |

**Winner: ChronoVM** — native, for swarm workloads. Freestyle wins when your
unit of work *is* a Git branch: its preview tooling around branches is exactly
right for PR-per-agent workflows with human review.

## 3. Live Zero-Downtime Vertical Scaling vs Recreate

Neither competitor resizes in place; the microVM pattern is recreate/restart at
a new shape. ChronoVM resizes a **running** VM via
`POST /edge/v1/sandboxes/:id/scale`:

| Operation                                   | ChronoVM                       | Freestyle / Blaxel |
|----------------------------------------------|---------------------------------|---------------------|
| vCPU hotplug `1 <-> 8`                       | **`5.7 ms`**, live, no reboot   | recreate / restart  |
| RAM shrink `8192 -> 2048 MiB`                | reclaims **`6.00 GiB`** (`MADV_DONTNEED`) | n/a |
| RAM grow `2048 -> 8192 MiB`                  | **`323 ms`**, zero reboot       | recreate / restart  |
| Live Net kbps + Disk IOPS token buckets      | **yes**                         | static per-shape    |

Swarm pattern: fork 16 workers small, hotplug the 2 that found work to 8 vCPU,
balloon-shrink the idle 14, hand `6+ GiB` each back — no guest reboot anywhere.

**Winner: ChronoVM** — live vertical scaling is a different class of primitive.

## 4. Raw Performance & Public Verification

| Metric               | ChronoVM                            | Freestyle.sh   | Blaxel |
|-----------------------|--------------------------------------|-----------------|--------|
| STREAM Triad (4 vCPU / 8 GiB) | **`97,890.7 MB/s`** | — | — |
| Adversarial fuzz      | **`159/159`** checks, `0` crashes    | not published   | not published |
| Formal verification   | **AnTT machine-checked proofs**       | none published  | none published |

Neither publishes comparable figures, so the honest claim is narrower: ChronoVM
measures **97,890.7 MB/s** STREAM Triad on a 4-vCPU / 8 GiB guest VM (AWS `us-east-1` `m8i.4xlarge`; `49,538.5 MB/s` on AMD Zen 5), and its
verification posture — AnTT formal proof verdicts + the 159-check fuzz report —
is **public while the source is closed** ("Open Proof, Closed Source") at
[github.com/apenugon/chronovm/tree/main/proofs](https://github.com/apenugon/chronovm/tree/main/proofs).
If a comparable audit trail matters to your eval, this is the only one of the
three you can read today.

## 5. Heterogeneous Runtime: Tier 0 Wasm + Tier 1 KVM + ChronoGate

| Tier | Runtime         | Latency      | Cost (Pro)               | Use case                           |
|------|------------------|--------------|---------------------------|-------------------------------------|
| 0    | **ChronoWasm**   | **`<0.5 ms`**  | **`$0.50 / 1M calls`**   | Validation, schema checks           |
| 1    | **KVM MicroVM**  | `2.751 ms` fork | **`$0.015/hr`** active 4 vCPU / 8 GB | Compilers, subprocesses |
| HITL | **ChronoGate**   | `~2 ms` wake | **`$0.00/hr`** frozen     | Human approval, diff review         |

Freestyle and Blaxel are single-tier: every sandbox is the same runtime class.
ChronoVM routes 80% of routine checks to fuel-metered Tier 0 Wasm and parks HITL
approvals at `$0/hr` — a cost structure neither competitor ships.

## 6. Pricing — Pro Plan Economics

| Dimension       | ChronoVM                                        | Freestyle.sh     | Blaxel              |
|------------------|--------------------------------------------------|-------------------|----------------------|
| Active compute   | **`$0.015/hr`** 4 vCPU / 8 GB on Pro             | usage-based       | usage-based          |
| Idle / paused    | **`$0.00/hr`** (ChronoGate freeze)               | billed per env    | standby billing      |
| Free Starter     | **`$5` credit**, 2 sandboxes, [GitHub OAuth](https://chronovm.com/studio?tab=billing&mode=register) | — | — |
| Builder ($29/mo) | **`$30/mo` credit**, 8 sandboxes, `2.75 ms` forks, 8-worker swarms + `50 ms` merge | — | — |
| Pro plan         | **`$149/mo`** + **`$150`** credit                 | per-usage / teams | startup + usage tiers |
| Pro concurrency  | **32 concurrent** sandboxes, 16-worker swarms + 3-way merge, **Blackwell GPU teleport** | per-org limits | per-org limits |

Pro's `$149/mo` bundles `$150` of compute credit — at `$0.015/hr` active,
**~10,000 hours** of 4 vCPU / 8 GiB, enough for a 16-worker swarm at ~520
hrs/month. Freestyle and Blaxel bill more cleanly for "one environment per PR"
and "one standby agent" shapes; ChronoVM is engineered for N-way fan-out with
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
result = client.swarm_run(workers, mode="merge")   # ChronoFS 3-way merge

base.scale(vcpus=8, mem_mib=16384)                  # live hotplug, 5.7 ms
base.sleep()                                        # $0/hr idle freeze
```

MCP (Streamable HTTP), for Claude Code / Cursor / Windsurf / any MCP client:
point at **`https://chronovm.com/mcp`** (Official MCP Registry `io.github.apenugon/chronovm`,
incl. zero-signup `playground_swarm_merge`, `agent_swarm_cost_calculator`, `sandbox_scale`,
`wasm_run`, and `get_pricing_and_pro_upgrade`).

## 8. When to Pick Freestyle.sh / Blaxel vs ChronoVM (Candid)

**Pick Freestyle.sh when:**

- Your workflow is **PR-per-agent with Git-backed preview environments** — that
  is exactly what it is built for, and humans reviewing preview URLs beat humans
  reading Merkle merge logs.
- You want **ephemeral dev VMs for interactive human development** alongside
  agents, with mature environment lifecycle tooling.

**Pick Blaxel when:**

- You need **single-sandbox fast resume (`~25 ms`)** for conversational agents and
  it covers your wake budget.
- Your agents are mostly **long-lived and independent**, never needing 3-way
  merge or live vertical scaling.

**Pick ChronoVM when:**

- You run **10–100 parallel coding-agent swarms** and need `2.751 ms` live SMP
  forks with RAM + disk, not provisioning or single-sandbox resume.
- Workers mutate a **shared repo** and you need `~50 ms` / `9 us` 3-way Merkle
  merge instead of Git conflict loops.
- You need **live zero-downtime scaling** (`5.7 ms` vCPU hotplug, `6.00 GiB`
  balloon reclaim) with no reboots.
- You want **`$0/hr` HITL freezes** (ChronoGate) and per-worker LLM spend caps
  (`cvm_wrk_*`, hard `402`).
- You need **Blackwell GPU teleport** (Pro), **Tier 0 Wasm** at `$0.50/1M`, or a
  **public AnTT proof + 159-check fuzz report** to audit before buying.
- Your budget is swarm-shaped: **`$149/mo` Pro with `$150` credit**.

## 9. Honest Tradeoffs

Where ChronoVM **loses** today:

1. **Compliance & external audit timeline.** ChronoVM's Split-TCB edge/auth/DB runs on standard audited `rustc` + PostgreSQL 16 FORCE RLS while the AnTT-proved Rattle VMM awaits external third-party pentest (planned Q1–Q2 2027) and SOC 2 Type II (late 2027).
2. **Single-region.** ChronoVM is currently single-region; multi-region is on the roadmap.
3. **Git ergonomics.** Freestyle's branch→preview flow is the most natural fit
   for human-in-the-loop PR review; ChronoVM merges on the host and you push.
4. **Conversational wake.** Blaxel's ~25 ms resume is purpose-built for
   chat-shaped agents; ChronoVM's auto-sleep wake (`~2 ms`) is newer.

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
- 5-Minute Migration Guide: [chronovm.com/docs/migrate](https://chronovm.com/docs/migrate)
- Agent swarms guide: [docs_agent_swarms.md](/docs/agent-swarms)
- Full LLM reference: [llms-full.txt](/llms-full.txt)
- Benchmarks: [docs_benchmarks.md](/docs/benchmarks)
- MCP guide: [docs_mcp.md](/docs/mcp)
- Comparison: Fly.io Sprites — [compare_fly_sprites.md](/compare/fly-sprites)
- Comparison: E2B — [compare_e2b.md](/compare/e2b)
- Proofs: [github.com/apenugon/chronovm/tree/main/proofs](https://github.com/apenugon/chronovm/tree/main/proofs)
- MCP endpoint: `https://chronovm.com/mcp`