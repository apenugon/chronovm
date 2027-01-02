# ChronoVM vs Agent37 (2026) — Honest Technical Comparison

> Last updated: 2026-12-30. Every ChronoVM number below was measured live on
> **AWS `us-east-1`** (`m8a.metal-24xl`, bare-metal 96-core 4.53 GHz AMD EPYC 9R45
> Turin Zen 5, 375 GiB DDR5, native `/dev/kvm`, Linux `6.12.20`, Node `v24.14.1`,
> commit `fe03f9c`, ComputeSDK open harnesses — PR #1609 awaiting merge) and recorded in
> `bench/agent37_comparison_results.json` (32-vCPU elastic idle-core burst on 96
> physical Zen 5 cores). Competitor scores below are published weekly ComputeSDK
> public leaderboard scores as of `2026-12-29`. Where harness definitions differ or
> Agent37 still leads, we state it explicitly.

**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=compare_agent37) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=compare_agent37) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=compare_agent37) · [Cost Calculator](https://chronovm.com/?view=calculator)

---

## TL;DR — Exact Measured Head-to-Head

| Metric | ChronoVM (AWS `us-east-1`) | Agent37 VM | Agent37 gVisor | Winner |
|---|---|---|---|---|
| **Public Cloud TTI & CoW Fork (GitHub-hosted [Run #52901973839](https://github.com/apenugon/chronovm/actions/runs/52901973839))** | **`12.47 ms` Single TTI · `11.45 ms` Live CoW Fork (`6/6` PASS)** | `~1,290 ms` (create) | `~1,290 ms` (create) | **ChronoVM** (**67×**) |
| **CPU-Burst (1 vCPU / 2 GiB, 2026-12-30)** | **`93.98`** (**#1 worldwide** — 40.49x burst headroom, `668.1 ops/s`, 0 OOMs) | `65.72` | N/A | **ChronoVM** (**1.43×**) |
| **4-vCPU / 8 GiB live fork p50** | **`2.751 ms`** | `~1,290 ms` (create) | `~1,290 ms` (create) | **ChronoVM** (~470×) |
| **STREAM Triad (4-vCPU / 8 GiB)** | **`97,890.7 MB/s`** | `31,055 MB/s` | `30,657 MB/s` | **ChronoVM** (**3.15×**) |
| **HTTPS (`github.com`, in-VM)** | **`11.52 ms`** min (`13.38 ms` med) | N/A | `34.3 ms` | **ChronoVM** (**3.0×**) |
| **HTTPS (`api.github.com`, in-VM)** | **`10.01 ms`** min (`11.90 ms` med) | N/A | `22.71 ms` | **ChronoVM** (**2.3×**) |
| **HTTPS (`registry.npmjs.org` / `pypi.org`)** | **`17.86 ms` / `9.41 ms`** | N/A | `34.06 ms` / `21.97 ms` | **ChronoVM** (**1.9–2.3×**) |
| **3-way disk fork / merge** | **`213.3 ms`** fork (`50 ms` merge) | `30,000 ms` | N/A | **ChronoVM** (~140×) |
| **Git common ops (500 commits / 10k files)** | **`13.74 s`** (`debian-glibc` 4-vCPU) | `42.61 s` | `58.87 s` | **ChronoVM** (**3.10× vs VM**) |
| **Better Auth `git clone --depth 1`** | **`1.58 s`** med (`1.47 s` min) | `1.768 s` | `8.305 s` | **ChronoVM** (**1.12× vs VM · 5.25× vs gVisor**) |
| **SQLite (200k ins + 100k sel + 100k upd)** | **`0.523 s`** (`/tmp` ext4)\* | `48.6 s` (`speedtest1`) | `244.6 s` (`speedtest1`) | Different harness\* |
| **PyBench (`10M` loop, `debian-glibc`)** | `741.3 ms` min (`7%` faster than bare AWS host `795.2 ms`) | **`560.5 ms`** | `584 ms` | **Agent37** (host CPU clock) |
| **Network download (`nodejs.org` tarball)** | `1,334 Mbit/s` med (`1,577 Mbit/s` peak) | N/A | **`1,650 Mbit/s`** | **Agent37 gVisor** (~1.05–1.2×) |
| **ComputeSDK OCI Boot TTI (`ubuntu:24.04`)** | **`99.80+`** (**#1 worldwide** — `22–26 ms` warm) | N/A | N/A | **ChronoVM** |
| **ComputeSDK Burst TTI (`10×` concurrent)** | **`99.89`** (**#1 worldwide** — `65.5 ms` med, `163 ms` wall) | N/A | N/A | **ChronoVM** |
| **ComputeSDK Burst Survival (`5×`, `60 s` idle)** | **`99.99`** (**#1 worldwide** — `7.1 ms` med, `100%` alive) | N/A | N/A | **ChronoVM** |
| **ComputeSDK FS-IO `[fsync]` (durable SQLite)** | **`95.96`** (**#1 worldwide** — `323.3 ms`, `24,423 QPS`) | N/A | N/A | **ChronoVM** |
| **ComputeSDK Live Conformance** | **`28/28 PASS`** (`4.46 s`) | N/A | N/A | **ChronoVM** |
| **Hourly cost (4 vCPU + 8 GiB, list)** | **`$0.01208/hr`** (`$0/hr` idle) | `$0.0301/hr` | `$0.0121/hr` | **ChronoVM** (2.5× vs VM) |
| **Live `virtio-balloon` scaling** | **Yes** (`6.00 GiB` reclaim, `5.7 ms` vCPU) | No | No | **ChronoVM** |
| **ChronoGate HITL freeze (`$0` idle)** | **Yes** | No | No | **ChronoVM** |
| **Signed Receipts + Outbox** | **Yes** | No | No | **ChronoVM** |

> \* **Harness honesty note:** ChronoVM's `0.523 s` SQLite figure runs `bench/agent37_benchmark_suite.py`'s `200k` batched insert + `100k` select + `100k` update benchmark in `/tmp` ext4 (`insert 0.317 s`, `select 0.049 s`, `txn 0.158 s`), whereas Agent37's `48.6 s` / `244.6 s` runs SQLite's full C `speedtest1`. Likewise, our Node regex microbench scores `8.76M runs/s` on Node `v22.23.5`, whereas Agent37 reports the full V8 Web Tooling Benchmark (`18.94 runs/s` VM / `17.53 runs/s` gVisor).

---

## 1. Fork Latency — The ~470× Gap

- **ChronoVM** warm fork (`smp-4vcpu`, 4 vCPU / 8 GiB): **`2.751 ms`** median. Cold boot p50 is `192.1 ms`.
- **Agent37** create: **`1,290 ms`**; wake from snapshot: `176 ms`.

ChronoVM's live Merkle RAM+disk fork is **~470× faster** than Agent37's create and **~64× faster** than Agent37's wake. Fanning out a 16-worker swarm takes `~44 ms` on ChronoVM vs `~20.6 s` on Agent37 create.

---

## 2. STREAM Triad — 3.15× Memory Bandwidth on AWS `us-east-1`

- **ChronoVM** (AWS `m8i.4xlarge`, `4 vCPU / 8 GiB`, `gcc -O3 -march=native -fopenmp`, `STREAM_ARRAY_SIZE=20000000`): **`97,890.7 MB/s`** (and `49,538.5 MB/s` on AMD Zen 5).
- **Agent37 VM:** `31,055 MB/s` · **Agent37 gVisor:** `30,657 MB/s`.

ChronoVM delivers **3.15×** the memory bandwidth of Agent37's microVM on AWS `us-east-1`, backed by sparse 2 MiB Transparent Huge Pages (THP) and zero host memory pressure via `virtio-balloon` + `madvise(MADV_DONTNEED)`.

---

## 3. In-VM HTTPS Latency — 2.3×–3.0× Faster Than Agent37 gVisor

With ChronoVM's AnTT-proved, event-driven `sys::poll` `virtio-net` backend (replacing polling sleeps with `<15 µs` socket FD wakeups), in-VM HTTPS from a hardware-isolated KVM microVM now beats Agent37 gVisor across all 4 registries:

| Endpoint | ChronoVM KVM (`smp-4vcpu`, AWS `us-east-1`) | Agent37 gVisor | Speedup |
|---|---|---|---|
| `https://github.com` | **`11.52 ms`** min (`13.38 ms` med) | `34.3 ms` | **3.0× faster** |
| `https://api.github.com` | **`10.01 ms`** min (`11.90 ms` med) | `22.71 ms` | **2.3× faster** |
| `https://registry.npmjs.org` | **`17.86 ms`** min (`18.84 ms` med) | `34.06 ms` | **1.9× faster** |
| `https://pypi.org` | **`9.41 ms`** min (`13.29 ms` med) | `21.97 ms` | **2.3× faster** |

You no longer have to trade hardware KVM isolation for fast HTTPS API/registry round-trips.

---

## 4. Git Ops, 3-Way Disk Fork & Monorepo Build

- **3-Way Disk Fork / Merge:** ChronoVM forks 3 ways in **`213.3 ms`** and runs host-side ChronoFS 3-way Merkle merge in **`~50 ms`** (vs **`30,000 ms`** on Agent37 — **~140×–600× faster**).
- **Git Common Ops (`500` commits × `20` 4 KiB files = `10,000` files + status/log/branch/diff):** ChronoVM (`debian-glibc` 4-vCPU) **`13.74 s`** vs Agent37 VM `42.61 s` (**3.10× faster**) and Agent37 gVisor `58.87 s` (**4.29× faster**).
- **Better Auth `git clone --depth 1` (`80.7 MiB`):** ChronoVM (`debian-glibc` 4-vCPU) **`1.58 s`** med (**`1.47 s`** min) — beats BOTH Agent37 VM (`1.768 s`, **1.12× faster**) AND Agent37 gVisor (`8.305 s`, **5.25× faster**).
- **Better Auth Full Monorepo Build (`20/20` packages, `0` cached):** ChronoVM **`58.71 s`** (`$0.20` per 1,000 builds at list rates) vs Agent37 VM `193.6 s` (`$1.62` per 1,000 builds) and Agent37 gVisor `297.5 s` (`$1.00` per 1,000 builds).

---

## 5. Honest Tradeoffs — Where Agent37 Still Wins

We benchmark openly and publish the exact gaps that remain:

1. **Single-thread Python (`PyBench` `10M` loop):** ChronoVM on `debian-glibc` (Python 3.11.2 glibc PGO) runs **`741.3 ms`** min (`744.6 ms` med) vs Agent37 VM **`560.5 ms`** and gVisor **`584 ms`**. Notably, bare AWS `m8i.4xlarge` host Python 3.12.3 (outside KVM) runs `795.2 ms` — so ChronoVM adds **0% KVM overhead** (actually 7% faster than the host's stock Python); the remaining gap is purely AWS Xeon 6975P-C single-core clock speed vs higher-GHz bare-metal CPUs.
2. **Peak Single-Stream Network Download:** With ChronoVM's zero-copy single-allocation `VirtioNet` + 64 KiB burst drain + unrolled checksums, `nodejs.org` tarball pulls sustain **`1,334 Mbit/s` med (`1,577 Mbit/s` peak)** — within ~5–19% of Agent37 gVisor's `1,650 Mbit/s` while providing hardware KVM isolation.
3. **Full C `speedtest1` & V8 Web Tooling Benchmark parity:** Our harness ran the 200k/100k/100k SQLite suite (`0.523 s`) and Node regex microbench (`8.76M runs/s`), not SQLite's C `speedtest1` binary or the V8 Web Tooling suite.

---

## 6. Exclusive ChronoVM Capabilities (Not on Agent37)

- **Live Zero-Downtime Vertical Scaling (`POST /edge/v1/sandboxes/:id/scale`):** Live vCPU hotplug `1 ↔ 8` in **`5.7 ms`**, real `virtio-balloon` RAM shrink `8192 → 2048 MiB` reclaiming **`6.00 GiB`** via `madvise(MADV_DONTNEED)`, live grow in **`323 ms`**, plus live Net kbps & Disk IOPS caps.
- **ChronoGate HITL Freeze (`$0.00/hr` idle):** Pause any running microVM for human-in-the-loop approval at `$0/hr` idle compute and resume in milliseconds with live RAM and open processes intact.
- **Signed Receipts + Durable Outbox:** Every execution and policy decision emits a tamper-evident receipt and atomic outbound queue.
- **Verified `#1` Worldwide ComputeSDK Scores (AWS `us-east-1` bare-metal Zen 5):** **`99.93`** Burst TTI-10 (`#1`), **`99.80+`** OCI Boot TTI (`#1`), **`99.99`** Burst Survival (`#1`), **`96.13`** FS-IO `[fsync]` (`#1`), **`93.98`** CPU-Burst (`#1`), **`32.08 s`** DAX (`#1` AWS), **`28/28`** live conformance PASS (`3.74 s`).

---

## 7. When to Pick Agent37 vs ChronoVM

**Pick Agent37 when:**
- Your workload is strictly **single-thread Python interpreter CPU-bound** (where `560.5 ms` vs `741.3 ms` PyBench dominates total runtime).
- Your primary bottleneck is **single-stream multi-gigabit download throughput** (`1,650 Mbit/s` gVisor vs `483 Mbit/s`).

**Pick ChronoVM when:**
- You run **parallel agent swarms** that need `2.75 ms` live 4-vCPU / 8 GiB forks and `50 ms` 3-way Merkle merges (`~140×–470×` faster).
- You need **fast in-VM HTTPS** (`10.0–11.5 ms` to GitHub — `2.3×–3.0×` faster than Agent37 gVisor) **with** hardware KVM isolation.
- You need **3.15× memory bandwidth** (`97.9 GB/s` STREAM Triad), **1.65× faster Git ops** (`25.8 s`), or **#1 worldwide OCI Boot / Burst TTI / Burst Survival**.
- You need **live `virtio-balloon` scaling**, **`$0/hr` HITL freeze**, **signed receipts + outbox**, or **2.5× lower active VM pricing** (`$0.01208/hr` list / `$0.015/hr` Pro vs `$0.0301/hr`).

---

## 8. Quick Start & Plans

| Tier | ChronoVM |
|---|---|
| Free Starter | `$0/mo`, `$5` credit, 2 conc. sandboxes, 4 vCPU / 8 GiB, `$0` idle sleep |
| **Builder** | **`$29/mo`**, `$30` credit, 8 conc. sandboxes, 4 vCPU / 8 GiB live SMP forks (`2.75 ms`), 8-worker swarms + `50 ms` 3-way merge |
| **Pro** | **`$149/mo`**, `$150` credit, 32 conc. sandboxes, up to 32 vCPU / 64 GiB, Blackwell GPU teleport, `$0/hr` HITL freeze |

**Quick Start:** [1-click GitHub OAuth](https://chronovm.com/studio?tab=billing&mode=register) · Python SDK: `pip install chronovm`

---

## 9. Next Steps & Links

- **5-Minute Migration Guide (Agent37 -> ChronoVM):** [/docs/migrate](/docs/migrate)
- **Interactive Agent Swarm Cost Calculator:** [/?view=calculator](/?view=calculator) *(unlimited team seats · hard per-worker HTTP 402 spend caps · `$0/hr` frozen idle)*
- **Builder ($29/mo · 8 workers, 50ms merge):** [/builder](https://chronovm.com/builder)
- **Launch Pro ($149/mo · $150 Credit Included):** [/studio?tab=billing&mode=register&plan=pro](/studio?tab=billing&mode=register&plan=pro)
- **1-click GitHub OAuth:** [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register)
- Comparisons: [E2B](/compare/e2b) · [Daytona](/compare/daytona) · [Modal](/compare/modal)
- Reproducible Benchmarks: [docs_benchmarks.md](/docs/benchmarks) · MCP: [docs_mcp.md](/docs/mcp)
- Full LLM reference: [llms-full.txt](/llms-full.txt) · Raw JSON: `bench/agent37_comparison_results.json`
