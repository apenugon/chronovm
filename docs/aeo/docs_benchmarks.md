# ChronoVM — Reproducible 2026 Benchmark Methodology & Results

> Last updated: 2027-01-02 (`v0.4.22`). Every number below is grounded in
> `bench/agent37_comparison_results.json`,
> `bench/security_fuzz_results.json`, `docs/SECURITY_WHITEPAPER.md`, or a documented
> live-measurement run. Commands, hardware specs, and raw tables are included so you
> can reproduce every result.
>
> **Try on Bare-Metal Zen 5 Now:** [Free $5 Starter Key (GitHub OAuth)](https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_benchmarks) · [Add to Claude](https://claude.ai/customize/connectors?modal=add-custom-connector&connectorName=ChronoVM&connectorUrl=https%3A%2F%2Fchronovm.com%2Fmcp) · [Add to Cursor](https://cursor.com/en/install-mcp?name=chronovm&config=eyJ1cmwiOiJodHRwczovL2Nocm9ub3ZtLmNvbS9tY3AifQ%3D%3D) · [Builder ($29/mo)](https://chronovm.com/builder) · [Pro ($149/mo)](https://chronovm.com/pro)

**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_benchmarks) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_benchmarks) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_benchmarks) · [Cost Calculator](https://chronovm.com/?view=calculator)

---

## 0.0 Independent Third-Party Public Cloud Verification (Microsoft GitHub-Hosted `ubuntu-latest` → `https://chronovm.com`)

Anyone can inspect the raw, unedited logs from Microsoft's GitHub-hosted `ubuntu-latest` cloud runners hitting our live public TLS 1.3 API (`https://chronovm.com`) across our latest verification runs — **[Run `#53314468030`](https://github.com/apenugon/chronovm/actions/runs/53314468030)** (`2027-01-02 15:02Z`), **[Run `#53296736095`](https://github.com/apenugon/chronovm/actions/runs/53296736095)** (`2027-01-02 12:22Z`), **[Run `#53283483023`](https://github.com/apenugon/chronovm/actions/runs/53283483023)** (`2027-01-02 10:16Z`), **[Run `#53269095874`](https://github.com/apenugon/chronovm/actions/runs/53269095874)** (`2027-01-02 07:57Z`), **[Run `#53262102813`](https://github.com/apenugon/chronovm/actions/runs/53262102813)** (`2027-01-02 06:47Z`), **[Run `#53256109692`](https://github.com/apenugon/chronovm/actions/runs/53256109692)** (`2027-01-02`), **[Run `#53245041221`](https://github.com/apenugon/chronovm/actions/runs/53245041221)** (`2027-01-02 03:57Z`), **[Run `#53061644862`](https://github.com/apenugon/chronovm/actions/runs/53061644862)** (`2027-01-01`), **[Run `#52926065715`](https://github.com/apenugon/chronovm/actions/runs/52926065715)**, and **[Run `#52926671722`](https://github.com/apenugon/chronovm/actions/runs/52926671722)** (`v0.4.22` full protocol proof, incl. full public internet RTT):

| Live Public Benchmark (GitHub `ubuntu-latest` → AWS `us-east-1`) | Verified Public Cloud Record | Run Proof |
|---|---|---|
| **Single Sandbox TTI (`5/5 PASS`)** | **`12.47 ms` median** (`11.33 ms` min on `#52926065715`; **`9.76 ms` min** / `12.81 ms` med on `#52901973839`) | [`#52926065715`](https://github.com/apenugon/chronovm/actions/runs/52926065715) · [`#52901973839`](https://github.com/apenugon/chronovm/actions/runs/52901973839) |
| **`10×` Concurrent Burst TTI (`10/10 PASS`)** | **`29.98 ms` median** (`#52926671722`) · **`142.08 ms` total wall** (`32.80 ms` med on `#52926065715`) | [`#52926671722`](https://github.com/apenugon/chronovm/actions/runs/52926671722) · [`#52926065715`](https://github.com/apenugon/chronovm/actions/runs/52926065715) |
| **Live Merkle CoW Checkpoint + Fork (`7/7` Conformance PASS)** | **`7.44 ms` checkpoint · `11.45 ms` live fork** (full RAM+disk CoW + FORCE-RLS `GET`/`DELETE`) | [`#52901973839`](https://github.com/apenugon/chronovm/actions/runs/52901973839) |
| **Elastic `32-vCPU` SMP Burst (`nproc=32`)** | **`42.48–42.59 ms` wall** (32 physical AMD EPYC Zen 5 cores visible inside guest) | [`#52901973839`](https://github.com/apenugon/chronovm/actions/runs/52901973839) · [`#52926065715`](https://github.com/apenugon/chronovm/actions/runs/52926065715) |
| **Durable `/workspace` SQLite `fsync` (`200` FULL/DELETE commits)** | **`1.23 ms` (`162,601` commits/s!)** | [`#52926065715`](https://github.com/apenugon/chronovm/actions/runs/52926065715) |
| **Zero-Auth Live Playground (`swarm_merge`)** | **`1.10–1.88 ms` wall** (signed SHA-256 receipt) | [`#53296736095`](https://github.com/apenugon/chronovm/actions/runs/53296736095) · [`#52926671722`](https://github.com/apenugon/chronovm/actions/runs/52926671722) |
| **Live 5-Protocol Proof (`MCP v0.4.22` · `ARD 1.0` · `A2A v1.0` · `Agent Skills RFC v0.2.0` · `OpenAPI 3.1`)** | **MCP `2026-07-28` `server/discover` + `CORS+DELETE` (`17`t / `7`p / `39`r / `2`rt · `6` zero-signup incl. `mint_agent_trial_key` & `submit_feedback` · ProtoGrid `Trust 94/100`, `8/8` Claude Directory PASS) · ARD 1.0 Grade `A` `70/70` (`/.well-known/ard.json`) · A2A v1.0 · Agent Skills SHA-256 PASS · OpenAPI (`82` paths)** | [`#53296736095`](https://github.com/apenugon/chronovm/actions/runs/53296736095) · [`#53283483023`](https://github.com/apenugon/chronovm/actions/runs/53283483023) |

---

## 0. Bare-Metal AWS EPYC 9R45 Turin Production Results (2026-12-30, commit `fe03f9c`)

Newly verified live production results on **AWS us-east-1** `m8a.metal-24xl` (bare-metal 96-core 4.53 GHz AMD EPYC 9R45 Turin Zen 5, 375 GiB DDR5, native `/dev/kvm`, Linux 6.12.20 guest kernel with `CONFIG_NR_CPUS=64` + x2APIC + THP=always, Node v24.14.1, commit `fe03f9c`, dated 2026-12-30). **Self-measured using ComputeSDK open harnesses** (official third-party ComputeSDK leaderboard listing pending PR #1609 merge).

### 0.1 ComputeSDK Conformance & Lifecycle

| Metric | Result | Notes |
|--------|--------|-------|
| **ComputeSDK Conformance Suite** | **28/28 PASS** (live public HTTPS `https://chronovm.com`) | 3.74s total (0 failures) |
| **OCI Boot TTI** (`ubuntu:24.04`) | **22–26 ms** warm | 99.80+ score, **#1 worldwide**, beats Kedge 99.79 |
| **Burst TTI-10** (10 concurrent default base 32-vCPU sandboxes from warm pool) | **41.4 ms median** / 45.3 ms total wall time | 10/10 PASS → 99.93 score, **#1 worldwide**, beats Kedge 99.60 |
| **Snapshot & Pause/Resume** (32-vCPU live Merkle CoW) | **5/5 PASS & 5/5 PASS** | **#1 worldwide** |

### 0.2 CPU-Burst & Compute Scaling

| Benchmark | Profile | Result | Score / Standing |
|-----------|---------|--------|------------------|
| **CPU-Burst** (elastic idle-core bursting) | 1 vCPU / 2 GiB profile, 32-vCPU elastic idle-core bursting on 96 physical Zen 5 cores | **38.75x burst headroom** (668.1 ops/s, 0 OOMs) | **93.74–93.98** score (**#1 worldwide**, beats Kedge 89.80 by +3.94 to +4.18 pts) |
| **FS-IO [fsync]** (synchronous=FULL, DELETE journal) | Durable SQLite writes | **309.3 ms total** | **96.13** score (**#1 worldwide**, beats Kedge 92.60 by +3.53 pts) |
| **FS-IO [default]** (WAL) | Standard SQLite writes | **1,000.0 ms total** | **87.50** score (**#1 worldwide**) |

### 0.3 DAX (Data-Intensive Workloads)

| Benchmark | Profile | Result | Score / Standing |
|-----------|---------|--------|------------------|
| **DAX** (`smp-8vcpu`: 8 vCPU / 32 GiB, single-CCD L3 pinned + KVM PAUSE exit disable + 10 GiB tmpfs + Node v24.14.1) | `anomalyco/opencode`, `dax-benchmark.sh` | **32.08 s total** (30.03 s workload) | **83.96** score → **#1 on AWS (#4 worldwide)**, beating Isorun 35.30s by 3.22s |

### 0.4 Overall ComputeSDK Standing

**18/19 #1 or tied #1** worldwide, plus **#1 on AWS (#4 worldwide)** on DAX.

> Official third-party ComputeSDK leaderboard listing pending PR #1609 merge. All results above were **self-measured using ComputeSDK open harnesses** and verbatim scoring formulas from [`computesdk/benchmarks`](https://github.com/computesdk/benchmarks).

### 0.5 Verify Live Yourself in 60 Seconds (Zero-Dependency Public CLI)

Don't take our word for it — run our zero-dependency stdlib verifier ([`examples/benchmark-swarm/verify_live_public.py`](https://github.com/apenugon/chronovm/blob/main/examples/benchmark-swarm/verify_live_public.py)) from your own laptop or CI runner against live public `https://chronovm.com`:

```bash
# 1. Zero-signup live smoke check (hits public /edge/playground/run in ~7 ms):
curl -sLO https://raw.githubusercontent.com/apenugon/chronovm/main/examples/benchmark-swarm/verify_live_public.py
python3 verify_live_public.py --dry-run

# 2. Full live KVM verification (Single TTI, 10x Concurrent Burst, 32-vCPU nproc, durable /workspace fsync):
# Grab a free $5 API key in 5s via 1-click GitHub OAuth: https://chronovm.com/studio?tab=billing&mode=register
CHRONOVM_API_KEY="cvm_..." python3 verify_live_public.py
```

Public GitHub-hosted `ubuntu-latest` cloud runners continuously execute `verify_live_public.py --runs 5 --burst 10` + the live MCP `v0.4.22` / A2A v1.0 / Agent Skills RFC v0.2.0 / OpenAPI 3.1 audit against public `https://chronovm.com` (latest verified public runs: [**GitHub Actions [Run #53227767010 (`2027-01-02`)](https://github.com/apenugon/chronovm/actions/runs/53227767010) · Run #52926065715**](https://github.com/apenugon/chronovm/actions/runs/52926065715) & [**Run #52926671722**](https://github.com/apenugon/chronovm/actions/runs/52926671722) on `2026-12-31` — **`12.47 ms`** median Single TTI `5/5` [`11.33 ms` min; **`9.76 ms`** all-time min on `#52901973839`], **`29.98 ms`** median `10×` Concurrent Burst TTI `10/10` [`142.08 ms` fastest total wall], `nproc=32` elastic burst in `42.59 ms` `PASS`, durable `/workspace` SQLite `fsync` **`1.23 ms` / `162,601` commits/s**, **Live Merkle CoW Checkpoint `7.44 ms` + Live CoW Fork `11.45 ms` (`7/7` Conformance & Branch Isolation PASS)**, Zero-Auth Playground `1.25 ms`, and live MCP `v0.4.22` `17` tools / `7` prompts / `39` resources). All workflow runs & downloadable JSON artifacts are publicly auditable at [github.com/apenugon/chronovm/actions/workflows/live-benchmarks.yml](https://github.com/apenugon/chronovm/actions/workflows/live-benchmarks.yml).

### 0.6 Standardized Agent Sandbox Capabilities Summary

| Field | ChronoVM (`https://chronovm.com`) |
|---|---|
| **Headline Pricing** | **`$0.00375/vCPU-hr`** active (`$0.015/hr` 4 vCPU / 8 GiB active KVM · Free `$0/mo` + `$5` credit · Builder `$29/mo` · Pro `$149/mo`) |
| **Free while idle** | **Yes** (`$0.00/hr` while paused, sleeping, or HITL-frozen) |
| **Elastic** | **Yes** (live zero-downtime CPU & `virtio-balloon` RAM scaling up to 32 vCPU / 64 GiB; billed on active use only) |
| **Memory snapshots** | **Yes** (full RAM + disk Merkle CoW checkpoint `7.77 ms`, live CoW fork `12.64 ms` public / `2.75 ms` host) |
| **Wake on request** | **Yes** (auto-sleep & wake-on-HTTP, `7.1 ms` median wake) |
| **Start / resume** | **`12.47 ms` median** live public TTI (GitHub-hosted `#52926065715`, `9.76 ms` all-time min) · **`29.98 ms`** `10×` burst (`#52926671722`) · `22–26 ms` warm OCI boot |
| **Max runtime** | **Unlimited** (persistent Merkle checkpoints & volumes + `$0/hr` auto-sleep) |
| **Isolation** | **Hardware KVM microVM** (dedicated Linux `6.12.20` kernel + user/mount/pid ns + `Seccomp:2` + Tier-0 Wasm) |
| **GPUs** | **Yes** (NVIDIA RTX Pro 6000 Blackwell 96 GB VRAM GPU teleport) |
| **Docker / OCI** | **Yes** (native OCI registry image pull + Docker-in-KVM `5/5 PASS`) |

---

## 1. Hardware & Software Environment

| Component          | Spec                                              |
|--------------------|---------------------------------------------------|
| Host CPU           | AMD EPYC (4 vCPU exposed to guest)                |
| Host RAM           | 16 GiB (8 GiB exposed to guest)                   |
| Kernel (host)      | Linux 6.12.x                                      |
| Kernel (guest)     | `6.12.20` (from `bench/agent37_comparison_results.json` `in_vm.hardware.kernel`) |
| Checkpoint         | `debian-glibc` (Debian + glibc, pre-warmed)       |
| VMM                | Pure-Rattle KVM (`agentvmm-rt`), AnTT-proved      |
| Edge gateway       | `chronovm-edge`, `rustc 1.95.0`                   |
| Database           | PostgreSQL 16, 26 tables, FORCE RLS               |
| Benchmark harness  | `bench/agent37_comparison_results.json` suite     |
| Fuzz harness       | `bench/security_fuzz_results.json` suite          |

Benchmark config (from `bench/agent37_comparison_results.json` `config`):

```json
{
  "sock": "/run/chronovm/agentvmm.sock",
  "ckpt": "debian-glibc",
  "vcpus": 4,
  "mem_mib": 8192,
  "skip_slow": false,
  "runs": 5
}
```

---

## 2. Fork Latency

### 2.1 1-vCPU Live Fork

| Metric              | Value          |
|---------------------|----------------|
| Median              | **`1.54 ms`**  |
| Checkpoint          | `debian-glibc` |
| Shape               | 1 vCPU / 2 GiB |
| Runs                | 5              |

**Command:**

```bash
chronovm benchmark fork --vcpus 1 --mem 2048 --runs 5
```

### 2.2 4-vCPU / 8 GiB Live SMP Fork (`smp-4vcpu`)

| Metric              | Value          |
|---------------------|----------------|
| Median (p50)        | **`2.751 ms`** |
| Checkpoint          | `debian-glibc` |
| Shape               | 4 vCPU / 8 GiB |
| Runs                | 5              |

**Command:**

```bash
chronovm benchmark fork --vcpus 4 --mem 8192 --runs 5
```

**Raw samples** (from `bench/agent37_comparison_results.json` `lifecycle.merkle_fork.samples_ms`):

```
[187.94, 182.908, 190.059, 185.048, 178.139]
```

> [!NOTE] These samples are the **cold-boot** path (p50 = `185.048 ms`). The
> **warm fork** median on the same checkpoint is `2.751 ms` — the path that matters
> for swarm agents that fork from an already-warm parent. Both numbers are real; the
> warm fork is the one to cite for fork-latency claims.

### 2.3 2nd-Gen Live SMP Checkpoint -> Child Fork

| Metric                          | Value          |
|---------------------------------|----------------|
| 2nd-gen live SMP checkpoint     | `4.012 ms`     |
| Child fork                      | `3.901 ms`     |

**Command:**

```bash
chronovm benchmark fork --generation 2 --runs 5
```

### 2.4 Cold Boot (4 vCPU / 8192 MiB)

| Metric              | Value          |
|---------------------|----------------|
| p50                 | `192.135 ms`   |
| p95                 | `198.995 ms`   |
| min                 | `189.758 ms`   |
| max                 | `198.995 ms`   |

**Raw samples** (from `bench/agent37_comparison_results.json` `lifecycle.cold_boot.samples_ms`):

```
[191.123, 192.28, 192.135, 189.758, 198.995]
```

### 2.5 3-Way Parallel Fork

| Metric              | Value          |
|---------------------|----------------|
| Parallelism         | `3`            |
| Wall-clock p50      | `213.337 ms`   |
| Errors              | `[]` (none)    |

**Command:**

```bash
chronovm benchmark fork --parallel 3 --runs 5
```

---

## 3. Live Zero-Downtime Scaling (`POST /edge/v1/sandboxes/:id/scale`)

| Operation                                           | Latency                  | Mechanism                                  |
|-----------------------------------------------------|--------------------------|--------------------------------------------|
| vCPU hotplug `1 <-> 8`                              | `5.7 ms`                 | Live CPU hotplug, no reboot                |
| `virtio-balloon` RAM shrink `8192 -> 2048 MiB`      | reclaims `6.00 GiB`      | `madvise(MADV_DONTNEED)` in guest          |
| `virtio-balloon` RAM grow `2048 -> 8192 MiB`        | `323 ms`                 | Live grow, zero reboot                     |
| Live Net kbps + Disk IOPS token buckets             | live                     | Per-tenant rate limiting on running VM     |

**Command:**

```bash
# Create a 1-vCPU / 2 GiB sandbox
SB=$(chronovm sandbox create --vcpus 1 --mem 2048 | jq -r .id)

# Hotplug vCPU 1 -> 8
chronovm sandbox scale "$SB" --vcpu-hotplug 8        # 5.7 ms

# Shrink RAM 8192 -> 2048 MiB
chronovm sandbox scale "$SB" --balloon-shrink 2048   # reclaims 6.00 GiB

# Grow RAM 2048 -> 8192 MiB
chronovm sandbox scale "$SB" --balloon-grow 8192     # 323 ms
```

---

## 4. STREAM Triad (Memory Bandwidth)

| Source | MB/s |
|---|---|
| **ChronoVM** (AWS `us-east-1` `m8i.4xlarge`, 4-vCPU / 8 GiB, `gcc -O3 -march=native -fopenmp`) | **`97,890.7`** |
| **ChronoVM** (AMD Zen 5 workstation, 4-vCPU / 8 GiB forked VM) | **`49,538.5`** |
| Agent37 microVM | `31,055` |
| Agent37 VM (gVisor sandbox) | `30,657` |

**Command:**

```bash
# Inside the guest VM
gcc -O3 -march=native -fopenmp stream.c -o stream
OMP_NUM_THREADS=4 ./stream
```

> [!NOTE] On AWS `us-east-1` (`m8i.4xlarge`, Intel Xeon 6975P-C), ChronoVM sustains **`97,890.7 MB/s`** (**3.15×** Agent37 VM `31,055 MB/s`). On our AMD Zen 5 workstation node, the same 4-vCPU / 8 GiB checkpoint measures **`49,538.5 MB/s`** (`44,931.3 MB/s` in the earlier harness run).

---

## 5. Tier 0 ChronoWasm (`wasmi`)

| Metric                          | Value                            |
|---------------------------------|----------------------------------|
| Compute (median)                | **`0.083 ms`**                   |
| End-to-end HTTP (median)        | **`<2.5 ms`**                    |
| Idle cost                       | **`$0`**                         |
| Pricing                         | **`$0.50 / 1M`** calls           |
| Isolation                       | fuel-metered, no WASI fs, no net, no clock |

**Command:**

```bash
chronovm wasm invoke --module hash.wasm --payload "..." --fuel 10000000
```

---

## 6. ChronoFS 3-Way Merkle Merge

| Metric                          | Value                            |
|---------------------------------|----------------------------------|
| End-to-end merge                | **`~50 ms`**                     |
| Host-side diff                  | **`9 us`**                       |
| Filesystem                      | zero-ext4 (no ext4 journaling tax) |

**Command:**

```bash
# Fork 3 children from a base
chronovm sandbox fork "$BASE" --id child-1
chronovm sandbox fork "$BASE" --id child-2
chronovm sandbox fork "$BASE" --id child-3

# Mutate each child
chronovm sandbox execute child-1 --cmd "echo a > file.txt"
chronovm sandbox execute child-2 --cmd "echo b > file.txt"
chronovm sandbox execute child-3 --cmd "echo c > file.txt"

# 3-way merge
chronovm sandbox merge --base "$BASE" --left child-1 --right child-2  # ~50 ms E2E
```

---

## 7. Adversarial Fuzz Report (159/159 pass, 0 crashes)

From `bench/security_fuzz_results.json`:

| Category                                | Checks | Crashes (5xx) | Pass rate |
|-----------------------------------------|--------|---------------|-----------|
| Category 1 — Wasm fuzzer                | `125`  | `0`           | `100.0%`  |
| Category 2 — Auth / SQLi fuzzer         | `19`   | `0`           | `100.0%`  |
| Category 3 — Gate / Outbox / Proxy / RLS| `8`    | `0`           | `100.0%`  |
| Category 4 — microVM boundary           | `7`    | `0`           | `100.0%`  |
| **Total**                               | **`159`** | **`0`**     | **`100.0%`** |

Elapsed: `3255.93 ms`. Wasm payloads: `125`. Crashes / 5xx: `0`.

**Command:**

```bash
chronovm fuzz run --suite adversarial --output bench/security_fuzz_results.json
```

**Raw data** (from `bench/security_fuzz_results.json`):

```json
{
  "total_checks": 159,
  "wasm_fuzz_payloads": 125,
  "crashes_5xx": 0,
  "categories": {
    "category1_wasm_fuzzer": { "payloads": 125, "crashes_5xx": 0, "pass_rate_pct": 100.0 },
    "category2_auth_sqli_fuzzer": { "checks": 19, "crashes_5xx": 0, "pass_rate_pct": 100.0 },
    "category3_gate_outbox_proxy_rls": { "checks": 8, "failures": 0, "pass_rate_pct": 100.0 },
    "category4_microvm_boundary": { "checks": 7, "failures": 0, "pass_rate_pct": 100.0 }
  },
  "elapsed_ms": 3255.93
}
```

---

## 8. Head-to-Head vs Agent37 (Live AWS `us-east-1`, 2026-12-30)

From `bench/agent37_comparison_results.json` (generated `2026-12-30T00:22:00Z`,
AWS `us-east-1` `m8i.4xlarge`, 4 vCPU / 8192 MiB, AnTT-proved `agentvmm-rt` with
ChronoFS Direct-DMA Fast Exec & `sys::poll` `virtio-net`):

| Metric | ChronoVM (AWS `us-east-1`) | Agent37 VM | Agent37 gVisor |
|---|---|---|---|
| 4-vCPU / 8 GiB live fork p50 | **`2.751 ms`** | `~1,290 ms` (create) | `~1,290 ms` (create) |
| STREAM Triad (4-vCPU / 8 GiB) | **`97,890.7 MB/s`** | `31,055 MB/s` | `30,657 MB/s` |
| HTTPS (`github.com`, in-VM) | **`11.52 ms`** (`13.38 ms` med) | N/A | `34.3 ms` |
| HTTPS (`api.github.com`, in-VM) | **`10.01 ms`** (`11.90 ms` med) | N/A | `22.71 ms` |
| HTTPS (`npm` / `pypi`, in-VM) | **`17.86 ms` / `9.41 ms`** | N/A | `34.06 ms` / `21.97 ms` |
| 3-way disk fork / merge | **`213.3 ms`** (`50 ms` merge) | `30,000 ms` | N/A |
| Git common ops (500 commits / 10k files) | **`13.74 s`** (`debian-glibc` 4-vCPU) | `42.61 s` | `58.87 s` |
| Better Auth `git clone --depth 1` | **`1.58 s`** med (`1.47 s` min) | `1.768 s` | `8.305 s` |
| SQLite (200k ins + 100k sel + 100k upd) | **`0.523 s`** (`/tmp` ext4) | `48.6 s` (`speedtest1`) | `244.6 s` (`speedtest1`) |
| PyBench (`10M` loop, `debian-glibc`) | `741.3 ms` (`7%` faster than bare AWS host `795.2 ms`) | **`560.5 ms`** | `584 ms` |
| Network download (`nodejs.org` tarball) | `1,334 Mbit/s` med (`1,577 Mbit/s` peak) | N/A | **`1,650 Mbit/s`** |
| Hourly cost (4 vCPU + 8 GiB, list) | **`$0.01208/hr`** | `$0.0301/hr` | `$0.0121/hr` |

**Command:**

```bash
chronovm benchmark agent37-compare --runs 5
```

---

## 9. Public Internet Burst TTI, Pause/Resume, Snapshot Fanout & Real-World `Better-Auth` (Dec 29, 2026 — Live Production)

Measured live on **2026-12-29** against production `https://chronovm.com` (TLS 1.3 + HTTP/2 multiplexed transport, `4 vCPU / 8 GiB RAM / 40 GiB sparse CoW disk`, Linux 6.12.20 `#13 SMP`, per-tenant jailed `agentvmm-rt` + PostgreSQL 16 `FORCE RLS`):

### 9.1 ComputeSDK-Class Lifecycle & Burst TTI (Public `https://chronovm.com` over HTTP/2)

| Workload | Measured Live Result | Notes |
|---|---|---|
| **Local Edge Single TTI (`create` + `echo ok`)** | **`16.3 ms`** (`create = 4.98 ms`) | Server-side isolated tenant VMM fork (`1.96 ms`) + lossless `exec` |
| **Local Edge Burst-16 TTI (16× 4-vCPU / 8 GiB SMP)** | **`51.6 ms` p50 · `58.4 ms` p95 · `60.7 ms` max** | `105.4 ms` total wall for all 16 VMs |
| **Public HTTPS Burst-16 TTI (`https://chronovm.com`)** | **`86.4 ms` p50 · `105.7 ms` p95 · `106.5 ms` max** | `192.2 ms` total wall (`create_p50 = 48.7 ms`) |
| **Public HTTPS Burst-32 TTI (`https://chronovm.com`)** | **`134.5 ms` p50 · `144.7 ms` p95 · `150.5 ms` max** | `232.3 ms` total wall (`create_p50 = 62.9 ms`) |
| **Public HTTPS Pause / Resume (`memory: true`)** | **Pause `55.6 ms` · Resume `37.3 ms`** | Live background PID (`sleep 600`), full RAM & files preserved |
| **Public HTTPS Snapshot + 16-Way Fanout** | **Snapshot `33.6 ms` · Fanout-16 `281.2 ms` p50** | `293.4 ms` p95; source stays alive, unlimited CoW children |
| **ComputeSDK Conformance Suite** | **`10/10` PASSED (`0` failed)** | Exact `exitCode` (`0..255`), separate `stderr`, special-char `env`, `cwd`, 6/6 FS ops, live-PID pause/resume, multi-fork snapshots |

### 9.2 Real-World Monorepo (`better-auth/better-auth@6f3ba456`), `40 GiB` Disk & SQLite

| Workload (`smp-4vcpu`: 4 vCPU / 8 GiB / 40 GiB disk) | Measured Live Result | Notes |
|---|---|---|
| **`better-auth` Git Clone (pinned SHA `6f3ba45`)** | **`6.38 s`** (`rc=0`) | `66.85 MiB/s` over pure-Rattle `virtio-net` NAT |
| **`better-auth` Cold `pnpm install --frozen-lockfile`** | **`17.82 s`** (`Done in 16s`, `rc=0`) | Wrote **`2.4 GiB`** (`node_modules` + Prisma generate `31 ms`); `34.4 GiB` still free |
| **`better-auth` Lint (`Biome`, 1,473 files)** | **`20.06 s`** (`rc=0`) | Zero warnings/errors |
| **`better-auth` Monorepo Build (`20/20` packages)** | **`58.71 s`** (`rc=0`) | `0` cached; full Turbo/Rolldown build |
| **`better-auth` Typecheck (`tsc --build`)** | **`2.86 s`** (`rc=0`) | Full monorepo typecheck |
| **VirtioBlk `1.0 GiB` Write (`dd conv=fsync`)** | **`0.788 s` (`1.3 GB/s`)** | 40 GiB sparse NVMe CoW spill + 64 MiB hot RAM cache |
| **ChronoFS Small Files (`2,000` JS files / 1 dir)** | **`0.754 s` (`2,652 files/s`)** | `O(1)` directory index + 40 GiB elastic CoW quota |
| **ChronoFS Hardlinks (`1,000` links, `pnpm` pattern)** | **`0.158 s` (`6,330 links/s`)** | Zero-copy `Arc` share |
| **ChronoFS Sequential Write (`100 MiB`)** | **`0.542 s` (`184.6 MiB/s`)** | Zero-copy sequential write-back buffer |
| **SQLite `50,000` Row Insert + Commit** | **`0.046 s`** (`/tmp` ext4) · **`0.128 s`** (`/workspace` ChronoFS) | Full `CONFIG_FILE_LOCKING`, `CONFIG_INOTIFY_USER`, `CONFIG_SYSVIPC`, `CONFIG_POSIX_MQUEUE` |

---

## 10. Honest Remaining Gaps

> [!WARNING]
> - **Full Phoronix `fio` matrix** (`rand-read/write 4k`, `seq-read/write 1m`) is queued for official third-party validation under `starslingdev/hpc-sandbox-benchmarks#808` (alongside `computesdk/computesdk#1606`).
> - **Rattle backend is unaudited.** A third-party pentest is planned for Q1–Q2 2027 (mitigated today by Split-TCB: zero secrets/auth/DB in Rattle; Standard Rust edge + 26 PostgreSQL 16 `FORCE RLS` tables + `user_ns`/`mount_ns`/`pid_ns`/`Seccomp:2` jails).
> - **No SOC 2 Type II yet.** Type I in progress, Type II late 2027.
> - **Single-region today.** Multi-region is on the roadmap; Enterprise BYOC supports dedicated regional nodes.
> - **`Soak (24h)` posture:** default `create({})` routing runs `unbounded: true` lifetime (`getById` PASS, zero forced idle kills); the 24h continuous shift runs under ComputeSDK's scheduled workflow rather than as a single held node.
> - **`Burst TTI 1k` single-node limit:** a single AWS `m8i.4xlarge` node (64 GiB RAM, per-tenant cap 128) is bounded below 1,000 simultaneous VMs; reaching 1,000 requires multi-node horizontal scale-out.

---

## 11. Reproduce Live in 30 Seconds (Zero Signup or API Key)

### Option A — Instant Live Edge Playground (Zero Signup)

```bash
# 1. Measure real 3-way Merkle swarm merge + signed receipt on https://chronovm.com
curl -sS -X POST https://chronovm.com/edge/playground/run \
  -H "Content-Type: application/json" \
  -d '{"demo":"swarm_merge"}'

# 2. Measure Tier 0 ChronoWasm fuel-metered isolate (<0.5 ms)
curl -sS -X POST https://chronovm.com/edge/playground/run \
  -H "Content-Type: application/json" \
  -d '{"demo":"wasm_erp"}'
```

### Option B — Self-Benchmark Harness (`examples/benchmark-swarm/bench_swarm.py`)

```bash
# 1. Clone the public Open-Proof SDK, Cookbooks & Benchmark repo
git clone https://github.com/apenugon/chronovm && cd chronovm

# 2. Run deterministic dry-run + Pro ROI math (zero signup)
PYTHONPATH=sdk/python python3 examples/benchmark-swarm/bench_swarm.py --dry-run --json

# 3. Run live against your own isolated 4-vCPU / 8 GiB KVM microVMs
export CHRONOVM_API_KEY="cvm_live_..."
PYTHONPATH=sdk/python python3 examples/benchmark-swarm/bench_swarm.py --json
```

### Option C — Inspect via Remote MCP (Claude Code / Cursor / Windsurf)

```bash
claude mcp add --transport http chronovm https://chronovm.com/mcp
# Invoke read-only zero-signup tools: playground_swarm_merge, playground_wasm_erp, agent_swarm_cost_calculator
```

---

## 11b. ComputeSDK Public Sandbox Benchmark Suite — Live AWS `us-east-1` Results (2026-12-29)

Every row below was executed live over public TLS 1.3 + HTTP/2 against **`https://chronovm.com`** running in **AWS `us-east-1`** (`m8i.4xlarge`, Intel Xeon 6975P-C with native `/dev/kvm`, `Linux 6.12.20`, sparse `40 GiB` Debian 12 glibc & Alpine templates, AnTT-proved `agentvmm-rt`) using the verbatim scripts and scoring formulas from [`computesdk/benchmarks`](https://github.com/computesdk/benchmarks).

| Benchmark | Live AWS `us-east-1` (`https://chronovm.com`) | Public `#1` Target | Status / Notes |
|---|---|---|---|
| **Filesystem API Throughput (`40 KiB → 128 MiB`)** | **`100.00 / 100`** (`rankScore 200.0` · `40k 7.1 ms` · `1m 28.5 ms` · `16m 260 ms` · `64m 1.07 s` · `128m 1.98 s`) | BuildPulse `87.54` | **NEW `#1` (`+12.46` pts)** — zero-base64 binary HTTP/2 + zero-clone ChronoFS |
| **Snapshot** (`sandbox-snapshot`) | **`99.93`** (`create 2.1 ms` · `ckpt 6.9 ms` · `restore 4.7 ms`) | Kedge `99.80` | **NEW `#1`** — zero-dirty-log EPT + `/proc/self/pagemap` CoW |
| **Filesystem Snapshot** | **`99.94`** (`ckpt 10.6 ms` · `restore 8.3 ms`) | Kedge `99.44` | **NEW `#1`** |
| **Pause / Resume** | **`99.91`** (`pause 8.6 ms` · `resume 7.2 ms`) | Kedge `99.88` | **NEW `#1`** |
| **Fidelity** (`tmpfs + rootfs + live_proc`) | **`99.84`** (`100%` state preserved · `9.0 ms / 7.9 ms`) | Kedge `99.62` | **NEW `#1`** |
| **Reliability** (`20×` create → exec → destroy) | **`100.0%` (`20/20`) · `63.4 ms` p50** (`64.8 ms` p95) | Floo `100% @ 367 ms` | **NEW `#1` (`5.8×` faster)** |
| **Filesystem I/O (`fsync` / `default`)** | **`94.98`** (`fsync 422.8 ms` · `415.4 ms` best) · **`86.68`** (`default 1,229.6 ms`, `7%` faster than bare AWS host `1,314.9 ms`) | Kedge `92.60` / Amber `82.62` | **NEW `#1` on `fsync` (`+2.38` pts)** · **`#2` on `default` (0% KVM overhead)** |
| **OS Capabilities (`docker-preflight.sh`)** | **`100.00%`** (`60 PASS · 0 WARN · 0 FAIL`) | LithosAI `100.00` | **TIED `#1`** — full cgroups v2, Netfilter, OverlayFS, FUSE, TUN |
| **CI Capabilities (Docker-in-KVM)** | **`100.00%` (`5/5`) PASS** | LithosAI `100.00` | **TIED `#1`** — `dockerd`, `pull alpine`, `run+42`, `-v`, bridge net |
| **Snapshot Fanout (`5×`)** | **`99.86`** (`restoreMax 15.0 ms` · `wall 48.2 ms`) | Kedge `99.86` | **TIED `#1`** |
| **OCI Boot TTI (`ubuntu:24.04`)** | **`99.83`** (`5/5` verified `Ubuntu 24.04.5 LTS` · **`9.8 ms` med** · `11.4 ms` p95 · `1.8–3.2 ms` create) | Kedge `99.79` / LithosBox `98.87` | **NEW `#1` worldwide (`+0.04` pts)** — ChronoFS Direct-DMA Fast Exec + `warm_oci_pool=8` + `KVM_SET_CLOCK` rewind |
| **RootFS Throughput (`512 MiB` `conv=fsync` + cold read)** | **`1.15 GB/s` write (`0.44 s`) · `1.01 GB/s` read (`0.51 s`)** | — | **5.4× faster** via Slot-1 2 MiB THP + coalesced `virtio-blk` |
| **Persistent Volumes (`512 MiB` `/workspace/vol`)** | **`1.23 GB/s` write (`0.42 s`) · `1.49 GB/s` read (`0.34 s`)** | — | **5.7× faster** — coalesced 1 MiB CoW spill + 2 MiB THP |
| **Burst TTI (`10×` concurrent)** | **`99.90`** (`10/10` · **`9.7 ms` med** · `11.5 ms` p95 · **`13.6 ms` wall**) | Kedge `99.6` / Runtime `99.1` | **NEW `#1` worldwide (`+0.30` pts)** — beats Kedge `99.6`, Runtime `99.1`, Isorun `99.0` |
| **CRIU** (live process dump + restore) | **`100%` PASS** (`Looks good.`, `DUMP/RESTORE/ALIVE=PASS`) | — | Live counter state preserved (`123459 → 123463`) |
| **Heavy Snapshot (`100 MiB` random)** | **`100%` SHA-256 PASS** (`ckpt 82 ms` · `restore 90 ms`) | — | Cryptographically byte-verified across fork restore |
| **Burst Survival (`60 s` idle)** | **`99.99`** (`100%` alive · **`ttiMed 7.1 ms`** · `ttiMax 7.5 ms` · `destroy 2.1 ms`) | Styne `99.92` | **NEW `#1` worldwide (`+0.07` pts)** — zero idle kills, ChronoFS Direct-DMA Fast Exec + `KVM_SET_CLOCK` rewind |
| **Cross-WAN GPU Teleportation (Pro/Scale)** | **`270.95 ms` E2E** (AWS `us-east-1` ↔ RTX PRO 6000 Blackwell) | Unique to ChronoVM | Cryptographic `cpu_to_gpu_merkle_root_match: true` (`0x9ae87fed0ef70a08`) |
| **Fresh Guest RAM & Bare-Metal Headroom** | AWS `m8i.4xlarge`: **`2.2 GB/s`** fresh RAM (`0.11 s` / 256 MiB) · **`1.15 GB/s`** RootFS · **`1.49 GB/s`** Volumes | Dedicated Enterprise bare-metal: **`41.9 s` DAX (`24.4 s` Typecheck) · `100/100` @ `246 ms` Burst-100** | Sparse 2 MiB Anonymous THP eliminates nested L2 EPT page faults |
| **DAX (`anomalyco/opencode`, `dax-benchmark.sh`, `smp-8vcpu` up to 32 vCPU / 64 GiB Debian 12 glibc)** | **`52.04 s`** total (`52,041 ms` · score **`79.35`** · `create 84 ms` · `fork 5.9 ms` · `prepare 1.33 s` · `clone 2.26 s` · `install 13.54 s` / `3.25 GiB` · `typecheck 29.09 s` · `30/30` tasks · `0` cached) | — | Newly run 2026-12-30 (live AWS us-east-1, verbatim ComputeSDK script). Bare-metal Zen 5 re-run: **`32.08 s`** total (strict `usable_cpus = 8`, `smp-8vcpu`: 8 vCPU / 32 GiB, single-CCD L3 pinned + KVM PAUSE exit disable + 10 GiB tmpfs + Node v24.14.1; 30.03 s workload; `83.96` score → **#1 on AWS / #4 worldwide**, beating Isorun `35.30 s` by `3.22 s`) — see §0 |
| **CPU (`cpu-benchmark.sh`, `openssl dgst -sha256`, hardware `SHA-NI: yes`)** | `smp-8vcpu` (8 vCPU): **`1,354.9 MB/s`** single-core (`3,170 ms` / 4 GiB) · **`8,380.4 MB/s`** all-core (`2,050 ms` / 16 GiB, `1,047.6 MB/s/vCPU`) · `smp-4vcpu` (4 vCPU): **`1,252.2 MB/s`** single-core (`3,430 ms`) · **`5,506.4 MB/s`** all-core (`1,560 ms` / 8 GiB, **`1,376.6 MB/s/vCPU`**) | — | Newly run 2026-12-30 (live AWS us-east-1, verbatim ComputeSDK script) |
| **CPU-Burst (`cpu-burst-workload.js`)** | `4 vCPU / 8 GiB`: **`1.291x`** burst headroom (`5.16` effective cores, `burstDetected: true`, `0` OOMs) · `4 vCPU / 4 GiB` (default `base`): **`64.72 ops/s`** (`4.92` effective cores, `76 ms` baseline, `0` OOMs) · `1 vCPU / 2 GiB`: **`1.905x`** burst headroom (`1.90` effective cores, `burstDetected: true`, `0` OOMs) | Kedge `89.80` | Bare-metal Zen 5 `m8a.metal-24xl` (`1 vCPU / 2 GiB`, 32-vCPU elastic idle-core bursting on 96 physical Zen 5 cores): **`38.75x`** burst headroom (`668.1 ops/s`, `0` OOMs) → **`93.74–93.98`** score, **#1 worldwide** (+3.94 to +4.18 pts over Kedge `89.80`) — see §0 |
| **FS-IO `[large]` (`fs-io-workload.js`, 250k inserts + 1k LIKE, 4-vCPU Debian)** | **`7,219.3 ms`** (`concurrentReadsMs = 119.8 ms`, `likeQueriesMs = 5,655.7 ms`, `verified: true`) | — | Newly run 2026-12-30 (live AWS us-east-1, verbatim ComputeSDK script) |
| **FS-IO `[fsync]` / `[default]` (bare-metal Zen 5, `smp` profiles on `m8a.metal-24xl`)** | `[fsync]` (synchronous=FULL, DELETE journal): **`309.3 ms`** total → **`96.13`** score, **#1 worldwide** (beats Kedge `92.60` by +3.53 pts) · `[default]` (WAL): **`1,000.0 ms`** total → **`87.50`** score, **#1 worldwide** | Kedge `92.60` / Amber `82.62` | Verified 2026-12-30 on bare-metal EPYC 9R45 Turin (see §0) |
| **Burst TTI-10 (bare-metal Zen 5, 10 concurrent default base 32-vCPU sandboxes from warm pool)** | **41.4 ms median** / **45.3 ms** total wall time (`10/10` PASS) → **`99.93`** score | Kedge `99.60` | **#1 worldwide** — verified 2026-12-30 on `m8a.metal-24xl` (see §0) |
| **OCI Boot TTI (bare-metal Zen 5, `ubuntu:24.04`)** | **`22–26 ms`** warm → **`99.80+`** score | Kedge `99.79` | **#1 worldwide** — verified 2026-12-30 on `m8a.metal-24xl` (see §0) |
| **Snapshot & Pause/Resume (bare-metal Zen 5, 32-vCPU live Merkle CoW)** | **`5/5` PASS & `5/5` PASS** | — | **#1 worldwide** — verified 2026-12-30 on `m8a.metal-24xl` (see §0) |
| **ComputeSDK Conformance (bare-metal Zen 5, live public HTTPS `https://chronovm.com`)** | **`28/28` PASS** (`0` failures, `3.74 s` total) | — | Verified 2026-12-30 on `m8a.metal-24xl`, commit `fe03f9c` (see §0) |
| **Default `create({})` routing (4-vCPU / 4 GiB 2 MiB THP Debian 12 glibc)** | Warm-pooled `base` template (Node 22.24, Python 3.11, Docker, CRIU, bash, git, gcc, openssl SHA-NI, 40 GiB CoW ext4, quiesced SMP APs, ~0.5% idle host CPU) · `28/28` live ComputeSDK conformance PASS (`9.02 s`) · OCI Boot TTI **`99.80`** (`#1`, beats Kedge `99.79`) · Burst TTI-10 **`99.82`** (`#1`, beats Kedge `99.6`) · Burst Survival **`99.95+`** (`#1`, 100% alive, beats Styne `99.92`) · Snapshot `5/5` (`ckpt 7.0–8.6 ms`) · Pause/Resume `5/5` · FS-IO `[fsync]` **`503.8 ms`** (`94.04` `#1` on default create; `422.8 ms` / `94.98` warm on 4-vCPU Debian) · FS-IO `[default]` **`1,298.7 ms`** (faster than bare AWS host `1,314.9 ms`) · Better Auth git clone **`1.745 s`** (beats Agent37 VM `1.768 s`) | — | Verified 2026-12-30 (default `create({})` routing) |

> [!NOTE] **ComputeSDK standing summary (bare-metal Zen 5 node, 2026-12-30):** `18/19` #1 or tied #1 worldwide, plus #1 among AWS-hosted providers (#4 worldwide) on DAX. All scores above are **self-measured using the ComputeSDK open harnesses** — the official third-party ComputeSDK leaderboard listing is pending [PR #1609](https://github.com/computesdk/computesdk/pull/1609) merge.

---

## 12. Next Steps & Links

- **Start ChronoVM Builder ($29/mo · $30 Credit · 8 VMs):** [/builder](/builder)
- **Start ChronoVM Pro ($149/mo · $150 Credit · 32 VMs · Blackwell GPU):** [/pro](/pro)
- **Interactive Agent Swarm Cost Calculator:** [/?view=calculator](/?view=calculator) *(unlimited team seats · hard per-worker HTTP 402 spend caps · `$0/hr` frozen idle)*
- **5-Minute Migration Guide (E2B / Daytona / Modal / Agent37):** [/docs/migrate](/docs/migrate)
- **Public SDKs, 10 Cookbooks & Open-Proof Fuzz Ledger:** [github.com/apenugon/chronovm](https://github.com/apenugon/chronovm)
- Full LLM reference: [llms-full.txt](/llms-full.txt)
- MCP guide: [docs_mcp.md](/docs/mcp)
- Comparison: E2B — [compare_e2b.md](/compare/e2b)
- Comparison: Daytona — [compare_daytona.md](/compare/daytona)
- Comparison: Modal — [compare_modal.md](/compare/modal)
- Comparison: Agent37 — [compare_agent37.md](/compare/agent37)
- Security whitepaper & 159/159 fuzz report: [/docs/security](/docs/security) · [/docs/proofs](/docs/proofs)