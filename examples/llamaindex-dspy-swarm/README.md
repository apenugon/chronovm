# Cookbook #15: LlamaIndex & DSPy Parallel Evaluation & Prompt-Optimization Swarm

Fan out parallel **LlamaIndex** corpus indexing and **DSPy** prompt-optimization branches from a single pre-warmed corpus checkpoint (`7.77 ms` Merkle CoW checkpoint → `12.64 ms` isolated KVM child forks), burst heavy evaluation runs to **32 vCPU / 64 GiB** with zero reboot, 3-way merge winning best-scoring prompts in `~50 ms`, and freeze at `$0/hr` during human review.

> **Public Third-Party Proof (Microsoft GitHub-Hosted Run `#52873932816`):** [View Live CI Run](https://github.com/apenugon/chronovm/actions/runs/52873932816) — `13.44 ms` median Single TTI (`5/5 PASS`), `30.41 ms` `10x` burst (`10/10 PASS`), `7.77 ms` checkpoint + `12.64 ms` live CoW fork, `32-vCPU` SMP in `45.02 ms`, `6/6` conformance PASS.

## Quickstart

### 1. Zero-Dependency Dry Run (No API Key Needed)
```bash
PYTHONPATH=sdk/python python3 examples/llamaindex-dspy-swarm/swarm_llamaindex_dspy.py --dry-run
PYTHONPATH=sdk/python python3 examples/llamaindex-dspy-swarm/swarm_llamaindex_dspy.py --dry-run --json
```

### 2. Live Parallel Eval Swarm on ChronoVM
```bash
pip install chronovm
export CHRONOVM_API_KEY="cvm_live_..."  # Free $5 credit via https://chronovm.com/edge/auth/github/start
python3 examples/llamaindex-dspy-swarm/swarm_llamaindex_dspy.py --workers 4 --cap-usd 0.50
```

## Full Guide & Partner Credits
- **LlamaIndex & DSPy Integration Guide:** [chronovm.com/docs/llamaindex](https://chronovm.com/docs/llamaindex)
- **Founding Swarm Partners:** Running autonomous eval or prompt-optimization swarms? Claim **`$500` free Pro credits** at [chronovm.com/partners](https://chronovm.com/partners).