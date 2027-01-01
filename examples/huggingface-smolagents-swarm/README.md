# Cookbook #12: HuggingFace `smolagents` Parallel `CodeAgent` Swarm

Run HuggingFace `smolagents` (`CodeAgent`) data analysis, tool-use, and evaluation swarms inside hardware-isolated **Linux 6.12 KVM microVMs** on bare-metal AMD Zen 5 — replacing unsafe local Python `exec()` with **`7.44 ms` warm dataset checkpoints**, **`11.45 ms` live Merkle CoW forks**, zero-reboot scaling up to **32 vCPU / 64 GiB**, and per-agent LLM spend caps (`cvm_wrk_*`).

> **Public Third-Party Proof (Microsoft GitHub-Hosted Run `#52901973839`):** [View Live CI Run](https://github.com/apenugon/chronovm/actions/runs/52901973839) — `12.81 ms` median Single TTI (`5/5 PASS`), `35.81 ms` `10x` burst (`10/10 PASS`), `7.44 ms` checkpoint + `11.45 ms` live CoW fork, `32-vCPU` SMP in `42.48 ms`, `6/6` conformance PASS.

## Quickstart

### 1. Zero-Dependency Dry Run (No API Key Needed)
```bash
PYTHONPATH=sdk/python python3 examples/huggingface-smolagents-swarm/swarm_smolagents.py --dry-run
PYTHONPATH=sdk/python python3 examples/huggingface-smolagents-swarm/swarm_smolagents.py --dry-run --json
```

### 2. Live Parallel `smolagents` Swarm on ChronoVM
```bash
pip install chronovm
export CHRONOVM_API_KEY="cvm_live_..."  # Free $5 credit via https://chronovm.com/studio?tab=billing&mode=register
python3 examples/huggingface-smolagents-swarm/swarm_smolagents.py --workers 4 --cap-usd 0.40
```

## Full Guide & Partner Credits
- **HuggingFace `smolagents` Guide:** [chronovm.com/docs/smolagents](https://chronovm.com/docs/smolagents)
- **Founding Swarm Partners:** Building parallel eval or research swarms? Claim **`$500` free Pro credits** at [chronovm.com/partners](https://chronovm.com/partners).
