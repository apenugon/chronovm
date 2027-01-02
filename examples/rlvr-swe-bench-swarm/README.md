# ChronoVM RLVR / GRPO & SWE-bench Best-of-N Rollout Swarm


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=cookbook_rlvr_swe_bench) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=cookbook_rlvr_swe_bench) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=cookbook_rlvr_swe_bench) · [Cost Calculator](https://chronovm.com/?view=calculator)

Runnable `mypy --strict` cookbook showing how AI labs and coding-agent teams fan out Best-of-N candidate patch rollouts in **2.75 ms live 4-vCPU / 8 GiB SMP forks** (95% shared Merkle RAM, 97.9 GB/s STREAM Triad), emit verifiable DPO preference pairs with SHA-256 receipts, shrink live RAM with `virtio-balloon` (`MADV_DONTNEED`), and freeze at `$0.00/hr` between policy updates.

## Run Zero-Signup Dry Run

```bash
PYTHONPATH=sdk/python python3 examples/rlvr-swe-bench-swarm/rlvr_rollout.py --dry-run
PYTHONPATH=sdk/python python3 examples/rlvr-swe-bench-swarm/rlvr_rollout.py --dry-run --json
```

## Run Live on ChronoVM Pro (`$149/mo` w/ `$150` Included Credit)

```bash
export CHRONOVM_API_KEY="cvm_live_..."
PYTHONPATH=sdk/python python3 examples/rlvr-swe-bench-swarm/rlvr_rollout.py --candidates 8
```

- Full architecture guide: [chronovm.com/docs/rl-eval-swarms](https://chronovm.com/docs/rl-eval-swarms)
- Interactive Swarm Cost Calculator: [chronovm.com/?view=calculator](https://chronovm.com/?view=calculator)
- Start Pro (`$149/mo` w/ `$150` credit): [chronovm.com/studio?tab=billing&mode=register&plan=pro](https://chronovm.com/studio?tab=billing&mode=register&plan=pro)
