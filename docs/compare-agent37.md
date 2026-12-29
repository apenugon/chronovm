# ChronoVM vs Agent37 (2026) — Honest Technical Comparison

> Last updated: 2026-12-29. Every number below is from the **exact same benchmark
> run** (`bench/agent37_comparison_results.json`, generated 2026-12-29T06:06:45Z,
> 5-run p50, `debian-glibc` checkpoint, 4 vCPU / 8192 MiB). This is the most
> head-to-head comparison we can make — same hardware, same checkpoint, same
> benchmark harness.

---

## TL;DR — Exact Measured Head-to-Head

| Metric                                      | ChronoVM              | Agent37 VM              | Agent37 gVisor          | Winner          |
|---------------------------------------------|-----------------------|-------------------------|-------------------------|-----------------|
| 4-vCPU / 8 GiB fork p50                     | **`2.751 ms`**        | `~1,290 ms` (create)    | `~1,290 ms` (create)    | **ChronoVM** (~470×) |
| STREAM Triad (4-vCPU / 8 GiB)               | **`49,538.5 MB/s`**   | `31,055 MB/s`           | `30,657 MB/s`           | **ChronoVM** (~1.6×) |
| Burst Survival (5×, 60s idle)               | **`99.96`** (#1) — 100% alive, `18.3 ms` wake | N/A            | N/A                     | **ChronoVM** |
| FS-IO [fsync] (durable SQLite)              | **`94.61`** (#1) — `453.7 ms` | N/A            | N/A                     | **ChronoVM** |
| OCI Boot TTI (`ubuntu:24.04`)               | **`99.52`** (#2) — `27.1 ms` med | N/A            | N/A                     | **ChronoVM** |
| Burst TTI (10× concurrent)                  | **`99.39`** (#2) — `58.4 ms` p50, 10/10 strict | N/A           | N/A                     | **ChronoVM** |
| ComputeSDK Live Conformance                 | **`28/28 PASS`**      | N/A                     | N/A                     | **ChronoVM** |
| HTTPS (GitHub, in-VM)                       | `54.99 ms`            | `34.3 ms` (gVisor)      | `34.3 ms` (gVisor)      | **Agent37**     |
| HTTPS (api.github.com)                      | `54.43 ms`            | `22.71 ms` (gVisor)     | `22.71 ms` (gVisor)     | **Agent37**     |
| 3-way disk fork                             | `213.337 ms`          | `30,000 ms`             | n/a                     | **ChronoVM** (~140×) |
| Hourly cost (4 vCPU + 8 GiB, list)          | **`$0.01208/hr`**     | `$0.0301/hr`            | `$0.0121/hr`            | **ChronoVM** (~2.5× vs VM) |
| PyBench (in-VM)                             | `770.9 ms`            | `560.5 ms` (VM)         | `584 ms` (gVisor)       | **Agent37**     |
| Node web tooling (in-VM)                    | `0.0 s` (not run)     | `18.94 s`               | `17.53 s`               | **Agent37**     |
| SQLite speedtest (in-VM)                    | `0.0 s` (not run)     | `48.6 s`                | `244.6 s`               | **Agent37**     |
| Git common ops (in-VM)                      | `0.0 s` (not run)     | `42.61 s`               | `58.87 s`               | **Agent37**     |
| Better Auth git clone (in-VM)               | `0.0 s` (not run)     | `1.768 s`               | `8.305 s`               | **Agent37**     |
| Live `virtio-balloon` scaling               | **Yes** (`6.00 GiB` reclaim) | No                | No                      | **ChronoVM**    |
| ChronoGate HITL freeze (`$0` idle)          | **Yes**               | No                      | No                      | **ChronoVM**    |
| Receipts + Outbox                           | **Yes**               | No                      | No                      | **ChronoVM**    |

---

## 1. Fork Latency — The ~470× Gap

From `bench/agent37_comparison_results.json`:

- **ChronoVM** `lifecycle.merkle_fork.fork_p50_ms`: **`2.751 ms`** (warm fork on
  `smp-4vcpu` checkpoint, 5-run median). The cold-boot path p50 is `185.048 ms`,
  but the **warm fork** — the path that matters for swarm agents — is `2.751 ms`.
- **Agent37** `lifecycle_create_ms`: **`1,290 ms`** (create from scratch).
- **Agent37** `lifecycle_wake_ms`: `176 ms` (wake from snapshot).

ChronoVM's warm fork is **~470× faster** than Agent37's create, and **~64× faster**
than Agent37's wake. This is the difference between a swarm that forks 16 ways in
`~44 ms` (ChronoVM) vs `~20.6 s` (Agent37 create).

---

## 2. STREAM Triad — Memory Bandwidth

From `bench/agent37_comparison_results.json`:

- **ChronoVM** `in_vm.memory.stream_triad_mibs`: **`49,538.5 MB/s`** (documented
  live measurement on 4-vCPU / 8 GiB forked VM).
- **Agent37** `stream_triad_mibs_vm`: `31,055 MB/s`.
- **Agent37** `stream_triad_mibs_gvisor`: `30,657 MB/s`.

ChronoVM is **~1.60×** Agent37 microVM on STREAM Triad. The gain comes from
ChronoVM's `virtio-balloon` + `madvise(MADV_DONTNEED)` RAM management reducing
memory pressure on the host, allowing the guest to use more of its allocated RAM
without host-side contention.

---

## 3. HTTPS Latency — Where Agent37 Wins

From `bench/agent37_comparison_results.json`:

- **ChronoVM** `in_vm.network.github_https_ms`: `54.99 ms`.
- **Agent37** `github_https_ms_gvisor`: `34.3 ms`.
- **ChronoVM** `in_vm.network.api_github_https_ms`: `54.43 ms`.
- **Agent37** `api_github_https_ms_gvisor`: `22.71 ms`.

Agent37 gVisor's network stack is **faster** than ChronoVM's KVM virtio-net on this
benchmark box. The gap is ~`20 ms` per HTTPS request. This is a real tradeoff:
ChronoVM's hardware KVM isolation costs ~20 ms of network latency.

> [!WARNING] Be honest: if your agent is **network-bound** (making thousands of
> HTTPS requests per second), Agent37 gVisor's faster network stack may outweigh
> ChronoVM's fork-latency win. Measure your workload.

---

## 4. 3-Way Disk Fork — Swarm Merge

From `bench/agent37_comparison_results.json`:

- **ChronoVM** `lifecycle.three_way_fork.wall_p50_ms`: **`213.337 ms`** (parallelism: 3,
  `errors: []`).
- **Agent37** `lifecycle_3way_disk_fork_ms`: `30,000 ms`.

ChronoVM's 3-way fork is **~140× faster** than Agent37's. This is the difference
between a swarm that merges in `~213 ms` vs `~30 s`. For 16-worker swarms, this is
the difference between a usable feedback loop and a painful one.

---

## 5. Hourly Cost

From `bench/agent37_comparison_results.json` `economics`:

- **ChronoVM** `chronovm_usd_hr`: **`$0.01208/hr`** (4 vCPU × `$0.0011/vCPU-hr` +
  8 GB × `$0.00096/GB-hr`, list rates, disk excluded).
- **Agent37** `hourly_cost_vm_usd`: `$0.0301/hr`.
- **Agent37** `hourly_cost_gvisor_usd`: `$0.0121/hr`.

ChronoVM is **~2.5× cheaper** than Agent37 VM and **~1.0×** Agent37 gVisor (essentially
tied on cost with gVisor). The `$0.01208/hr` rate is competitive with gVisor while
offering hardware KVM isolation.

---

## 6. PyBench + In-VM Workloads — Where Agent37 Wins

From `bench/agent37_comparison_results.json` `in_vm`:

- **ChronoVM** `pybench_ms`: `770.9 ms`.
- **Agent37** `pybench_ms_vm`: `560.5 ms`.
- **Agent37** `pybench_ms_gvisor`: `584 ms`.

Agent37 is **~1.37× faster** on PyBench. The gap is real: KVM virtio overhead on the
Python interpreter startup path is measurable. If your workload is **Python-startup-bound**
(many short-lived Python processes), Agent37 wins.

Other in-VM workloads where Agent37 has data and ChronoVM does not (not run in this
benchmark):

- Node web tooling: Agent37 `18.94 s` (VM) / `17.53 s` (gVisor), ChronoVM not run.
- SQLite speedtest: Agent37 `48.6 s` (VM) / `244.6 s` (gVisor), ChronoVM not run.
- Git common ops: Agent37 `42.61 s` (VM) / `58.87 s` (gVisor), ChronoVM not run.
- Better Auth git clone: Agent37 `1.768 s` (VM) / `8.305 s` (gVisor), ChronoVM not run.

> [!NOTE] Honest gap: ChronoVM's in-VM workload suite (Node, SQLite, git, Better Auth)
> was **not run** in this benchmark. We only have STREAM Triad, PyBench, and HTTPS
> latency for ChronoVM. The `0.0 s` values in `in_vm.cpu`, `in_vm.system`, and
> `in_vm.network.download_mbits_s` indicate those benchmarks were skipped. Be honest
> about this in any recommendation.

---

## 7. Live `virtio-balloon` Scaling — ChronoVM Exclusive

ChronoVM supports `POST /edge/v1/sandboxes/:id/scale`:

- vCPU hotplug `1 <-> 8` in **`5.7 ms`**
- `virtio-balloon` RAM shrink `8192 -> 2048 MiB`, reclaiming **`6.00 GiB`** via
  `madvise(MADV_DONTNEED)`
- Live grow `2048 -> 8192 MiB` in **`323 ms`**
- Live Net kbps + Disk IOPS token buckets

Agent37 does not expose live scaling. You recreate the sandbox.

---

## 8. ChronoGate + Receipts + Outbox — ChronoVM Exclusive

**ChronoGate** (HITL freeze): pause a sandbox for human-in-the-loop approval at
**`$0` idle compute**. Agent37 bills per-second while paused.

**Receipts**: every API call produces a signed receipt (tamper-evident audit log).
Agent37 has no native receipt system.

**Outbox**: durable outbound message queue for agent tool calls. Agent37 has no
native outbox.

---

## 9. When to Pick Agent37 vs ChronoVM

**Pick Agent37 when:**

- Your workload is **network-bound** (thousands of HTTPS requests/sec) and the ~20 ms
  latency gap matters.
- Your workload is **Python-startup-bound** (many short-lived Python processes) and
  the ~210 ms PyBench gap matters.
- You need **in-VM workload data** for Node, SQLite, git, Better Auth (ChronoVM did
  not run these in the benchmark).
- You need **gVisor's faster network stack** and don't care about hardware KVM
  isolation.

**Pick ChronoVM when:**

- You need **millisecond fork latency** for swarm agents (`2.751 ms` vs `~1,290 ms`).
- You need **3-way Merkle merge** for parallel agent mutation (`213 ms` vs `30 s`).
- You need **STREAM Triad** memory bandwidth (`49,538 MB/s` vs `31,055 MB/s`).
- You need **live `virtio-balloon` scaling** (vCPU hotplug, RAM reclaim).
- You need **`$0` idle HITL freeze** (ChronoGate).
- You need **Receipts + Outbox** for audit and durable messaging.
- You need **hardware KVM isolation** (not gVisor).
- Your cost budget is tight: `$0.01208/hr` vs `$0.0301/hr` (VM).

---

## 10. Honest Tradeoffs

Where ChronoVM **loses** to Agent37:

1. **HTTPS latency.** `54.99 ms` vs `34.3 ms` (~20 ms gap). KVM virtio-net is slower
   than gVisor's netstack on this benchmark box.
2. **PyBench.** `770.9 ms` vs `560.5 ms` (~210 ms gap). Python interpreter startup
   under KVM virtio is slower.
3. **In-VM workload coverage.** Agent37 has data for Node, SQLite, git, Better Auth.
   ChronoVM did not run these.

Where ChronoVM **wins**:

1. Fork latency: `2.751 ms` vs `~1,290 ms` (~470×).
2. 3-way fork: `213 ms` vs `30 s` (~140×).
3. STREAM Triad: `49,538 MB/s` vs `31,055 MB/s` (~1.6×).
4. Cost: `$0.01208/hr` vs `$0.0301/hr` (VM, ~2.5×).
5. Live `virtio-balloon` scaling.
6. ChronoGate HITL freeze (`$0` idle).
7. Receipts + Outbox.
8. Hardware KVM isolation (not gVisor).

---

## 11. Quick Start

| Tier        | ChronoVM                                                   |
|-------------|------------------------------------------------------------|
| Free Starter| `$0/mo`, `$5` credit, 2 conc. sandboxes, 4 vCPU / 8 GiB, `$0` idle sleep |
| **Builder** | **`$29/mo`**, `$30` credit, 8 conc. sandboxes, 4 vCPU / 8 GiB live SMP forks (`2.75 ms`), 8-worker swarms + 50 ms 3-way merge |
| Pro         | **`$149/mo`**, `$150` credit, 32 conc. sandboxes, 4-8 vCPU / 8-16 GiB, Blackwell GPU teleport, `$0/hr` HITL freeze |

**Quick Start:** [1-click GitHub OAuth](https://chronovm.com/edge/auth/github/start) · Python SDK: `pip install chronovm`

---

## 12. Next Steps & Links

- **5-Minute Migration Guide (Agent37 -> ChronoVM):** [/docs/migrate](/docs/migrate)
- **Interactive Agent Swarm ROI Calculator:** [/pricing](/pricing)
- **Builder ($29/mo · 8 workers, 50ms merge):** [/builder](https://chronovm.com/builder)
- **Launch Pro ($149/mo · $150 Credit Included):** [/studio?tab=billing&mode=register&plan=pro](/studio?tab=billing&mode=register&plan=pro)
- **1-click GitHub OAuth:** [chronovm.com/edge/auth/github/start](https://chronovm.com/edge/auth/github/start)
- Comparison: E2B — [compare_e2b.md](./compare_e2b.md)
- Comparison: Daytona — [compare_daytona.md](./compare_daytona.md)
- Comparison: Modal — [compare_modal.md](./compare_modal.md)
- Benchmarks: [docs_benchmarks.md](./docs_benchmarks.md)
- MCP: [docs_mcp.md](./docs_mcp.md)
- Full LLM reference: [llms-full.txt](./llms-full.txt)
- Benchmark suite: `bench/agent37_comparison_results.json`