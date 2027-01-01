# Cookbook #16: Parallel Deep-Research & Evidence Synthesis Swarm

Run **4+ specialist research agents in parallel** inside hardware-isolated **Linux 6.12 KVM microVMs** on bare-metal AMD Zen 5 — each scraping, parsing PDFs/HTML, writing durable local SQLite evidence tables (`136,986` `fsync` commits/s), and merging structured JSON briefings in `~50 ms` with zero cross-worker contamination and **`$0.00/hr` idle cost** during LLM synthesis.

> **Public Third-Party Proof (Microsoft GitHub-Hosted Run [`#52901973839`](https://github.com/apenugon/chronovm/actions/runs/52901973839)):** `12.81 ms` median (`9.76 ms` min!) Single TTI (`5/5 PASS`) · `35.81 ms` `10×` burst (`10/10 PASS`, `144.5 ms` wall) · `7.44 ms` checkpoint + `11.45 ms` live CoW fork (`7/7` Conformance PASS) · `32-vCPU` SMP in `42.48 ms`.

## Quickstart

```bash
# 1. Zero-signup dry run (no API key needed)
PYTHONPATH=sdk/python python3 examples/deep-research-swarm/swarm_deep_research.py --dry-run

# 2. Live cloud swarm (mint free $5 API key in 1 click: https://chronovm.com/studio?tab=billing&mode=register)
pip install chronovm==0.4.7
export CHRONOVM_API_KEY="cvm_..."
python3 examples/deep-research-swarm/swarm_deep_research.py --topic "parallel AI agent sandboxes"
```

## Why Bare-Metal MicroVMs Beat Serverless Containers for Deep-Research Swarms
- **Hardware Isolation Per Research Track:** Untrusted web pages, PDFs, and downloaded scripts execute inside dedicated Linux 6.12 KVM kernels with a host virtio-net SSRF firewall blocking `169.254.169.254` and RFC 1918 networks.
- **Co-Located Browser + Python + SQLite:** Run Playwright/Chromium, Pandas/DuckDB, and durable SQLite (`1.46 ms` for 200 `fsync` commits) inside the same `$0.015/hr` microVM (`6–8×` cheaper than browser-only clouds — see [vs Browserbase & Steel.dev](https://chronovm.com/compare/browserbase)).
- **Sub-15 ms Live CoW Fan-Out & `$0/hr` Synthesis Pause:** Fork a warm corpus/auth checkpoint in `11.45 ms`, freeze all workers at `$0/hr` while your orchestrator LLM synthesizes the final report, and pay only for active CPU milliseconds.
