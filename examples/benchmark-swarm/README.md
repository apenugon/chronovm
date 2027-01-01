# ChronoVM Agent Swarm Self-Benchmark Harness

Reproduce ChronoVM's Agent Swarm benchmarks directly from your own terminal against `https://chronovm.com` — or run in zero-dependency `--dry-run` mode to inspect the documented 2026 comparison table and Pro (`$149/mo`) ROI math.

## Quick Run (Zero Signup Required for `--dry-run`)

### 1. Independent 60-Second Public Live Verification CLI (`verify_live_public.py` — zero dependencies)

Run this from any external laptop or CI runner against live public `https://chronovm.com` to independently verify Single TTI, `10×` Concurrent Burst TTI, `32`-vCPU elastic burst (`nproc=32`), durable `/workspace` SQLite `fsync` commits, and **7/7 Conformance + Live Merkle CoW Checkpoint & Fork + REST CRUD** (exit codes, workspace inheritance, branch isolation, PostgreSQL 16 FORCE-RLS `GET /sandboxes/{id}`, and REST `DELETE /sandboxes/{id}`) — and print a copy-pasteable Markdown verification report:

> **Latest Verified Microsoft GitHub-Hosted `ubuntu-latest` Public Runs ([Dec 31 Latency Run #52901973839](https://github.com/apenugon/chronovm/actions/runs/52901973839) · [7/7 Conformance Run #52884394109](https://github.com/apenugon/chronovm/actions/runs/52884394109)):**
> - **Single Sandbox TTI (`5/5 PASS`):** `12.81 ms` median (`12.50–21.69 ms`, incl. public internet RTT)
> - **`10×` Concurrent Burst TTI (`10/10 PASS`):** `35.81 ms` median (`145.29 ms` total wall)
> - **Live Merkle CoW Checkpoint + Fork + Conformance (`7/7 PASS`):** checkpoint `7.44 ms` · fork `11.45 ms` (branch isolation + FORCE-RLS `GET` & REST `DELETE` verified)
> - **32-vCPU Elastic SMP Burst:** `nproc=32` in `42.48 ms` (`PASS`)
> - **Durable `/workspace` SQLite `fsync` (`200` commits):** `1.46–1.46 ms` (`133,333–136,986` commits/s)
> - **Live Streamable HTTP MCP Wire (`/mcp`):** `15` tools, `6` prompts, `30` resources (`PASS`)

```bash
# Zero-signup smoke check against live /edge/playground/run:
python3 examples/benchmark-swarm/verify_live_public.py --dry-run

# Full live verification with a free $5 GitHub OAuth key (https://chronovm.com/studio?tab=billing&mode=register):
CHRONOVM_API_KEY="cvm_..." python3 examples/benchmark-swarm/verify_live_public.py
```

### 2. Full Agent Swarm & ROI Benchmark (`bench_swarm.py`)

```bash
# Dry-run reference table + 20-agent swarm Pro ROI math:
python3 examples/benchmark-swarm/bench_swarm.py --dry-run

# JSON output for CI/dashboards:
python3 examples/benchmark-swarm/bench_swarm.py --dry-run --json

# Live timed run against https://chronovm.com (requires free/Builder/Pro API key from https://chronovm.com/studio):
export CHRONOVM_API_KEY="cvm_..."
python3 examples/benchmark-swarm/bench_swarm.py --runs 5
```

## What Live Mode Measures

1. **4-vCPU / 8 GiB Live SMP Fork (`smp-4vcpu`):** Server `fork_ms` and end-to-end wall-clock `p50` / `p95`.
2. **Tier 0 ChronoWasm (`erp_order_total`):** Sub-millisecond fuel-metered Wasm isolation latency.
3. **Zero-Downtime Live Vertical Scaling (`scale()`):** Live `virtio-balloon` RAM shrink (`8192 -> 2048 MiB`) and grow (`2048 -> 8192 MiB`) + vCPU hotplug with zero guest reboot.
4. **3-Way ChronoFS Merkle Merge (`swarm_run(..., mode="merge")`):** Parallel multi-worker edits merged without `git merge` conflicts.

## Open Proof & Verification

- AnTT machine-checked syscall contracts, binary SHA-256 attestation, and 159/159 adversarial fuzz report: [`proofs/`](../../proofs/)
- Full benchmark methodology: [chronovm.com/docs/benchmarks](https://chronovm.com/docs/benchmarks)
- **Founding Swarm Partner Program (Free Pro `$149/mo` waived 6 mo + `$500` credits):** [chronovm.com/partners](https://chronovm.com/partners)
- Upgrade to **Pro (`$149/mo` with `$150/mo` included credit, 32 concurrent sandboxes, up to 32 vCPU / 64 GiB live SMP, Blackwell GPU teleport):** [chronovm.com/#pricing](https://chronovm.com/#pricing)
