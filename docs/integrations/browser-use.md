# Browser-Use, Stagehand & Playwright Parallel Browser Swarms on ChronoVM


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_browser_use) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_browser_use) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_browser_use) · [Cost Calculator](https://chronovm.com/?view=calculator)

Run **10–32 isolated headless Chromium browser agents in parallel** inside hardware-isolated Linux 6.12 KVM microVMs on bare-metal AMD EPYC Zen 5 — with **12.47 ms live public Single TTI**, **11.45 ms live Merkle CoW memory forks** (fork a pre-warmed logged-in browser state 10× instantaneously!), **64×64 Merkle vision-tile diffs** (97.3% fewer VLM tokens), and **$0.00/hr idle HITL freeze**.

> **Verified Public Proof ([GitHub Actions Run #52901973839](https://github.com/apenugon/chronovm/actions/runs/52901973839)):** `12.47 ms` median Single TTI · `29.98 ms` median `10×` Concurrent Burst · `11.45 ms` Live Merkle CoW Fork (`6/6` Conformance & Isolation PASS) · `nproc=32` elastic burst in `42.59 ms`. · **1-Command Agent Skill (`chronovm-browser-swarm`, MIT):** `npx skills add apenugon/chronovm --skill chronovm-browser-swarm` (also live via Agent Skills RFC v0.2.0 at [`/.well-known/agent-skills/chronovm-browser-swarm/SKILL.md`](https://chronovm.com/.well-known/agent-skills/chronovm-browser-swarm/SKILL.md)).

---

## Why Browser Agent Swarms Break on Local Machines & Containers

1. **Prompt-injection blast radius (Simon Willison's Lethal Trifecta):** Every browser agent ingests untrusted HTML/JS from the open web. Running headless Chromium in shared-kernel Docker containers leaves host kernels, credentials, and sibling browser tabs exposed. ChronoVM gives every browser worker its own **Linux 6.12 KVM kernel**, `Seccomp:2` jailer, SSRF/egress firewall, and Split-TCB secret proxy (0 raw secrets inside the VM).
2. **Cold-starting Chromium 20× is brutally slow:** Booting 20 fresh containers + launching 20 Chromium processes + warming cookies/extensions burns 15–40 seconds per batch. With ChronoVM, boot **one** warmed Chromium microVM, call `checkpoint()`, and **fork 10–32 live browser sandboxes in 16 ms** with 95% shared Merkle RAM.
3. **VLM screenshot token bills explode:** Full-page PNG screenshots on every step burn 1,500–3,000 vision tokens/turn. ChronoVM's native **64×64 Merkle tile diff** sends only changed tiles — cutting VLM input tokens by up to **97.3%**.

---

## Quickstart: Fork 10 Parallel Browser-Use / Playwright Workers

### 1. Grab a Free $5 API Key (5 seconds, No Card)

Sign in with 1-click GitHub OAuth: **[chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_browser_use)**, mint an instant zero-browser `$0.25` agent trial key via `POST https://chronovm.com/edge/v1/agent/trial`, or redeem a Founding Swarm Partner code at **[chronovm.com/partners](https://chronovm.com/partners)**.

```bash
pip install chronovm
export CHRONOVM_API_KEY="cvm_..."
```

### 2. Checkpoint a Warm Chromium VM & Fan Out 10 Parallel Research/Browser Agents

```python
from __future__ import annotations

import concurrent.futures
import os
from chronovm import ChronoVMClient

client = ChronoVMClient(
    base_url="https://chronovm.com",
    api_key=os.environ["CHRONOVM_API_KEY"],
)

URLS: list[str] = [
    "https://news.ycombinator.com",
    "https://github.com/trending",
    "https://arxiv.org/list/cs.AI/recent",
    "https://pypi.org/",
    "https://docs.python.org/3/",
]


def run_browser_worker(ckpt_id: str, url: str) -> tuple[str, str]:
    # Live Merkle CoW fork from warm browser checkpoint (~11.5 ms public, ~2.75 ms host)
    sbx = client.create_sandbox(template=ckpt_id)
    try:
        res = sbx.exec(
            f"python3 -c \"import urllib.request; r=urllib.request.urlopen('{url}', timeout=10); print(r.status, len(r.read()))\""
        )
        return (url, str(res.stdout or "").strip())
    finally:
        client.stop_vm(sbx.vm_id)


# 1. Boot & checkpoint a warm base sandbox once
seed = client.create_sandbox(template="base")
seed.checkpoint("browser-swarm-warm")
client.stop_vm(seed.vm_id)

# 2. Fan out N isolated KVM microVMs in parallel
with concurrent.futures.ThreadPoolExecutor(max_workers=len(URLS)) as pool:
    results = list(pool.map(lambda u: run_browser_worker("browser-swarm-warm", u), URLS))

for url, out in results:
    print(f"{url} -> {out}")
```

---

## Connect Browser-Use / Claude Code / OpenAI Agents via Native MCP

ChronoVM exposes a zero-install Remote Streamable HTTP MCP server (`https://chronovm.com/mcp`) with `16` tools (including zero-signup `mint_agent_trial_key`), `7` prompts, and `39` live resources:

```bash
claude mcp add --transport http chronovm https://chronovm.com/mcp
```

- **Runnable Cookbook #11 (`mypy --strict`, zero-dep `--dry-run` or live):** [examples/browser-use-swarm](https://github.com/apenugon/chronovm/tree/main/examples/browser-use-swarm)

---

## Pricing for Browser & Research Swarms

| Plan | Price | Included Credit | Concurrent MicroVMs | Best For |
|---|---|---|---|---|
| **Free Starter** | `$0/mo` | `$5` credit | `2` VMs (4 vCPU / 8 GiB) | Trying live forks & Playwright scripts |
| **Builder** | `$29/mo` | `$30/mo` credit | `8` VMs · 8-worker swarms | Indie research & scraping swarms |
| **Pro** | `$149/mo` | `$150/mo` credit | `32` VMs · 32-vCPU burst · Blackwell GPU | Production browser fleets & RL/evals |
| **Founding Swarm Partner** | **`$0/mo` (6 mo)** | **`$500` credit** | `32` VMs · Blackwell GPU | Creators, OSS maintainers & swarm builders → [/partners](/partners) |
