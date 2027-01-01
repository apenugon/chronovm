# Cookbook #11: Parallel Browser-Use & Web-Research Agent Swarm

Run isolated headless browser and web-research swarms (**Browser-Use**, **Playwright**, **Stagehand**, or custom extraction loops) on bare-metal AMD Zen 5 KVM microVMs — with **zero cookie/session cross-contamination**, hardware **KVM EPT isolation**, VMM-level **virtio-net SSRF firewall** (blocking `169.254.169.254` and private RFC 1918 ranges), and **hard per-worker LLM spend caps**.

> **Public Third-Party Proof (Microsoft GitHub-Hosted Run `#52901973839`):** [View Live CI Run](https://github.com/apenugon/chronovm/actions/runs/52901973839) — `12.81 ms` median single-sandbox TTI (`5/5 PASS`), `35.81 ms` `10x` burst TTI (`10/10 PASS`), `7.44 ms` Merkle CoW checkpoint + `11.45 ms` live CoW fork, `32-vCPU` SMP in `42.48 ms`, `6/6` conformance PASS.

## Quickstart

### 1. Zero-Dependency Dry Run (No API Key Needed)
```bash
PYTHONPATH=sdk/python python3 examples/browser-use-swarm/swarm_browser_use.py --dry-run
PYTHONPATH=sdk/python python3 examples/browser-use-swarm/swarm_browser_use.py --dry-run --json
```

### 2. Live Parallel Browser/Research Swarm on ChronoVM
```bash
pip install chronovm
export CHRONOVM_API_KEY="cvm_live_..."  # Free $5 credit via https://chronovm.com/studio?tab=billing&mode=register
python3 examples/browser-use-swarm/swarm_browser_use.py --workers 4 --cap-usd 0.25
```

## Full Guide & Partner Credits
- **Browser-Use / Playwright / Stagehand Guide:** [chronovm.com/docs/browser-use](https://chronovm.com/docs/browser-use)
- **Plans:** Free Starter (`$5` credit, no card) · Builder (`$29/mo`, `$30` credit, 8 VMs) · Pro (`$149/mo`, `$150` credit, 32 VMs + Blackwell GPU teleport)
- **Founding Swarm Partners:** Building parallel browser or research swarms? Claim **`$500` free Pro credits** at [chronovm.com/partners](https://chronovm.com/partners).
