# `msswift-sandbox-chronovm`

Zero-dependency bare-metal AMD Zen 5 Linux 6.12 KVM microVM sandbox environment and `ToolPlugin` adapter for [ModelScope `ms-swift`](https://github.com/modelscope/ms-swift) v5 Agentic RL / GRPO multi-turn rollouts (`swift/dev/builder/sandbox.py`).

## Why ChronoVM for `ms-swift` Agentic RL Rollouts
- **Sub-15 ms warm TTI & `~7–11 ms` Merkle CoW episode forks:** checkpoint one prepared repo/environment template once and fork `N` isolated GRPO rollout sessions in milliseconds instead of cold-booting containers per episode.
- **32-vCPU elastic Zen 5 burst:** 1–2 vCPU rollout sessions burst up to 32 physical AMD EPYC 9R45 Zen 5 cores during `pytest`/`cargo test` verification (`93.98` CPU-Burst score).
- **`$0/hr` idle freeze (`sleep()` / `wake()`):** freeze rollout sandboxes at `$0/hr` during policy forward/backward passes or vLLM generation.
- **Zero runtime dependencies:** pure Python 3.10+ stdlib (`urllib.request`, `base64`, `shlex`), PEP 561 typed (`mypy --strict`).

## Quickstart

```bash
pip install "git+https://github.com/apenugon/chronovm.git#subdirectory=packages/msswift-sandbox-chronovm"
```

Get a free `$5` starter API key (no credit card, 1-click GitHub OAuth) at **[chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=msswift_adapter)** (or autonomous agent trial via `POST https://chronovm.com/edge/v1/agent/trial`).

```python
from msswift_sandbox_chronovm import ChronoVMSwiftEnv, ChronoVMSwiftConfig

env = ChronoVMSwiftEnv(ChronoVMSwiftConfig(template="ubuntu:24.04", vcpus=2, memory_mb=512))
base_id = env.create_session()
env.write_file(base_id, "/workspace/task.txt", "hello-grpo\n")
ckpt_id = env.checkpoint(base_id)

# Fork parallel isolated GRPO rollout sessions from the single Merkle CoW checkpoint
rollout_a = env.fork_session(ckpt_id)
rollout_b = env.fork_session(ckpt_id)
res = env.run_command(rollout_a, "cat /workspace/task.txt")
assert res.stdout.strip() == "hello-grpo"

env.close_session(rollout_a)
env.close_session(rollout_b)
env.close_session(base_id)
```
