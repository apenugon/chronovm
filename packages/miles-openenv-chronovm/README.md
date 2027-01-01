# `miles-openenv-chronovm`

Typed, `mypy --strict`, zero-dependency [Radixark Miles](https://github.com/radixark/miles) OpenEnv / Terminal-Bench-2 sandbox provider backed by [ChronoVM](https://chronovm.com) bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

## Why ChronoVM for Miles OpenEnv Rollouts
- **~11 ms repeat episode starts vs ~60 s container rebuilds:** `ensure_task_template()` bakes a task's setup layers once into a live Merkle CoW checkpoint; every subsequent RL episode forks an isolated Linux 6.12 KVM microVM directly from that checkpoint in milliseconds.
- **Miles credential & dead-man's-switch parity:** Reads `CHRONOVM_API_KEY` or `CHRONOVM_API_KEY_FILE`, arms `auto_sleep_secs` per episode, and cleans up builder & episode VMs automatically.

## Quickstart
Get a free `$5` starter API key (no card) at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=github&utm_medium=package&utm_campaign=miles_openenv_chronovm), or mint a zero-browser 24h `$0.25` trial key via `POST https://chronovm.com/edge/v1/agent/trial`.

```bash
pip install "git+https://github.com/apenugon/chronovm.git#subdirectory=packages/miles-openenv-chronovm"
```

```python
from miles_openenv_chronovm import ChronoVMMilesProvider

provider = ChronoVMMilesProvider()
ckpt = provider.ensure_task_template("tb2-demo", ["echo READY > /workspace/tb2.txt"])
sbx, url = provider.create_task_sandbox(ckpt)
with sbx:
    print(sbx.exec("cat /workspace/tb2.txt").stdout.strip())
```
