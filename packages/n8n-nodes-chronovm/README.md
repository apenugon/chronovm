# `n8n-nodes-chronovm`

Community **[n8n](https://n8n.io)** node (`usableAsTool: true` for n8n AI Agent workflows!) for **[ChronoVM](https://chronovm.com)** — hardware-isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVM sandboxes.

## Install in n8n

In n8n, open **Settings → Community Nodes → Install** and enter:

```
n8n-nodes-chronovm
```

Or install via npm in self-hosted n8n:

```bash
npm install n8n-nodes-chronovm
```

## Operations Included

- **Create Sandbox** (`POST /edge/v1/sandboxes`) — boot an isolated Linux 6.12 KVM microVM (`12.47 ms` median public TTI)
- **Execute Command** (`POST /edge/v1/sandboxes/{vm_id}/exec`) — run shell/Python/Node/Playwright commands inside the microVM
- **Scale Sandbox** (`POST /edge/v1/sandboxes/{vm_id}/scale`) — live zero-reboot scaling up to `32 vCPU / 64 GiB`
- **Sleep / Wake Sandbox** (`$0.00/hr` idle freeze across n8n `Wait` or HITL approval steps!)
- **Delete Sandbox** (`DELETE /edge/v1/sandboxes/{vm_id}`)
- **Mint Agent Trial Key (No Auth)** — instant 24h `$0.25` trial key with zero browser flow
- **Run Live Playground (No Auth)** — zero-signup bare-metal Zen 5 demo with signed SHA-256 receipt

## Credentials

Mint a free **`$5.00` starter API key** (no credit card) via [1-click GitHub OAuth](https://chronovm.com/studio?tab=billing&mode=register&utm_source=n8n_node), or use **Mint Agent Trial Key** directly inside n8n.

## Links

- n8n & Dify Workflow Guide: https://chronovm.com/docs/n8n
- Reproducible Benchmarks: https://chronovm.com/docs/benchmarks
- Remote HTTP MCP (`https://chronovm.com/mcp`) · `npx -y chronovm-mcp`
- Source: https://github.com/apenugon/chronovm/tree/main/packages/n8n-nodes-chronovm
