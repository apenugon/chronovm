# `minisweagent-chronovm`

Zero-dependency [`SWE-agent/mini-swe-agent`](https://github.com/SWE-agent/mini-swe-agent) `Environment` backed by **[ChronoVM](https://chronovm.com)** bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

Works immediately via `mini-swe-agent`'s dotted `environment_class` loader (no upstream fork required):

```yaml
environment:
  environment_class: minisweagent_chronovm.ChronoVMEnvironment
  image: ubuntu-24.04
  vcpus: 4
  mem_mib: 4096
  cwd: /testbed
```

- **Sub-15 ms live Merkle CoW `checkpoint()` + `template=` fork** for parallel SWE-bench pass@K rollouts.
- **Up to 32 vCPU / 64 GiB SMP** on bare-metal AMD Zen 5 for fast test-suite grading.
- **Zero mandatory runtime dependencies:** Python 3.11+ stdlib (`urllib`), `mypy --strict`, secret-redacting `serialize()` and `get_template_vars()`.

## Get a Free $5 Hobby API Key

Claim an instant API key with **$5 free hobby credit** (no credit card required):
👉 **[https://chronovm.com/studio?tab=billing&mode=register&utm_source=minisweagent_chronovm](https://chronovm.com/studio?tab=billing&mode=register&utm_source=minisweagent_chronovm)**

## Verification

```bash
mypy --strict minisweagent_chronovm tests
pytest -q
```
