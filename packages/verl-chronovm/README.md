# `verl-chronovm`

Zero-dependency [`verl-project/verl`](https://github.com/verl-project/verl) `BaseTool` sandbox executor backed by **[ChronoVM](https://chronovm.com)** bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

- **Drop-in `verl` `BaseTool` lifecycle:** `get_openai_tool_schema`, `create(instance_id, template=...)`, `execute(instance_id, parameters)`, `calc_reward(instance_id)`, `release(instance_id)` plus live Merkle CoW `checkpoint()` for branching `K` parallel GRPO/RLVR rollouts from a shared repo state without self-hosting SandboxFusion.
- **Zero mandatory runtime dependencies:** Python 3.11+ stdlib (`urllib`), `mypy --strict`, up to 32 vCPU / 64 GiB SMP, `$0/hr` paused idle.

## Get a Free $5 Hobby API Key

Claim an instant API key with **$5 free hobby credit** (no credit card required):
👉 **[https://chronovm.com/studio?tab=billing&mode=register&utm_source=verl_chronovm](https://chronovm.com/studio?tab=billing&mode=register&utm_source=verl_chronovm)**

## Verification

```bash
mypy --strict verl_chronovm tests
pytest -q
```
