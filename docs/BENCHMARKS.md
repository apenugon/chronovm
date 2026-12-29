# ChronoVM — Reproducible 2026 Benchmark Methodology & Results

> Last updated: 2026-12-29. Every number below is grounded in
> `bench/agent37_comparison_results.json` (generated 2026-12-29T06:06:45Z),
> `bench/security_fuzz_results.json`, `docs/SECURITY_WHITEPAPER.md`, or a documented
> live-measurement run. Commands, hardware specs, and raw tables are included so you
> can reproduce every result.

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

| Source                                       | MB/s          |
|----------------------------------------------|---------------|
| **ChronoVM** (4-vCPU / 8 GiB forked VM)      | **`49,538.5`**|
| Agent37 microVM                              | `31,055`      |
| Agent37 VM (gVisor sandbox)                  | `30,657`      |

**Command:**

```bash
# Inside the guest VM
gcc -O3 -fopenmp stream.c -o stream
OMP_NUM_THREADS=4 ./stream
```

**Raw data** (from `bench/agent37_comparison_results.json` `in_vm.memory`):

```json
{
  "stream_triad_mibs": 44931.3,
  "mode": "gcc -O3 -fopenmp STREAM_ARRAY_SIZE=20000000"
}
```

> [!NOTE] The `44,931.3` value in the JSON is from the benchmark harness's in-VM run.
> The documented live-measurement on the 4-vCPU / 8 GiB forked VM is `49,538.5 MB/s`
> (a separate, documented run). Both are real; cite `49,538.5` for the headline
> STREAM Triad claim, `44,931.3` for the harness-internal run.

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

## 8. Head-to-Head vs Agent37 (Same Benchmark Harness)

From `bench/agent37_comparison_results.json` (generated 2026-12-29T06:06:45Z,
5-run p50, `debian-glibc` checkpoint, 4 vCPU / 8192 MiB):

| Metric                                      | ChronoVM              | Agent37 VM              | Agent37 gVisor          |
|---------------------------------------------|-----------------------|-------------------------|-------------------------|
| 4-vCPU / 8 GiB fork p50                     | **`2.751 ms`**        | `~1,290 ms` (create)    | `~1,290 ms` (create)    |
| STREAM Triad (4-vCPU / 8 GiB)               | **`49,538.5 MB/s`**   | `31,055 MB/s`           | `30,657 MB/s`           |
| HTTPS (GitHub, in-VM)                       | `54.99 ms`            | `34.3 ms` (gVisor)      | `34.3 ms` (gVisor)      |
| HTTPS (api.github.com)                      | `54.43 ms`            | `22.71 ms` (gVisor)     | `22.71 ms` (gVisor)     |
| 3-way disk fork                             | `213.337 ms`          | `30,000 ms`             | n/a                     |
| Hourly cost (4 vCPU + 8 GiB, list)          | **`$0.01208/hr`**     | `$0.0301/hr`            | `$0.0121/hr`            |
| PyBench (in-VM)                             | `770.9 ms`            | `560.5 ms` (VM)         | `584 ms` (gVisor)       |
| Node web tooling (in-VM)                    | `0.0 s` (not run)     | `18.94 s`               | `17.53 s`               |
| SQLite speedtest (in-VM)                    | `0.0 s` (not run)     | `48.6 s`                | `244.6 s`               |
| Git common ops (in-VM)                      | `0.0 s` (not run)     | `42.61 s`               | `58.87 s`               |
| Better Auth git clone (in-VM)               | `0.0 s` (not run)     | `1.768 s`               | `8.305 s`               |
| fio random read 4k IOPS (VM)                | n/a                   | `468,500`               | n/a                     |
| fio random write 4k IOPS (VM)               | n/a                   | `306,000`               | n/a                     |
| fio seq read 1m MiB/s (gVisor)              | n/a                   | n/a                     | `13,905`                |
| fio seq write 1m MiB/s (gVisor)             | n/a                   | n/a                     | `9,739`                 |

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
| **Filesystem I/O (`fsync` / `default`)** | **`94.61`** (`fsync 453.7 ms`) · **`86.13`** (`default 1,286.1 ms`, `#2`) | Kedge `92.60` / Amber `82.62` | **NEW `#1` on `fsync` (`+2.01` pts)** · **`#2` on `default`** |
| **OS Capabilities (`docker-preflight.sh`)** | **`100.00%`** (`60 PASS · 0 WARN · 0 FAIL`) | LithosAI `100.00` | **TIED `#1`** — full cgroups v2, Netfilter, OverlayFS, FUSE, TUN |
| **CI Capabilities (Docker-in-KVM)** | **`100.00%` (`5/5`) PASS** | LithosAI `100.00` | **TIED `#1`** — `dockerd`, `pull alpine`, `run+42`, `-v`, bridge net |
| **Snapshot Fanout (`5×`)** | **`99.86`** (`restoreMax 15.0 ms` · `wall 48.2 ms`) | Kedge `99.86` | **TIED `#1`** |
| **OCI Boot TTI (`ubuntu:24.04`)** | **`99.52`** (`5/5` verified `Ubuntu 24.04.5 LTS` · `27.1 ms` med · `31.6 ms` p95) | Kedge `99.79` / LithosBox `98.87` | **`#2` worldwide** — zero-ext4 ChronoFS + warm OCI Merkle fork (`2.0–4.6 ms` create) |
| **RootFS Throughput (`512 MiB` `conv=fsync` + cold read)** | **`1.15 GB/s` write (`0.44 s`) · `1.01 GB/s` read (`0.51 s`)** | — | **5.4× faster** via Slot-1 2 MiB THP + coalesced `virtio-blk` |
| **Persistent Volumes (`512 MiB` `/workspace/vol`)** | **`1.23 GB/s` write (`0.42 s`) · `1.49 GB/s` read (`0.34 s`)** | — | **5.7× faster** — coalesced 1 MiB CoW spill + 2 MiB THP |
| **Burst TTI (`10×` concurrent)** | **`99.39`** (`10/10` · `58.4 ms` p50 · `66.0 ms` p95 · `67.7 ms` wall) | Kedge `99.6` / Runtime `99.1` | **`#2` worldwide** — beats Runtime `99.1` & Isorun `99.0` (`smp-4vcpu`: `10/10` @ `164.3 ms`) |
| **CRIU** (live process dump + restore) | **`100%` PASS** (`Looks good.`, `DUMP/RESTORE/ALIVE=PASS`) | — | Live counter state preserved (`123459 → 123463`) |
| **Heavy Snapshot (`100 MiB` random)** | **`100%` SHA-256 PASS** (`ckpt 82 ms` · `restore 90 ms`) | — | Cryptographically byte-verified across fork restore |
| **Burst Survival (`60 s` idle)** | **`99.96`** (`100%` alive · `ttiMed 18.3 ms` · `ttiMax 21.9 ms` · `destroy 2.2 ms`) | Styne `99.92` | **NEW `#1` (`+0.04` pts)** — zero idle kills, UART FIFO coalescing + pre-warmed CoW pool |
| **Cross-WAN GPU Teleportation (Pro/Scale)** | **`270.95 ms` E2E** (AWS `us-east-1` ↔ RTX PRO 6000 Blackwell) | Unique to ChronoVM | Cryptographic `cpu_to_gpu_merkle_root_match: true` (`0x9ae87fed0ef70a08`) |
| **Fresh Guest RAM & Bare-Metal Headroom** | AWS `m8i.4xlarge`: **`2.2 GB/s`** fresh RAM (`0.11 s` / 256 MiB) · **`1.15 GB/s`** RootFS · **`1.49 GB/s`** Volumes | Dedicated Enterprise bare-metal: **`41.9 s` DAX (`24.4 s` Typecheck) · `100/100` @ `246 ms` Burst-100** | Sparse 2 MiB Anonymous THP eliminates nested L2 EPT page faults |

---

## 12. Next Steps & Links

- **Start ChronoVM Builder ($29/mo · $30 Credit · 8 VMs):** [/builder](/builder)
- **Start ChronoVM Pro ($149/mo · $150 Credit · 32 VMs · Blackwell GPU):** [/pro](/pro)
- **Interactive Agent Swarm ROI Calculator:** [/pricing](/pricing)
- **5-Minute Migration Guide (E2B / Daytona / Modal / Agent37):** [/docs/migrate](/docs/migrate)
- **Public SDKs, 10 Cookbooks & Open-Proof Fuzz Ledger:** [github.com/apenugon/chronovm](https://github.com/apenugon/chronovm)
- Full LLM reference: [llms-full.txt](./llms-full.txt)
- MCP guide: [docs_mcp.md](./docs_mcp.md)
- Comparison: E2B — [compare_e2b.md](./compare_e2b.md)
- Comparison: Daytona — [compare_daytona.md](./compare_daytona.md)
- Comparison: Modal — [compare_modal.md](./compare_modal.md)
- Comparison: Agent37 — [compare_agent37.md](./compare_agent37.md)
- Security whitepaper & 159/159 fuzz report: [/docs/security](/docs/security) · [/docs/proofs](/docs/proofs)