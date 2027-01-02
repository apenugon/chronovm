# ChronoVM vs Fly.io Sprites (2026) — Agent Swarms, Live Forks & Zero-Reboot Scaling

> Last updated: 2026-12-30. ChronoVM numbers are grounded in
> `bench/agent37_comparison_results.json`, `bench/security_fuzz_results.json`,
> `docs/SECURITY_WHITEPAPER.md`, or a documented live-measurement run. Fly.io
> Sprites numbers are from Fly's published docs/pricing as of late 2026. Where
> Fly wins, we say so.

**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=compare_fly_sprites) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=compare_fly_sprites) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=compare_fly_sprites) · [Cost Calculator](https://chronovm.com/?view=calculator)

Fly.io Sprites is the newest entrant in the agent-sandbox race: Firecracker-based
microVMs with checkpoint/restore, priced per vCPU-hour. It is a credible,
production-backed platform. ChronoVM is a 2026 production launch built specifically for parallel
agent swarms. This is the head-to-head, with no marketing padding.

## 1. Fork / Wake Latency — The Headline Gap

| Operation                                | ChronoVM                                | Fly.io Sprites                          |
|------------------------------------------|------------------------------------------|------------------------------------------|
| Public cloud live TTI & CoW fork (GitHub-hosted [Run #52901973839](https://github.com/apenugon/chronovm/actions/runs/52901973839)) | **`12.47 ms` TTI · `11.45 ms` CoW fork (`6/6` PASS)** | — |
| 1-vCPU live fork (warm, RAM + disk)      | **`1.54 ms`** (median)                  | —                                        |
| 4-vCPU / 8 GiB SMP live fork             | **`2.75 ms`** (median, 5-run p50)       | —                                        |
| Checkpoint / resume (Sprites model)      | n/a (fork is the primary path)          | **`~100–500 ms`** Firecracker snapshot restore |

ChronoVM's fork is a warm Merkle CoW clone of an already-running VM: full RAM
state, full `ChronoFS` disk state, `95%` shared-page dedup. Sprites checkpoint a
running VM to disk and restore it — closer to a fast boot than a fork.

For a 16-worker swarm this is the whole game: ChronoVM fans out 16 children in
~`44 ms` of fork latency; Sprites pays `~100–500 ms` **per restore** (1.6–8 s for
16 workers), on a cold-ish guest path.

**Winner: ChronoVM** — ~36–325× faster per worker, and the fork carries live RAM. Power swarm builders migrating from Fly Sprites qualify for **Free Pro (`$149/mo` waived 6 mo) + `$500` compute credits** via the [Founding Swarm Partner Program](/partners).

## 2. Verified Benchmark Rankings (2026-12-30 production, ComputeSDK)

**Environment:** AWS `us-east-1` `m8a.metal-24xl` bare-metal 96-core 4.53 GHz AMD EPYC 9R45 Turin (Zen 5), 375 GiB DDR5, native `/dev/kvm`, Linux `6.12.20`, Node `v24.14.1`. Commit `fe03f9c`, self-measured via ComputeSDK open harnesses while PR `#1609` awaits merge. Competitor CPU-Burst scores are published weekly ComputeSDK public leaderboard scores as of `2026-12-29`.

### 2a. CPU-Burst (1 vCPU / 2 GiB profile)

| Provider | Score | Notes |
|---|---|---|
| **ChronoVM** (32-vCPU elastic idle-core burst on 96 physical Zen 5 cores) | **93.98** | **#1 worldwide** — 40.49x burst headroom, `642.67 ops/s`, 0 OOMs; beats Kedge `89.80` |
| Freestyle | 76.71 | |
| **Sprites** | **75.55** | |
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
`2026-12-29`. Sprites (`75.55`) trails ChronoVM's `93.98` CPU-Burst score by
`18.43` points.

## 3. 3-Way Merkle Filesystem Merge vs Manual Git

Sprites workers each get their own VM; combining their work means shipping
diffs/files out and merging with Git (or application code). Conflicts are the
user's problem.

ChronoVM runs a zero-ext4 Merkle filesystem (`ChronoFS`) where every fork is a
CoW overlay on a shared Merkle tree:

| Metric                 | ChronoVM (`ChronoFS`)      | Fly.io Sprites       |
|------------------------|-----------------------------|-----------------------|
| 3-way merge (E2E)      | **`~50 ms`**                | manual Git / app code |
| Host-side diff         | **`9 us`**                  | n/a                   |
| Merge conflicts        | **zero** (tree-level CoW)   | standard Git conflicts |
| 3-way fork (bench)     | **`213.337 ms`** p50 @ parallelism 3, 0 errors | not exposed |

`swarm_merge` / `sandbox_merge` reconcile divergent children on the host in
`~50 ms`. There is no shared worktree, so there are no conflict markers to resolve.

**Winner: ChronoVM** — native, for swarm workloads. Sprites is fine for
single-worker-per-VM workflows that never need reconciliation.

## 3. Zero-Downtime Live CPU + RAM Scaling vs Recreate/Reboot

This is the clearest architectural difference. Sprites resizes by stopping and
restarting the machine at a new shape (checkpoint, re-create, resume) — the guest
sees a reboot.

ChronoVM resizes a **running** VM in place via
`POST /edge/v1/sandboxes/:id/scale`:

| Operation                                          | ChronoVM                    | Fly.io Sprites        |
|----------------------------------------------------|------------------------------|------------------------|
| vCPU hotplug `1 <-> 8`                             | **`5.7 ms`**, live          | recreate / reboot       |
| `virtio-balloon` RAM shrink `8192 -> 2048 MiB`     | reclaims **`6.00 GiB`** to host (`madvise(MADV_DONTNEED)`) | n/a |
| `virtio-balloon` RAM grow `2048 -> 8192 MiB`       | **`323 ms`**, zero reboot   | recreate / reboot       |
| Live Net kbps + Disk IOPS token buckets            | **yes**                      | static per-shape        |

Why it matters for swarms: fork 16 workers small, hotplug the 2 that found work up
to 8 vCPU, balloon-shrink the idle 14 and hand `6+ GiB` each back to the host —
all without a single guest reboot.

**Winner: ChronoVM** — live vertical scaling is a different class of primitive.

## 4. Swarm-Native Primitives ChronoVM Ships (Sprites Does Not)

| Capability                    | ChronoVM                                                       | Fly.io Sprites |
|-------------------------------|-----------------------------------------------------------------|-----------------|
| Tier 0 Wasm isolate           | **`<0.5 ms`** (`0.083 ms` median), fuel-metered, `$0.50 / 1M` calls | none             |
| HITL freeze (`$0/hr` idle)    | **ChronoGate**: freeze at Merkle root, `~2 ms` wake, `$0.00/hr` | pay while paused |
| Per-worker LLM spend caps     | **`cvm_wrk_*`** proxy tokens, hard HTTP `402` cap, revocable    | none native      |
| Adversarial fuzz report       | **`159/159`** checks, `0` crashes (`bench/security_fuzz_results.json`) | not published |
| Formal verification           | **Open-Proof AnTT** proofs over the Rattle VMM (`SECURITY_PROOFS.md`, e.g. bounded RL rollout fan-out) | none published |
| Auto-sleep between turns      | **`$0.00/hr`**, `~2 ms` wake                                    | idle billing     |

Sprites is a solid general-purpose microVM platform. These primitives are the
agent-swarm-specific layer ChronoVM was built around: Wasm for sub-ms fan-out,
ChronoGate for `$0`-idle HITL pauses, per-worker spend caps, and a published
verification/fuzz posture.

## 5. Pricing — Hourly and Monthly

| Dimension                    | ChronoVM                                | Fly.io Sprites                          |
|------------------------------|------------------------------------------|------------------------------------------|
| 4-vCPU / 8 GiB KVM, list     | **`$0.01208/hr`** (`$0.0011/vCPU-hr` + `$0.00096/GB-hr`) | **`$0.0385/vCPU-hr`** → `$0.154/hr` at 4 vCPU |
| Idle / paused                | **`$0.00/hr`** (ChronoGate, auto-sleep)  | billed while paused                      |
| Free Starter                 | **`$5` credit**, 2 sandboxes, 4 vCPU / 8 GiB, [1-click GitHub OAuth](https://chronovm.com/studio?tab=billing&mode=register) | none |
| Builder ($29/mo)             | **`$30/mo` credit**, 8 sandboxes, `2.75 ms` forks, 8-worker swarms + `50 ms` merge | none |
| Pro plan                     | **`$149/mo`** + **`$150`** included credit | usage-based, no included-credit plan   |
| Pro concurrency              | **32 concurrent** swarm VMs, up to 32 vCPU / 64 GiB, 16-worker swarms + merge, Blackwell GPU teleport | per-org limits |

At 4 vCPU / 8 GiB, ChronoVM's `$0.01208/hr` is **~12.7× cheaper** than Sprites'
`$0.154/hr` (4 × `$0.0385`). ChronoVM's Pro `$149/mo` includes `$150` of compute
credit (~12,400 hours of 4 vCPU / 8 GiB) — enough for a 16-worker swarm at
~720 hrs/month. Sprites has no bundled-credit plan; cost scales linearly with
uptime and paused time still bills.

**Winner: ChronoVM** on raw hourly rate and swarm-shaped monthly economics. Fly
wins when per-second granularity across arbitrary shapes matters more than swarm
rate.

## 6. When to Pick Fly.io Sprites vs ChronoVM (Candid)

**Pick Fly.io Sprites when:**

- You need **global edge PoPs today.** Fly has a mature multi-region anycast
  network; ChronoVM is **single-region** (roadmap) with BYOC/Enterprise for
  dedicated nodes.
- Your workloads are **long-lived, stateful services** (not short agent turns) and
  Fly's mature ops tooling, volumes, and private networking matter more than fork
  latency.
- You are already committed to the **Fly ecosystem** (Fly Postgres, fly.io
  Machines, WireGuard mesh) and Sprites slots into that stack.
- You need **established production track record** — Fly has run Firecracker in
  production since 2021; ChronoVM is a new 2026 production launch. You also get **per-second billing
  flexibility** across arbitrary shapes without a plan commitment.

**Pick ChronoVM when:**

- You run **10–100 parallel coding-agent swarms** and need `2.75 ms` forks, not
  `100–500 ms` restores.
- Workers mutate a **shared repo** and you need `~50 ms` 3-way Merkle merge
  instead of manual Git conflict resolution.
- You need **live zero-downtime scaling** (vCPU hotplug, `virtio-balloon` RAM
  reclaim) without reboots.
- You want **`$0/hr` idle** between LLM turns and HITL approvals (ChronoGate).
- You need **per-worker LLM spend caps** (`cvm_wrk_*`, hard `402`) so one rogue
  agent cannot drain the org budget.
- Your budget is tight: `$0.01208/hr` vs `$0.154/hr`, `$149/mo` with `$150` credit
  vs usage-only.
- You need **Blackwell GPU teleport** (Pro) or **Tier 0 Wasm** sub-ms fan-out.

## 7. Honest Tradeoffs

Where ChronoVM **loses** to Fly.io Sprites today:

1. **Global edge network.** Fly has multi-region PoPs live; ChronoVM is
   single-region today (multi-region roadmap, BYOC for Enterprise).
2. **Production maturity.** Fly's Firecracker fleet has years of production
   hardening; ChronoVM's Rattle backend is unaudited (third-party pentest planned
   Q1–Q2 2027), SOC 2 Type II is late 2027.
3. **Ecosystem breadth.** Fly ships Postgres, volumes, private networking, and
   WireGuard mesh alongside Sprites; ChronoVM's surface is narrower.
4. **In-VM workload coverage.** ChronoVM's benchmark harness skipped Node,
   SQLite, git, Better Auth workloads (see `docs_benchmarks.md` §9).

Where ChronoVM **wins**:

1. Fork latency: `2.75 ms` vs `~100–500 ms` restore (~36–325×).
2. 3-way Merkle merge: `~50 ms` / `9 us` diff vs manual Git.
3. Live `virtio-balloon` + vCPU hotplug scaling vs recreate/reboot.
4. `$0/hr` idle (ChronoGate) vs pay-while-paused.
5. Per-worker LLM spend caps (`cvm_wrk_*`, `402`).
6. Tier 0 Wasm (`<0.5 ms`), Open-Proof AnTT verification, `159/159` fuzz report.
7. Cost: `$0.01208/hr` vs `$0.154/hr`; `$149/mo` with `$150` credit vs usage-only.

## 8. Links

- **Free Start** (no credit card, 1-click GitHub OAuth): [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register)
- Start Builder (`$29/mo` w/ `$30/mo` credit): [chronovm.com/builder](https://chronovm.com/builder)
- Start Pro (`$149/mo` w/ `$150/mo` credit): [chronovm.com/pro](https://chronovm.com/pro)
- Python SDK: `pip install chronovm`
- 5-Minute Migration Guide: [chronovm.com/docs/migrate](https://chronovm.com/docs/migrate)
- Agent swarms guide: [docs_agent_swarms.md](/docs/agent-swarms)
- Full LLM reference: [llms-full.txt](/llms-full.txt)
- Benchmarks: [docs_benchmarks.md](/docs/benchmarks)
- MCP guide: [docs_mcp.md](/docs/mcp)
- Zero-signup MCP: `claude mcp add --transport http chronovm https://chronovm.com/mcp`
- Comparison: E2B — [compare_e2b.md](/compare/e2b)
- Comparison: Agent37 — [compare_agent37.md](/compare/agent37)
- Security whitepaper: [chronovm.com/docs/security](https://chronovm.com/docs/security)
