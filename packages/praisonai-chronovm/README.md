# `praisonai-chronovm`

Typed, `mypy --strict` third-party community [PraisonAI](https://github.com/MervinPraison/PraisonAI) `ComputeProviderProtocol` backend (`praisonai.compute` entry point) powered by [ChronoVM](https://chronovm.com) bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

> **Third-Party Community Plugin Disclaimer:** `praisonai-chronovm` is an independent, unaudited third-party integration maintained by the ChronoVM team, not an official PraisonAI package. Review the source before deploying in production.

## Features
- Registers under the `praisonai.compute` entry point (`chronovm = "praisonai_chronovm:ChronoVMComputeProvider"`)
- Implements PraisonAI's async `ComputeProviderProtocol` (`provider_name`, `is_available`, `provision`, `execute`, `get_status`, `shutdown`)
- Live Merkle CoW `capture()` / `has_capture()` checkpointing for millisecond forks
- `$0.00/hr` idle `sleep()` and status-aware `wake()`
- Zero runtime dependencies (Python `>=3.11` stdlib only, `mypy --strict` verified)

## Install

```bash
pip install praisonai-chronovm
```

## Configuration & Disclosures

- **Authentication (`CHRONOVM_API_KEY`):** Required. Get a free `$5` starter API key (no card) at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=github&utm_medium=package&utm_campaign=praisonai_chronovm), or mint a zero-browser 24h `$0.25` trial key via `POST https://chronovm.com/edge/v1/agent/trial`. Optional override: `CHRONOVM_BASE_URL` (default `https://chronovm.com`).
- **Networking Default:** Provisioned microVMs have **unrestricted outbound internet egress by default** (ChronoVM's `virtio-net` egress firewall blocks SSRF/RFC1918 metadata targets and SMTP/mining ports `25, 465, 587, 3333, 4444, 14444`, but arbitrary public HTTPS egress is open).
- **Honored vs. Ignored `ComputeConfig` Fields:**
  - *Honored:* `image` (checkpoint ref or OCI image), `cpu` (`1–32` vCPUs), `memory_mb` (`256–16384` MiB), `env`, `auto_shutdown`, `idle_timeout_s` (`10–86400` s).
  - *Ignored:* `gpu`, `packages`, `networking`, and extended PraisonAI `ComputeConfig` fields such as `setup`, `working_dir`, and `mount_paths` are not enforced by this adapter (pass setup steps via `execute()`).

## Quickstart

```python
import asyncio
from praisonai_chronovm import ChronoVMComputeProvider, ComputeConfig

async def main() -> None:
    provider = ChronoVMComputeProvider()  # reads CHRONOVM_API_KEY
    info = await provider.provision(ComputeConfig(cpu=2, memory_mb=2048))
    res = await provider.execute(info.instance_id, "echo hello && nproc")
    print(res["stdout"].strip())
    await provider.sleep(info.instance_id)   # $0/hr Merkle checkpoint
    await provider.wake(info.instance_id)    # millisecond wake
    await provider.shutdown(info.instance_id)

asyncio.run(main())
```
