# `shepherd-sandbox-chronovm`

Typed, `mypy --strict`, zero-dependency [Shepherd](https://github.com/shepherd-agents/shepherd) remote sandbox backend powered by [ChronoVM](https://chronovm.com) bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

## Why ChronoVM for Shepherd
- **Native hypervisor Merkle CoW `checkpoint()` & `revert()`:** Replaces in-guest OverlayFS-on-tmpfs mount scripts with true hypervisor-level RAM + disk checkpoints and millisecond forks — zero privileged `mount` syscalls inside the guest.
- **Drop-in `DaytonaSandbox` / `E2BSandbox` / `ModalSandbox` API:** Async `start()`, `stop(delete=True|False)`, `from_existing()`, `exec()`, `checkpoint()`, `revert()`, trajectory tracking, and `$0/hr` sleep when `stop(delete=False)`.

## Quickstart
Get a free `$5` starter API key (no card) at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=github&utm_medium=package&utm_campaign=shepherd_sandbox_chronovm), or mint a zero-browser 24h `$0.25` trial key via `POST https://chronovm.com/edge/v1/agent/trial`.

```bash
pip install "git+https://github.com/apenugon/chronovm.git#subdirectory=packages/shepherd-sandbox-chronovm"
```

```python
import asyncio
from shepherd_sandbox_chronovm import ChronoVMSandbox

async def main() -> None:
    async with ChronoVMSandbox() as sbx:
        await sbx.exec("echo KEEP_ME > important.txt")
        await sbx.checkpoint("step1")
        await sbx.exec("rm -f important.txt")
        await sbx.revert("step1")  # native Merkle CoW undo!
        res = await sbx.exec("cat important.txt")
        print(res.stdout.strip())  # KEEP_ME

asyncio.run(main())
```
