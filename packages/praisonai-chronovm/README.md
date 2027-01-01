# `praisonai-chronovm`

Typed, `mypy --strict` [PraisonAI](https://github.com/MervinPraison/PraisonAI) `ComputeProviderProtocol` backend powered by [ChronoVM](https://chronovm.com) bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

## Features
- Implements PraisonAI's async `ComputeProviderProtocol` (`provider_name`, `is_available`, `provision`, `execute`, `get_status`, `shutdown`)
- Live Merkle CoW `capture()` / `has_capture()` checkpointing for millisecond forks
- `$0.00/hr` idle `sleep()` and status-aware `wake()`

## Quickstart
Get a free `$5` starter API key (no card) at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=github&utm_medium=package&utm_campaign=praisonai_chronovm), or mint a zero-browser 24h `$0.25` trial key via `POST https://chronovm.com/edge/v1/agent/trial`.

```bash
pip install "git+https://github.com/apenugon/chronovm.git#subdirectory=packages/praisonai-chronovm"
```

```python
import asyncio
from praisonai_chronovm import ChronoVMComputeProvider, ComputeConfig

async def main() -> None:
    provider = ChronoVMComputeProvider()
    info = await provider.provision(ComputeConfig(cpu=2, memory_mb=2048))
    res = await provider.execute(info.instance_id, "echo hello && nproc")
    print(res["stdout"].strip())
    await provider.sleep(info.instance_id)   # $0/hr Merkle checkpoint
    await provider.wake(info.instance_id)    # millisecond wake
    await provider.shutdown(info.instance_id)

asyncio.run(main())
```
