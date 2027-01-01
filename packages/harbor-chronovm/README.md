# `harbor-chronovm`

Zero-dependency [`harbor-framework/harbor`](https://github.com/harbor-framework/harbor) (Terminal-Bench) `BaseEnvironment` implementation backed by **[ChronoVM](https://chronovm.com)** bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

- **Exact Harbor `BaseEnvironment` surface:** `type() == "chronovm"`, `start(force_build)`, `stop(delete)` (`delete=False` → `$0/hr` `/sleep`), `exec(command, cwd, env, timeout_sec)`, `upload_file`/`download_file`, `upload_dir`/`download_dir` (`tar.gz`), `is_dir`/`is_file`, plus live Merkle CoW `checkpoint()`.
- **Zero mandatory runtime dependencies:** Python 3.11+ stdlib (`urllib`), `mypy --strict`, up to 32 vCPU / 64 GiB SMP, ~12.5 ms public TTI.

## Get a Free $5 Hobby API Key

Claim an instant API key with **$5 free hobby credit** (no credit card required):
👉 **[https://chronovm.com/studio?tab=billing&mode=register&utm_source=harbor_chronovm](https://chronovm.com/studio?tab=billing&mode=register&utm_source=harbor_chronovm)**

## Verification

```bash
mypy --strict harbor_chronovm tests
pytest -q
```
