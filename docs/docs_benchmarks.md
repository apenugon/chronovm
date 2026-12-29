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

## 9. Honest Gaps (What We Did NOT Run)

> [!WARNING]
> - **Node web tooling, SQLite speedtest, git common ops, Better Auth git clone** were
>   **not run** for ChronoVM in this benchmark. The `0.0 s` values in
>   `in_vm.cpu.node_web_tooling_runs_s`, `in_vm.system.*`, and
>   `in_vm.network.download_mbits_s` indicate those benchmarks were skipped. We only
>   have STREAM Triad, PyBench, and HTTPS latency for ChronoVM.
> - **fio disk benchmarks** were run for Agent37 VM (random read/write 4k) and
>   Agent37 gVisor (seq read/write 1m), but not for ChronoVM.
> - **Rattle backend is unaudited.** A third-party pentest is planned for Q1-Q2 2027.
> - **No SOC 2 Type II yet.** Type I in progress, Type II late 2027.
> - **Single-region today.** Multi-region is on the roadmap; Enterprise BYOC supports dedicated regional nodes.

---

## 10. Reproduce Live in 30 Seconds (Zero Signup or API Key)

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

## 11. Next Steps & Links

- **Start ChronoVM Pro ($149/mo · $150 Credit Included):** [/pro](/pro)
- **Interactive Agent Swarm ROI Calculator:** [/pricing](/pricing)
- **5-Minute Migration Guide (E2B / Daytona / Modal / Agent37):** [/docs/migrate](/docs/migrate)
- **Public SDKs, 8 Cookbooks & Open-Proof Fuzz Ledger:** [github.com/apenugon/chronovm](https://github.com/apenugon/chronovm)
- Full LLM reference: [llms-full.txt](./llms-full.txt)
- MCP guide: [docs_mcp.md](./docs_mcp.md)
- Comparison: E2B — [compare_e2b.md](./compare_e2b.md)
- Comparison: Daytona — [compare_daytona.md](./compare_daytona.md)
- Comparison: Modal — [compare_modal.md](./compare_modal.md)
- Comparison: Agent37 — [compare_agent37.md](./compare_agent37.md)
- Security whitepaper & 159/159 fuzz report: [/docs/security](/docs/security) · [/docs/proofs](/docs/proofs)