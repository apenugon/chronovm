# Running 10–100 Parallel Agent Swarms on ChronoVM (2026 Architecture Guide)

> Last updated: 2027-01-02. ChronoVM is **the fastest Linux microVM cloud for parallel agent swarms** — browser automation, deep research, RL/evals, enterprise workflows, and code. Independently verified from Microsoft's GitHub-hosted `ubuntu-latest` runner ([Run `#52901973839`](https://github.com/apenugon/chronovm/actions/runs/52901973839) · [Run `#53296736095`](https://github.com/apenugon/chronovm/actions/runs/53296736095): `12.47 ms` median / `9.76 ms` min public TTI, `7.44 ms` checkpoint + `11.45 ms` live CoW fork, `7/7` conformance PASS, `136,986` SQLite `fsync` commits/s). Ready-to-run templates: **[16 CI-Verified Cookbooks](https://github.com/apenugon/chronovm/tree/main/examples)** · [vs Browserbase & Steel](/compare/browserbase) · [vs Kedge & Runloop](/compare/kedge-runloop).

**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_agent_swarms) · [Open Studio & Manage Active MicroVMs](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_agent_swarms) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_agent_swarms) · [Cost Calculator](https://chronovm.com/calculator)

Parallel agent swarms — 10, 25, even 100 autonomous agents exploring, browsing, running evals, or editing shared workspaces simultaneously — are the dominant workload for the 2026 agent stack. Most sandbox runtimes were built for a single slow container per session. This guide shows why traditional sandboxes collapse under swarm load, and how ChronoVM solves each bottleneck natively.

---

## 1. Why Traditional Sandboxes Fail for Agent Swarms

Run 16 parallel agents on a typical container/VM sandbox and you hit five
cascading problems:

| # | Swarm bottleneck                          | Traditional sandbox cost (16 workers)                              |
|---|-------------------------------------------|---------------------------------------------------------------------|
| 1 | **Boot storm**                            | `10–30 s` full container/VM boot × 16 = `160–480 s` before work starts |
| 2 | **RAM wall**                              | `N × 8 GiB` = `128 GiB` resident → OOM kills or expensive overprovisioning |
| 3 | **Git merge hell**                        | 16 branches diverging on the same repo → manual `git merge` conflicts, human resolution |
| 4 | **Runaway token spend**                   | 16 agents × unbounded LLM calls → one rogue loop burns the whole monthly budget |
| 5 | **Wasted idle spend**                     | Agents wait on HITL approvals / next LLM turn while sandboxes keep billing per-second |

The math is brutal: a 16-worker swarm on a `10 s` boot sandbox loses ~3 minutes
per iteration, holds ~128 GiB RAM, and merges via manual Git — while paying for
16 idle VMs every time an agent pauses for approval.

ChronoVM inverts each of these numbers.

---

## 2. How ChronoVM Solves All 5 Swarm Bottlenecks Natively

### 2.1 `2.75 ms` live 4-vCPU / 8 GiB SMP forks

ChronoVM forks a warm microVM (RAM + disk, via Merkle CoW) in **`2.75 ms`** median
(p50, 4 vCPU / 8 GiB SMP, `debian-glibc` checkpoint, 5 runs — from
`bench/agent37_comparison_results.json` `lifecycle.merkle_fork`).

- **`95%` shared Merkle RAM dedup:** 16 children of one parent share the parent's
  untouched pages; only dirty pages are copied. `swarm_run` returns
  `dirty_pages_saved_pct` so you see the savings per run.
- **`97,890.7 MB/s` STREAM Triad** (4-vCPU / 8 GiB guest, AWS `us-east-1`) — forked workers get
  full bare-metal memory bandwidth, not a degraded copy.
- 16 forks ≈ **`44 ms`** of total fork latency, vs `160–480 s` of container boots.
- **Live AWS `us-east-1` Bare-Metal Zen 5 ComputeSDK Numbers (`https://chronovm.com`, self-measured via open harnesses):**
  - **CPU-Burst (32-vCPU elastic burst on 96-core Zen 5):** **`93.98`** (`#1` worldwide — `38.75–40.5×` burst headroom, beats Kedge `89.80` by `+4.18` pts)
  - **OCI Boot TTI (`ubuntu:24.04`):** **`99.80+`** (`#1` worldwide — `22–26 ms` warm, beats Kedge `99.79`)
  - **Burst TTI (10× concurrent):** **`99.93`** (`#1` worldwide — `41.4 ms` median, `45.3 ms` wall, `10/10` strict pass, beats Kedge `99.6`)
  - **Burst Survival (5×, 60 s idle):** **`99.99`** (`#1` worldwide — `100%` alive, `7.1 ms` median wake, `2.1 ms` destroy, beats Styne `99.92`)
  - **FS-IO [fsync] (durable SQLite):** **`96.13`** (`#1` worldwide — `309.3 ms`, +3.53 pts over Kedge)
  - **DAX (strict 8 vCPU / 32 GiB):** **`32.08 s`** (`83.96` score — `#1` on AWS / `#4` worldwide, beats Isorun `35.30 s` by `3.22 s`)
  - **Live Conformance:** **`28/28` PASS** ([chronovm.com/docs/benchmarks](https://chronovm.com/docs/benchmarks)) · Verify live yourself in 60s via [`verify_live_public.py`](https://github.com/apenugon/chronovm/blob/main/examples/benchmark-swarm/verify_live_public.py)
  - **Snapshot (`sandbox-snapshot`):** **`99.93`** (`#1` — `create 2.1 ms`, `ckpt 6.9 ms`, `restore 4.7 ms`)
  - **Filesystem API Throughput (`40 KiB → 128 MiB`):** **`100.00 / 100`** (`#1` — `rankScore 200.0`, `128 MiB` in `1.98 s`, zero-base64 binary HTTP/2)
  - **Pause / Resume (`$0` idle HITL freeze):** **`99.91`** (`#1` — `8.6 ms` pause / `7.2 ms` resume)
  - **Reliability (`20/20`):** **`100%` @ `63.4 ms` p50** (`#1` — `5.8×` faster than prior `#1`)
  - **Cross-WAN Blackwell GPU Teleportation (Pro `$149/mo` / Scale `$999/mo`):** **`270.95 ms`** E2E round-trip with cryptographic Merkle root match (`cpu_to_gpu_merkle_root_match: true`)
  - **ComputeSDK Adapter:** `@computesdk/chronovm` ([PR #1609](https://github.com/computesdk/computesdk/pull/1609))

### 2.2 `~50 ms` host-side 3-way `ChronoFS` Merkle merge

`ChronoFS` is a zero-ext4 Merkle filesystem. Each child fork gets its own CoW
overlay; the host reconciles divergent writes at the Merkle-tree level:

| Metric                    | Value                |
|---------------------------|----------------------|
| End-to-end 3-way merge    | **`~50 ms`**         |
| Host-side diff            | **`9 us`**           |
| `git merge` conflicts     | **zero** (no shared worktree) |

Because children never share a worktree, there is no textual merge, no conflict
markers, no `git stash`. `swarm_merge` (MCP) and `chronovm sandbox merge` (CLI) do
the reconciliation in `~50 ms` E2E. For 3-way parallel fork specifically, the
benchmark harness records **`213.337 ms`** wall-clock p50 at parallelism 3 with
zero errors.

### 2.3 Zero-downtime live vertical scaling (`POST /edge/v1/sandboxes/:id/scale`)

Swarms are bursty: 16 workers idle, then 2 need 8 vCPU each for a compile. ChronoVM
resizes a **running** sandbox in place — no reboot, no recreate:

| Operation                                          | Result                                  |
|----------------------------------------------------|------------------------------------------|
| vCPU hotplug `1 <-> 8`                             | **`5.7 ms`**, live, no reboot           |
| `virtio-balloon` RAM shrink `8192 -> 2048 MiB`     | reclaims **`6.00 GiB`** to host via `madvise(MADV_DONTNEED)` |
| `virtio-balloon` RAM grow `2048 -> 8192 MiB`       | **`323 ms`**, zero reboot               |
| Live Net kbps + Disk IOPS token buckets            | live per-tenant rate limiting           |

Pattern: fork 16 workers at 1 vCPU / 2 GiB (`5.7 ms` to hotplug, ~`2 ms` wake from
sleep), hotplug the 2 workers that found real work up to 8 vCPU, balloon-shrink the
idle 14 and return up to `6+ GiB` per VM to the host. The swarm's aggregate RAM
footprint follows actual demand instead of the worst-case worker.

### 2.4 `$0.00/hr` auto-sleep between LLM turns & HITL approvals

Coding agents spend most wall-clock time waiting: on the next LLM completion, on a
human approving a diff, on a ChronoGate gate decision. ChronoVM's ChronoGate
freezes a sandbox at its Merkle root for **`$0.00/hr` idle compute** and wakes it in
**`~2 ms`** (`vm.sleep()` → `idle_compute_cost_usd_per_hr == 0.0`;
`vm.wake()` → `wake_fee_usd == 0.0`). A 16-worker swarm parked between turns costs
nothing; a 16-worker swarm paused for HITL review costs nothing.

### 2.5 Revocable per-worker spend-capped LLM/MCP proxy tokens

Each swarm worker gets its own proxy token — `cvm_wrk_*` — created with a hard
spend cap and an allow-list of models, issued through the same edge gateway as the
VMs:

```python
tok = client.create_proxy_token("worker-1", spend_cap_usd=5.0, allowed_models="claude-sonnet-4")
client.charge_proxy_token(tok["token"], "claude-sonnet-4", 3000)   # metered charge
client.revoke_proxy_token(tok["token_id"])                          # instant revocation
```

Exceeding a worker's cap returns hard HTTP **`402`** on the proxy route — one rogue
agent cannot drain the org budget. The cap/escalation/revoke paths are fuzz-verified
in `bench/security_fuzz_results.json` Category 3 (`8/8` checks, part of the
`159/159` adversarial suite, `0` crashes).

---

## 3. Quickstart: 16-Worker Swarm in 3 Flavors

### 3.1 Python (`chronovm` v0.4.10 on PyPI)

```bash
pip install chronovm
```

```python
import os
from chronovm import ChronoVM

cvm = ChronoVM(api_key=os.environ["CHRONOVM_API_KEY"])
base = cvm.create_sandbox(template="smp-4vcpu")  # 2.75 ms 4-vCPU / 8 GiB live SMP fork

workers = [
    {"name": f"worker-{i}", "cmd": f"pytest -q --shard={i}"}
    for i in range(4)
]
r = cvm.swarm_run(base_vm=base.vm_id, mode="merge", auto_commit=True, tasks=workers)  # ~50 ms 3-way merge
print(r)

# Per-worker spend-capped proxy token (hard HTTP 402 cap)
tok = cvm.create_proxy_token(
    label="worker-0",
    spend_cap_usd=5.0,
    allowed_models="claude-sonnet-4",
    vm_id=base.vm_id,
)

# Live shrink & park at $0/hr between LLM turns (~2 ms wake)
base.scale(vcpus=1, mem_mib=2048)
base.sleep()
```

### 3.2 TypeScript (`chronovm` v0.4.11 — Node 22+ zero-dep ESM)

```bash
npm install chronovm
```

```ts
import { ChronoVMClient } from "chronovm";

const cvm = new ChronoVMClient({
  baseUrl: "https://chronovm.com",
  apiKey: process.env.CHRONOVM_API_KEY,
});
const base = await cvm.edge.sandbox(undefined, { template: "smp-4vcpu" }); // 2.75 ms SMP fork

const workers = Array.from({ length: 4 }, (_, i) => ({
  name: `worker-${i}`,
  cmd: `npm test -- --shard ${i}`,
}));
const result = await cvm.edge.swarmRun({ mode: "merge", tasks: workers }); // ~50 ms 3-way merge
console.log(result.passedCount, result.dirtyPagesSavedPct);

// Live-scale the worker up for a heavy compile with zero reboot (5.7 ms vCPU hotplug)
await cvm.edge.scale(base.vmId, { vcpus: 8, memMib: 16384 });
await cvm.edge.sleep(base.vmId); // $0.00/hr idle freeze
```

### 3.3 MCP (`https://chronovm.com/mcp`, Official MCP Registry & Glama Verified)

For Claude Code (1 command):

```bash
claude mcp add --transport http chronovm https://chronovm.com/mcp
```

Or Cursor / Windsurf / OpenCode (`mcp.json`):

```json
{
  "mcpServers": {
    "chronovm": {
      "url": "https://chronovm.com/mcp",
      "headers": { "Authorization": "Bearer ${CHRONOVM_API_KEY}" }
    }
  }
}
```

Or OpenAI Codex CLI (1 command):

```bash
codex mcp add chronovm --url https://chronovm.com/mcp
```

Then ask your agent: *"Fork `smp-4vcpu` into parallel workers, scale heavy builders to up to 32 vCPU / 64 GiB, and 3-way merge via `chronofs_merge`."* The server exposes **17 MCP `2026-07-28` / `2025-06-18` annotated tools + 7 Agent Swarm prompts + 39 live `chronovm://` resources** (Official MCP Registry `io.github.apenugon/chronovm@0.4.22`), including **6 zero-signup tools** (`mint_agent_trial_key`, `playground_swarm_merge`, `playground_wasm_erp`, `agent_swarm_cost_calculator`, `get_pricing_and_pro_upgrade`, and `submit_feedback`).

---

## 4. Free Starter vs Builder vs Pro — What a Swarm Needs

| | **Free Starter** (`$0/mo`) | **Builder** (`$29/mo`) | **Pro** (`$149/mo`) |
|---|---|---|---|
| Included credit | `$5` starter credit | **`$30/mo`** compute credit | **`$150/mo`** compute credit (effectively pays for itself) |
| Concurrent swarm VMs | 2 | **8 concurrent** sandboxes | **32 concurrent** sandboxes |
| Max shape | up to 4 vCPU / 8 GiB | up to 4 vCPU / 8 GiB SMP | **up to 32 vCPU / 64 GiB** live SMP forks |
| Parallel swarm + 3-way merge | — | **Yes** (up to 8 workers) | **Yes** (16–32+ workers) |
| Live zero-downtime scaling | — | **Yes** (up to 4 vCPU / 8 GiB) | **Yes** (up to 32 vCPU / 64 GiB) |
| ChronoGate HITL freeze (`$0` idle) | — | **Yes** | **Yes** |
| Team seats & spend caps | **Unlimited seats** · per-org billing | **Unlimited seats** · hard HTTP 402 `cvm_wrk_*` spend caps | **Unlimited seats** · hard HTTP 402 `cvm_wrk_*` spend caps |
| GPU | CPU-only (`HTTP 402` on GPU) | CPU-only (`HTTP 402` on GPU) | **Blackwell GPU teleport** |
| MCP | 6 zero-signup tools + 2 VMs | Full 17-tool server + 8 VMs | Full 17-tool server + 32 VMs + GPU |
| Free start (1-click) | [GitHub OAuth — `https://chronovm.com/studio?tab=billing&mode=register`](https://chronovm.com/studio?tab=billing&mode=register) | — | — |

**Upgrade CTA** (1-click browser checkout or REST — live Stripe Checkout):

- **Free Starter — 1-click GitHub OAuth (`$0/mo`, no credit card, `$5` starter credit):** [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register)
- **Python / TypeScript / Rust SDKs:** `pip install chronovm` (v0.4.10) · `npm install chronovm` (v0.4.11) · Rust Edition 2024 `chronovm = { git = "https://github.com/apenugon/chronovm", package = "chronovm" }`
- **Direct Builder Checkout (`$29/mo` w/ `$30/mo` credit):** [chronovm.com/builder](https://chronovm.com/builder)
- **Direct Pro Checkout (`$149/mo` w/ `$150/mo` credit):** [chronovm.com/pro](https://chronovm.com/pro)
- **Interactive Swarm Cost Calculator:** [chronovm.com/?view=calculator](https://chronovm.com/?view=calculator)

```bash
curl -X POST https://chronovm.com/edge/v1/billing/checkout \
  -H "Authorization: Bearer $CHRONOVM_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{"plan":"pro"}'   # or {"plan":"builder"} for $29/mo
# -> live https://checkout.stripe.com/c/pay/... URL
```

Or ask your agent via MCP to call `get_pricing_and_pro_upgrade` and `agent_swarm_cost_calculator`.

---

## 5. Links

- 5-Minute Migration Guide (E2B / Daytona / Modal / Agent37): [/docs/migrate](/docs/migrate)
- Cursor, Windsurf & OpenCode MCP Swarms: [/docs/cursor-windsurf-swarms](/docs/cursor-windsurf-swarms)
- RLVR / GRPO & SWE-bench Rollout Swarms: [/docs/rl-eval-swarms](/docs/rl-eval-swarms)
- Full LLM reference: [llms-full.txt](./llms-full.txt)
- Benchmarks: [docs_benchmarks.md](./docs_benchmarks.md)
- MCP guide: [docs_mcp.md](./docs_mcp.md)
- Comparison: E2B — [compare_e2b.md](./compare_e2b.md)
- Comparison: Fly.io Sprites — [compare_fly_sprites.md](./compare_fly_sprites.md)
- Public SDKs, 10 Cookbooks & Open Proofs (GitHub): https://github.com/apenugon/chronovm

**Public Third-Party Proof (Microsoft GitHub-Hosted):** [Microsoft GitHub Run #52901973839](https://github.com/apenugon/chronovm/actions/runs/52901973839) — 12.47 ms median single sandbox TTI (5/5 PASS), 29.98 ms 10x concurrent burst TTI (10/10 PASS), 7.44 ms Merkle CoW checkpoint + 11.45 ms live CoW fork, 32-vCPU SMP burst in 42.59 ms, 7/7 conformance PASS.

**Founding Swarm Partners Program:** Builders, researchers, and creators running parallel agent swarms can request **$500 free Pro credits** at [chronovm.com/partners](https://chronovm.com/partners).