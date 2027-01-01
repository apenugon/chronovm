# `repo2rlenv-chronovm`

Zero-dependency [`huggingface/Repo2RLEnv`](https://github.com/huggingface/Repo2RLEnv) `RemoteWorker` implementation backed by **[ChronoVM](https://chronovm.com)** bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

- **Exact `RemoteWorker` contract:** `create(spec)`, `connect(worker_id)`, `exec(argv, timeout, env)`, binary `upload(local, remote)`, `download(remote, local)`, live Merkle CoW `snapshot()`, and idempotent `terminate()`.
- **Native bare-metal Linux 6.12 KVM:** full Docker-in-KVM (5/5 PASS), sub-15 ms Merkle CoW snapshots (`snapshot_id` reuse), up to 32 vCPU / 64 GiB SMP, and `$0/hr` paused idle.
- **Zero mandatory runtime dependencies:** Python 3.11+ stdlib (`urllib`), `mypy --strict`, secret-redacting `RemoteCommandError`.

## Get a Free $5 Hobby API Key

Claim an instant API key with **$5 free hobby credit** (no credit card required):
👉 **[https://chronovm.com/studio?tab=billing&mode=register&utm_source=repo2rlenv_chronovm](https://chronovm.com/studio?tab=billing&mode=register&utm_source=repo2rlenv_chronovm)**

## Verification

```bash
mypy --strict repo2rlenv_chronovm tests
pytest -q
```
