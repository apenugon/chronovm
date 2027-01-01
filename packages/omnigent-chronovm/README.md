# `omnigent-chronovm`

Community sandbox provider plugin for [Omnigent](https://github.com/omnigent-ai/omnigent) registering **ChronoVM** bare-metal AMD EPYC Zen 5 Linux 6.12 KVM microVMs via the official `omnigent.sandbox_providers` entry-point group (`omnigent.community.sandbox.chronovm`).

## Install

```bash
pip install git+https://github.com/apenugon/chronovm.git#subdirectory=packages/omnigent-chronovm
```

## Quickstart

1. **Free `$5` Starter API Key (1-click GitHub OAuth, no credit card):**
   https://chronovm.com/studio?tab=billing&mode=register&utm_source=omnigent_chronovm
2. **Or Zero-Browser `$0.25` 24-hour Agent Trial Key:**
   ```bash
   curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
     -H "Content-Type: application/json" \
     -d '{"agent_name":"omnigent"}'
   ```
3. Set `export CHRONOVM_API_KEY="cvm_..."` and select `chronovm` in Omnigent's sandbox provider registry.

## Why ChronoVM for Omnigent

- **~12.5 ms public TTI** & `29.98 ms` 10× concurrent burst on bare-metal AMD EPYC Zen 5 (`us-east-1`, [live GitHub-hosted proof `#53061644862`](https://github.com/apenugon/chronovm/actions/runs/53061644862))
- **7.44 ms Merkle CoW checkpoints · 11.45 ms live RAM+disk forks · `$0.00/hr` sleep/wake**
- **1–32 vCPU / 64 GiB elastic live scaling** with zero reboot
- **MIT zero-dependency Python SDK (`chronovm>=0.4.10`)** + hosted Streamable HTTP MCP (`https://chronovm.com/mcp`)
