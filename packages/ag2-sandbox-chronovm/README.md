# ag2-sandbox-chronovm

Zero-dependency **`SandboxBase`-compatible** backend for [AG2 (AutoGen)](https://github.com/ag2ai/ag2) (`ag2.tools.sandbox.base`) powered by **ChronoVM** bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

## Why ChronoVM for AG2

- **Sub-100 ms warm KVM microVM boot** with burst up to **32 vCPUs / 64 GiB RAM**
- **Full `CommandSandbox` + `FileSandbox` parity:** `exec(argv, env=..., timeout=...)` (with per-call `env` injection & `exit_code=124` on timeout), atomic `put_file`, `get_file`, `remove_file` confined to `workdir`
- **Live Merkle CoW `checkpoint()` + `fork()`** for parallel multi-agent branches and **`$0/hr` `pause()` / `resume()`**
- **Zero mandatory runtime dependencies** (Python 3.11+ stdlib only, `mypy --strict` verified)

## Quick Start

Claim a free **$5 Hobby API key** (no credit card) at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=ag2_sandbox_chronovm):

```bash
export CHRONOVM_API_KEY="cvm_..."
pip install -e packages/ag2-sandbox-chronovm
```

```python
import asyncio
from pathlib import PurePosixPath
from ag2_sandbox_chronovm import ChronoVMSandbox

async def main() -> None:
    async with ChronoVMSandbox(vcpus=4, mem_mib=4096) as sbx:
        await sbx.put_file(PurePosixPath("hello.py"), b"import os; print(os.environ['GREETING'])\n")
        res = await sbx.exec(["python3", "hello.py"], env={"GREETING": "hello-ag2"})
        print(res.output)

asyncio.run(main())
```
