# Using ChronoVM with OpenHands & SWE-Agent Swarms (2026)


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_openhands) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_openhands) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_openhands) · [Cost Calculator](https://chronovm.com/?view=calculator)

Replace slow, heavy Docker container startups for **OpenHands** (`All-Hands-AI/OpenHands`) and **SWE-Agent** parallel swarms with bare-metal AMD EPYC Zen 5 **Linux 6.12 KVM microVMs** — booting in **12.47 ms**, live-forking pre-warmed repository states in **11.45 ms**, running Docker-in-KVM (`5/5 PASS`), and scaling up to **32 vCPU / 64 GiB** with zero reboot.

> **Verified Public Proof ([GitHub Actions Run #52901973839](https://github.com/apenugon/chronovm/actions/runs/52901973839)):** `12.47 ms` Single TTI (`5/5`) · `29.98 ms` `10×` Concurrent Burst (`10/10`, `145.29 ms` wall) · `7.44 ms` Live Merkle CoW Checkpoint · `11.45 ms` Live CoW Fork (`6/6` Conformance & Isolation PASS) · `nproc=32` in `42.59 ms`.

---

## Option 1: Zero-Install Remote MCP Server for OpenHands

OpenHands supports Remote Streamable HTTP MCP servers directly in `config.toml`. Add ChronoVM (`16` annotated tools incl. `mint_agent_trial_key`, `7` prompts, `39` live `chronovm://` resources) in 3 lines:

```toml
[mcp]
shttp_servers = [
  { url = "https://chronovm.com/mcp", api_key = "${CHRONOVM_API_KEY}" }
]
```

Grab a free `$5` starter key in 5 seconds via 1-click GitHub OAuth: **[chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_openhands)**, mint an instant zero-browser `$0.25` trial key via `POST https://chronovm.com/edge/v1/agent/trial`, or apply for Free Pro + `$500` credits at **[chronovm.com/partners](https://chronovm.com/partners)**.

---

## Option 2: Best-of-N OpenHands / SWE-Agent Rollout Harness (`pip install chronovm`)

Instead of cold-starting 16 separate 4 GB Docker images per repository task, hydrate the repo **once**, call `checkpoint_sandbox()`, and **live-fork 16 isolated Linux 6.12 KVM microVMs in ~16 ms each**:

```python
from __future__ import annotations

import concurrent.futures
import os
from chronovm import ChronoVMClient

client = ChronoVMClient(
    base_url="https://chronovm.com",
    api_key=os.environ["CHRONOVM_API_KEY"],
)


def evaluate_candidate(ckpt_id: str, idx: int, patch_cmd: str) -> tuple[int, int, str]:
    sbx = client.create_sandbox(template=ckpt_id)
    try:
        res = sbx.exec(patch_cmd)
        return (idx, int(res.exit_code), str(res.stdout or "").strip())
    finally:
        client.stop_vm(sbx.vm_id)


# 1. Warm repo & dependencies once, then checkpoint live RAM+disk
seed = client.create_sandbox(template="base")
seed.exec("mkdir -p /workspace/repo && echo 'ok' > /workspace/repo/status.txt")
seed.checkpoint("openhands-repo-warm")
client.stop_vm(seed.vm_id)

# 2. Fan out N isolated Best-of-N workers in parallel
cmds: list[str] = [f"cat /workspace/repo/status.txt && echo candidate-{i}" for i in range(4)]
with concurrent.futures.ThreadPoolExecutor(max_workers=len(cmds)) as pool:
    futs = [pool.submit(evaluate_candidate, "openhands-repo-warm", i, c) for i, c in enumerate(cmds)]
    for idx, code, out in (f.result() for f in futs):
        print(f"Candidate {idx}: exit={code} out={out!r}")
```

---

## Why OpenHands & SWE-Agent Swarms Move Off Local Docker

* **Hardware Kernel Isolation:** Every rollout gets a dedicated Linux `6.12.20` KVM kernel + `Seccomp:2` jailer + SSRF/egress firewall + Split-TCB secret proxy (0 raw credentials inside the VM).
* **32-vCPU Elastic Burst:** Compiling Rust/C++ or running `pytest -n 32` bursts dynamically across 96 bare-metal AMD Zen 5 cores (`nproc=32` in `60.5 ms`).
* **Native 3-Way Merkle Merge:** Merge winning parallel worker branches in `50 ms` (`9 µs` host diff).
* **Idle Cost = `$0.00/hr`:** Auto-sleep while waiting on LLM tokens; wake in `7.1 ms`.

---

## Pricing

* **Free Starter (`$0/mo`):** `$5` credit · No card · 2 concurrent 4-vCPU KVM VMs → [Start Free with GitHub](/studio?tab=billing&mode=register)
* **Builder (`$29/mo`):** `$30/mo` credit · 8 concurrent VMs · 8-worker swarms → [/builder](/builder)
* **Pro (`$149/mo`):** `$150/mo` credit · 32 concurrent VMs · 32-vCPU burst · Blackwell GPU → [/pro](/pro)
* **Founding Swarm Partner:** Free Pro (6 mo) + `$500` credits → [/partners](/partners)

- **Runnable Cookbook #14 (`mypy --strict`, zero-dep `--dry-run` or live):** [examples/openhands-swe-swarm](https://github.com/apenugon/chronovm/tree/main/examples/openhands-swe-swarm)
