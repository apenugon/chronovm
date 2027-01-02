# ChronoVM Founding Swarm Partner Program

> **Free Pro ($149/mo waived for 6 months) + $500 in Bare-Metal Zen 5 & Blackwell GPU Credits — Zero Strings Attached.**

**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_partners) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_partners) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_partners) · [Cost Calculator](https://chronovm.com/?view=calculator)

Building agent swarms, autonomous coding factories, browser fleets, or RL/eval rollout harnesses? We want power builders stress-testing ChronoVM in production and telling us brutally where it shines and where it breaks.

## What Founding Swarm Partners Receive

| Benefit | Included |
|---|---|
| **Plan Tier** | **Pro ($149/mo waived for 6 months)** — **unlimited team seats ($0/seat)** & **hard per-worker HTTP 402 spend caps** |
| **Compute & GPU Credits** | **$500.00 included credit** (active 4 vCPU / 8 GiB KVM = `$0.015/hr`; idle freeze = `$0.00/hr`) |
| **Concurrency** | **32 concurrent Linux 6.12 KVM microVMs** |
| **Elastic Burst Compute** | **Up to 32 vCPU / 64 GiB live scaling** on 96-core bare-metal AMD EPYC 9R45 Zen 5 (`nproc=32`) |
| **Memory Snapshots & Fork** | **7.44 ms live RAM+Disk Merkle checkpoint · 11.45 ms live CoW fork** (public cloud verified) |
| **GPU Teleport** | **NVIDIA RTX Pro 6000 Blackwell (96 GB VRAM)** |
| **Native MCP & SDKs** | Remote Streamable HTTP (`https://chronovm.com/mcp`, `v0.4.22` · `17` tools · `39` resources · `8/8` Claude Directory PASS), Native Claude Code Plugin (`/plugin marketplace add apenugon/chronovm`), Gemini CLI Extension (`Piebald-AI/awesome-gemini-cli` merged), Official Rust Edition 2024 SDK (`sdk/rust`), Python (`pip install chronovm==0.4.10` w/ UK AISI Inspect AI `--sandbox chronovm`), TypeScript (`npm install chronovm@0.4.11`), Codex, LangGraph, CrewAI, Browser-Use |
| **Audience / Community Code** | Optional custom code (e.g., `YOURNAME`) giving your viewers **free Builder tier ($29/mo) + $30 credit** |

---

## Independent Public Proof (Microsoft GitHub-Hosted `ubuntu-latest` Runner)

Don't take our word for it — every metric below was measured over the public internet from Microsoft's GitHub-hosted `ubuntu-latest` cloud runner against live `https://chronovm.com` ([**Run #53314468030**](https://github.com/apenugon/chronovm/actions/runs/53314468030), [**Run #52926065715**](https://github.com/apenugon/chronovm/actions/runs/52926065715) & [**Run #52926671722**](https://github.com/apenugon/chronovm/actions/runs/52926671722)):

- **Single Sandbox TTI (`5/5 PASS`):** **`12.47 ms` median** (`11.33 ms` min; **`9.76 ms`** all-time min on `#52901973839`, including public internet RTT)
- **`10×` Concurrent Burst TTI (`10/10 PASS`):** **`29.98 ms` median** (**`142.08 ms`** fastest total wall for 10 simultaneous KVM microVMs)
- **Live Merkle CoW Checkpoint + Fork + Conformance (`7/7 PASS`):** **`7.44 ms` checkpoint · `11.45 ms` fork** (state inheritance, branch mutation isolation & FORCE-RLS `GET`/`DELETE` verified)
- **32-vCPU Elastic SMP Burst:** **`nproc=32` in `42.59 ms` (`PASS`)**
- **Durable `/workspace` SQLite `fsync` (`200` FULL/DELETE commits):** **`1.23 ms` (`162,601` commits/s)**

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

3. **Request a Dedicated Partner Code or Custom Audience Code:** Email **[akul@medexfinance.com](mailto:akul@medexfinance.com?subject=ChronoVM%20Founding%20Swarm%20Partner%20Request)** with your GitHub handle, YouTube/X/blog link, or swarm project.

---

## Don't Have a Partner Code Yet? Start in 5 Seconds

- **[Start Free Starter ($0/mo + $5 Credit, No Card)](/studio?tab=billing&mode=register)** — 1-click GitHub OAuth, instant `CHRONOVM_API_KEY`, 2 concurrent 4-vCPU KVM VMs.
- **[Upgrade Directly to Builder ($29/mo · $30 Credit · 8 VMs)](/builder)** or **[Pro ($149/mo · $150 Credit · 32 VMs · 32-vCPU Burst · Blackwell GPU)](/pro)**.
- **1-Click MCP Install (`v0.4.22` · `39` live resources):** [Add to Claude](https://claude.ai/customize/connectors?modal=add-custom-connector&connectorName=ChronoVM&connectorUrl=https%3A%2F%2Fchronovm.com%2Fmcp) · [Add to Cursor](https://cursor.com/en/install-mcp?name=chronovm&config=eyJ1cmwiOiJodHRwczovL2Nocm9ub3ZtLmNvbS9tY3AifQ%3D%3D) · [VS Code](https://vscode.dev/redirect/mcp/install?name=chronovm&config=%7B%22type%22%3A%22http%22%2C%22url%22%3A%22https%3A%2F%2Fchronovm.com%2Fmcp%22%7D) · Claude Code Plugin: `/plugin marketplace add apenugon/chronovm && /plugin install chronovm@chronovm` · **Python SDK (`v0.4.10`):** `pip install chronovm` · **TypeScript SDK (`v0.4.11`):** `npm install chronovm`.
