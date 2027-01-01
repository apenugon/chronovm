# `agentscope-chronovm`

ChronoVM bare-metal AMD Zen 5 KVM microVM `BackendBase` & workspace lifecycle adapter for [AgentScope](https://github.com/agentscope-ai/agentscope).

## Install

```bash
pip install "git+https://github.com/apenugon/chronovm.git#subdirectory=packages/agentscope-chronovm"
```

## Quickstart

```python
import asyncio
from agentscope_chronovm import ChronoVMWorkspace

async def main() -> None:
    ws = ChronoVMWorkspace(vcpus=2, mem_mib=1024, workdir="/workspace")
    try:
        backend = await ws.initialize()
        await backend.write_file("/workspace/hello.txt", b"hello from ChronoVM")
        res = await backend.exec_shell(["cat", "/workspace/hello.txt"])
        print(res.stdout.decode())
        await ws.close()  # $0.00/hr Merkle freeze
    finally:
        await ws.destroy()

asyncio.run(main())
```

## Free API Keys

- **$5 Free Starter Credit (no card):** https://chronovm.com/studio?tab=billing&mode=register&utm_source=agentscope_chronovm
- **Zero-browser $0.25 Agent Trial Key:** `POST https://chronovm.com/edge/v1/agent/trial`
