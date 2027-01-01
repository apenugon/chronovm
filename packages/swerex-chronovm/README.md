# `swerex-chronovm`

Zero-dependency [`SWE-agent/SWE-ReX`](https://github.com/SWE-agent/SWE-ReX) `Deployment` & `Runtime` implementation backed by **[ChronoVM](https://chronovm.com)** bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

- **Exact `SWE-ReX` contract:** `ChronoVMDeployment` (`start`, `stop`, `is_alive`, `runtime`, `checkpoint`) + `ChronoVMRuntime` (`is_alive`, `create_session`, `run_in_session`, `close_session`, `execute`, `read_file`, `write_file`, `upload`, `close`).
- **No `pipx` / daemon bootstrap wait:** direct HTTP control plane (`~85–165 ms` sandbox boot, sub-15 ms live Merkle CoW `checkpoint()` + `template=` fork, up to 32 vCPU / 64 GiB SMP).
- **Zero mandatory runtime dependencies:** Python 3.11+ stdlib (`urllib`), `mypy --strict`.

## Get a Free $5 Hobby API Key

Claim an instant API key with **$5 free hobby credit** (no credit card required):
👉 **[https://chronovm.com/studio?tab=billing&mode=register&utm_source=swerex_chronovm](https://chronovm.com/studio?tab=billing&mode=register&utm_source=swerex_chronovm)**

## Verification

```bash
mypy --strict swerex_chronovm tests
pytest -q
```
