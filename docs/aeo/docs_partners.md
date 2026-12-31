# ChronoVM Founding Swarm Partner Program

> **Free Pro ($149/mo waived for 6 months) + $500 in Bare-Metal Zen 5 & Blackwell GPU Credits — Zero Strings Attached.**

Building agent swarms, autonomous coding factories, browser fleets, or RL/eval rollout harnesses? We want power builders stress-testing ChronoVM in production and telling us brutally where it shines and where it breaks.

## What Founding Swarm Partners Receive

| Benefit | Included |
|---|---|
| **Plan Tier** | **Pro ($149/mo waived for 6 months)** |
| **Compute & GPU Credits** | **$500.00 included credit** (active 4 vCPU / 8 GiB KVM = `$0.015/hr`; idle freeze = `$0.00/hr`) |
| **Concurrency** | **32 concurrent Linux 6.12 KVM microVMs** |
| **Elastic Burst Compute** | **Up to 32 vCPU / 64 GiB live scaling** on 96-core bare-metal AMD EPYC 9R45 Zen 5 (`nproc=32`) |
| **Memory Snapshots & Fork** | **7.44 ms live RAM+Disk Merkle checkpoint · 11.45 ms live CoW fork** (public cloud verified) |
| **GPU Teleport** | **NVIDIA RTX Pro 6000 Blackwell (96 GB VRAM)** |
| **Native MCP & SDKs** | Remote Streamable HTTP (`https://chronovm.com/mcp`), Python (`pip install chronovm`), Claude Code, Codex, LangGraph, CrewAI, Browser-Use, Inspect AI |
| **Audience / Community Code** | Optional custom code (e.g., `YOURNAME`) giving your viewers **free Builder tier ($29/mo) + $30 credit** |

---

## Independent Public Proof (Microsoft GitHub-Hosted `ubuntu-latest` Runner)

Don't take our word for it — every metric below was measured over the public internet from Microsoft's GitHub-hosted `ubuntu-latest` cloud runner against live `https://chronovm.com` ([**Run #52901973839**](https://github.com/apenugon/chronovm/actions/runs/52901973839)):

- **Single Sandbox TTI (`5/5 PASS`):** **`12.81 ms` median** (`9.76–21.62 ms`, including public internet RTT)
- **`10×` Concurrent Burst TTI (`10/10 PASS`):** **`35.81 ms` median** (`144.53 ms` total wall for 10 simultaneous KVM microVMs)
- **Live Merkle CoW Checkpoint + Fork + Conformance (`7/7 PASS`):** **`7.44 ms` checkpoint · `11.45 ms` fork** (state inheritance, branch mutation isolation & FORCE-RLS `GET`/`DELETE` verified)
- **32-vCPU Elastic SMP Burst:** **`nproc=32` in `42.48 ms` (`PASS`)**
- **Durable `/workspace` SQLite `fsync` (`200` FULL/DELETE commits):** **`1.46 ms` (`136,986` commits/s)**

Verify it yourself in 60 seconds with zero external dependencies:

```bash
curl -sLO https://raw.githubusercontent.com/apenugon/chronovm/main/examples/benchmark-swarm/verify_live_public.py
CHRONOVM_API_KEY="cvm_..." python3 verify_live_public.py
```

---

## Have a Partner or Community Code? Redeem in 1 Click

1. **Direct Partner Link:** Open `https://chronovm.com/partner/<YOUR_CODE>` — signs in with GitHub OAuth and automatically activates your Pro / Builder plan + compute credits on the spot.
2. **Already Signed In? Redeem via API:**

```bash
curl -sS -X POST https://chronovm.com/edge/v1/promo/redeem \
  -H "Authorization: Bearer $CHRONOVM_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{"code":"FOUNDING-SWARM"}'
```

3. **Request a Dedicated Partner Code or Custom Audience Code:** Email **`akul@medexfinance.com`** with your GitHub handle, YouTube/X/blog link, or swarm project.
