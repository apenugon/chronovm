# `bernstein-sandbox-chronovm`

Zero-dependency Bernstein `SandboxBackend` plugin backed by **[ChronoVM](https://chronovm.com)** bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

Auto-registers via Python entry points (`bernstein.sandbox_backends` → `chronovm`) so Bernstein discovers it automatically without modifying core code.

- **Capabilities:** `FILE_RW`, `EXEC`, `NETWORK`, `SNAPSHOT` (native live CoW checkpoint + `resume()` fork).
- **Zero third-party dependencies:** Python 3.11+ stdlib (`urllib`), `mypy --strict`, idempotent `shutdown()` / `destroy()`, and structured `removal_evidence`.

## Get a Free $5 Hobby API Key

Claim an instant API key with **$5 free hobby credit** (no credit card required):
👉 **[https://chronovm.com/studio?tab=billing&mode=register&utm_source=bernstein_chronovm](https://chronovm.com/studio?tab=billing&mode=register&utm_source=bernstein_chronovm)**

## Usage

```bash
export CHRONOVM_API_KEY="cvm_..."
```

```python
import asyncio
from bernstein_sandbox_chronovm import ChronoVMSandboxBackend

async def main() -> None:
    backend = ChronoVMSandboxBackend()
    session = await backend.create(manifest=None, options={"vcpus": 4, "memory_mb": 2048})
    try:
        await session.write("hello.txt", b"isolated on bare-metal zen 5")
        res = await session.exec(["cat", "hello.txt"])
        print(res.stdout.decode())
        snap_id = await session.snapshot()
        forked = await backend.resume(snap_id)
        await backend.destroy(forked)
    finally:
        await backend.destroy(session)

asyncio.run(main())
```
