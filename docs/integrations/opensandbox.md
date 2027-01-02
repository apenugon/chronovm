# OpenSandbox (`opensandbox-group/OpenSandbox`) + ChronoVM Bare-Metal KVM MicroVMs


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_opensandbox) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_opensandbox) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_opensandbox) · [Cost Calculator](https://chronovm.com/?view=calculator)

Pair **[OpenSandbox (`opensandbox-group/OpenSandbox`, AAIF Project)](https://github.com/opensandbox-group/OpenSandbox)** with **ChronoVM** bare-metal AMD Zen 5 Linux 6.12 KVM microVMs for hardware-isolated execution, sub-10ms live Merkle CoW RAM+disk snapshots & forks, zero-ext4 ChronoFS OCI image boots, and `$0/hr` idle sleep/wake — without managing local Docker or Kubernetes/Kata clusters.

## Lifecycle Mapping (`SandboxService` → ChronoVM Edge REST)

| OpenSandbox `SandboxService` Operation | ChronoVM Edge REST Endpoint | Latency / Notes |
|---|---|---|
| `create_sandbox` | `POST /edge/v1/sandboxes` | `~75–95 ms` HTTPS RTT (`~2–12 ms` daemon fork; `<1 ms` pre-warmed `desktop-agent`), supports `oci_image`, `vcpus` (1–32), `memory_mb` |
| `exec` / command run | `POST /edge/v1/sandboxes/{id}/exec` | Bare-metal Zen 5 Linux 6.12 execution, `timeout_secs` up to 600s |
| `pause_sandbox` / `resume_sandbox` | `POST /edge/v1/sandboxes/{id}/sleep` & `/wake` | `$0/hr` idle billing & `0.0%` idle host CPU |
| `snapshot` / `restore` (OSEP-0015) | `POST /edge/v1/sandboxes/{id}/checkpoint` → `POST /edge/v1/sandboxes` (`template: ckpt_id`) | Live Merkle CoW full-RAM + disk checkpoint (`~7–32 ms`) and fork (`~11–37 ms`) |
| `delete_sandbox` | `DELETE /edge/v1/sandboxes/{id}` | Immediate resource reclamation |

## Quick Start (Dedicated `opensandbox-chronovm` PyPI Package or `chronovm` SDK)

```bash
pip install opensandbox-chronovm   # Dedicated AAIF OpenSandbox SandboxService adapter (zero deps, mypy --strict)
# or: pip install chronovm
```

```python
import os
from chronovm import ChronoVM

client = ChronoVM(api_key=os.environ["CHRONOVM_API_KEY"])
sbx = client.create_sandbox(template="coding-agent", vcpus=4, mem_mib=4096)
print(sbx.exec("uname -sr && nproc").stdout)

ckpt = sbx.checkpoint()
branch = client.create_sandbox(template=ckpt.checkpoint_id)
branch.delete()
sbx.delete()
```

## Links

- **PyPI Package (`opensandbox-chronovm` v0.1.0):** [pypi.org/project/opensandbox-chronovm](https://pypi.org/project/opensandbox-chronovm/)
- **Upstream RFC:** [opensandbox-group/OpenSandbox#4482](https://github.com/opensandbox-group/OpenSandbox/issues/4482)
- **Free Starter ($5 credit, no card):** [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=opensandbox)
- **OpenAPI 3.1 Spec (`81` paths):** [chronovm.com/openapi.json](https://chronovm.com/openapi.json)
- **Open-Source SDKs & Adapters (Apache-2.0):** [github.com/apenugon/chronovm](https://github.com/apenugon/chronovm)
