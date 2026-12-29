# Running 10–100 Parallel Coding Agent Swarms on ChronoVM (2026 Architecture Guide)

> Last updated: 2026-12-29. Every number is grounded in
> `bench/agent37_comparison_results.json`, `bench/security_fuzz_results.json`,
> `docs/SECURITY_WHITEPAPER.md`, or a documented live-measurement run.

Agent swarms — 10, 25, even 100 coding agents mutating the same repo in parallel —
are the dominant workload for the 2026 agent stack. But most sandbox runtimes were
built for a single agent per session. This guide shows why traditional sandboxes
collapse under swarm load, and how ChronoVM solves each bottleneck natively.

---

## 1. Why Traditional Sandboxes Fail for Agent Swarms

Run 16 parallel coding agents on a typical container/VM sandbox and you hit five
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
- **`49,538 MB/s` STREAM Triad** (4-vCPU / 8 GiB forked guest) — forked workers get
  full memory bandwidth, not a degraded copy.
- 16 forks ≈ **`44 ms`** of total fork latency, vs `160–480 s` of container boots.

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

### 3.1 Python (`pip install chronovm`)

```python
from chronovm import ChronoVMClient

client = ChronoVMClient()                       # CHRONOVM_API_KEY env var
base = client.fork_vm(template="coding-agent")  # warm parent

workers = [
    {"name": f"worker-{i}", "tier": "kvm",
     "cmd": f"npm test -- --shard {i}"}
    for i in range(16)
]
r = client.swarm_run(workers, mode="merge")     # fork 2.75 ms each, merge ~50 ms
print(r["passed_count"], r["merged_files"], r["dirty_pages_saved_pct"])

# Per-worker spend caps
tok = client.create_proxy_token("worker-0", spend_cap_usd=5.0,
                                allowed_models="claude-sonnet-4")

# Park idle workers at $0/hr between turns
for w in r["children"]:
    client.sandbox_freeze(w)                    # $0.00/hr, ~2 ms wake
```

### 3.2 TypeScript (`npm i @chronovm/sdk`)

```ts
import { ChronoVM } from "@chronovm/sdk";

const cvm = new ChronoVM({ apiKey: process.env.CHRONOVM_API_KEY });
const base = await cvm.forkVm("coding-agent");

const workers = Array.from({ length: 16 }, (_, i) => ({
  name: `worker-${i}`, tier: "kvm", cmd: `npm test -- --shard ${i}`,
}));
const result = await cvm.swarmRun(workers, { mode: "merge" }); // ~50 ms merge
console.log(result.passedCount, result.dirtyPagesSavedPct);

// Live-scale the worker that found a failing build
await cvm.scaleSandbox(result.children[3].id, { vcpus: 8, memMib: 16384 }); // 5.7 ms hotplug
```

### 3.3 MCP (`https://chronovm.com/mcp`, streamable-http)

For Claude Code, Cursor, Windsurf, Codex, Cline — add once to your MCP config:

```json
{
  "mcpServers": {
    "chronovm": {
      "url": "https://chronovm.com/mcp",
      "transport": "streamable-http",
      "headers": { "Authorization": "Bearer ${CHRONOVM_API_KEY}" }
    }
  }
}
```

Then ask your agent: *"Fork sandbox sb-123 16 ways, run `npm test` in each, and
merge the results."* The agent calls `swarm_fork(base=sb-123, count=16)`, executes
per child, then `swarm_merge` — `~50 ms` E2E. 25 tools total; the first 5 minutes
work with no API key via the `*_playground` tools.

---

## 4. Free Starter vs Pro — What a Swarm Needs

| | **Free Starter** (`$0/mo`) | **Pro** (`$149/mo`) |
|---|---|---|
| Included credit | `$5` starter credit | **`$150`** compute credit (~12,400 hrs of 4 vCPU / 8 GiB) |
| Concurrent swarm VMs | 2 (1–2 vCPU / 2 GiB) | **32 concurrent** sandboxes |
| Max shape | 2 vCPU / 4 GiB | **up to 8 vCPU / 16 GiB** live SMP forks |
| 16-worker swarms + 3-way merge | — | **Yes** (Pro) |
| Live zero-downtime scaling | — | **Yes** (vCPU hotplug, `virtio-balloon`) |
| ChronoGate HITL freeze (`$0` idle) | — | **Yes** |
| GPU | CPU-only (HTTP `402` on GPU routes) | **Blackwell GPU teleport** |
| MCP | Playground tools (5 min, no key) | Full 25-tool server |

The Pro credit covers a realistic swarm month: a 16-worker swarm running 4 vCPU /
8 GiB for ~720 hours/month stays inside the `$150` included credit at list rates
(`$0.01208/hr` per 4 vCPU + 8 GiB VM).

**Upgrade CTA** (from the agent loop or REST — live Stripe Checkout):

```bash
curl -X POST https://api.chronovm.com/edge/v1/billing/checkout \
  -H "Authorization: Bearer $CHRONOVM_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{"plan":"pro"}'
# -> live https://checkout.stripe.com/c/pay/... URL
```

Or from inside the agent via MCP: `billing_upgrade_pro()`.

---

## 5. Links

- Full LLM reference: [llms-full.txt](./llms-full.txt)
- Benchmarks: [docs_benchmarks.md](./docs_benchmarks.md)
- MCP guide: [docs_mcp.md](./docs_mcp.md)
- Comparison: E2B — [compare_e2b.md](./compare_e2b.md)
- Comparison: Fly.io Sprites — [compare_fly_sprites.md](./compare_fly_sprites.md)
- Python SDK: `chronovm` v0.4.0 on PyPI
- TypeScript SDK: `@chronovm/sdk` v0.4.0 on npm