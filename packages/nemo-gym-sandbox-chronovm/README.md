# `nemo-gym-sandbox-chronovm`

Zero-dependency NVIDIA NeMo Gym `SandboxProvider` implementation backed by **[ChronoVM](https://chronovm.com)** bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

Implements `SandboxProvider`, `SupportsSandboxPauseResume`, and `SupportsSandboxSnapshot` (`nemo_gym.sandbox.providers.base`) for high-throughput RLVR / SWE-bench / GRPO episode rollouts:
- **Sub-15 ms live Merkle CoW `snapshot()` + `create_from_snapshot()`** for branching `K` isolated rollouts from a single pre-baked repo state.
- **Up to 32 vCPU / 64 GiB SMP** on bare-metal AMD Zen 5 for fast `pytest` / compiler grading.
- **`$0/hr` paused idle** via `pause()` / `resume()` while awaiting policy inference.

## Get a Free $5 Hobby API Key

Claim an instant API key with **$5 free hobby credit** (no credit card required):
👉 **[https://chronovm.com/studio?tab=billing&mode=register&utm_source=nemo_gym_chronovm](https://chronovm.com/studio?tab=billing&mode=register&utm_source=nemo_gym_chronovm)**

## Verification

```bash
mypy --strict nemo_gym_sandbox_chronovm tests
pytest -q
```
