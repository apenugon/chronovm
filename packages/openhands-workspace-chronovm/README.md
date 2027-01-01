# openhands-workspace-chronovm

Zero-dependency **`BaseWorkspace`-compatible** sandbox adapter for [OpenHands Software Agent SDK](https://github.com/OpenHands/software-agent-sdk) (`OpenHands/software-agent-sdk#7858`) backed by **ChronoVM** bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

## Why ChronoVM for OpenHands

- **Sub-200 ms warm microVM boot** with full hardware KVM isolation and burst up to **32 vCPUs / 64 GiB RAM**
- **`$0/hr` idle `pause()` / `resume()`** via ChronoVM `/sleep` and `/wake`
- **Live Merkle CoW `checkpoint()` + `fork()`** to branch an installed repository across parallel SWE-bench rollouts in milliseconds
- **Zero mandatory runtime dependencies** (Python 3.11+ stdlib only, `mypy --strict` verified)

## Quick Start

Claim a free **$5 Hobby API key** (no credit card) at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=openhands_workspace_chronovm):

```bash
export CHRONOVM_API_KEY="cvm_..."
pip install -e packages/openhands-workspace-chronovm
```

```python
from openhands_workspace_chronovm import ChronoVMWorkspace

with ChronoVMWorkspace(working_dir="/workspace", vcpus=4, mem_mib=4096) as ws:
    res = ws.execute_command("uname -r && nproc")
    print(res.stdout)

    # Branch clean repo state across parallel candidate fixes
    ckpt = ws.checkpoint("repo-ready")
    with ws.fork(ckpt) as branch_a:
        branch_a.execute_command("pytest -q")

    # Preserve RAM/disk at $0/hr while awaiting human review
    ws.pause()
    ws.resume()
```
