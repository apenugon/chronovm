# `chronovm` TypeScript SDK (v0.4.2)

Zero-dependency TypeScript / JavaScript SDK for **[ChronoVM](https://chronovm.com)** — the fastest Linux microVM cloud for parallel agent swarms (bare-metal AMD EPYC Zen 5 Linux 6.12 KVM microVMs, live Merkle CoW forks, 32-vCPU burst, and `$0/hr` HITL freeze).

- **Verified Microsoft GitHub-Hosted Public Proof ([Run #52823652667](https://github.com/apenugon/chronovm/actions/runs/52823652667)):** **`19.04 ms`** median Single TTI (`5/5`) · **`51.69 ms`** median `10×` Burst (`10/10`, `189.7 ms` wall) · **`16.07 ms`** Live Merkle CoW Fork (`6/6` Conformance & Isolation PASS) · `nproc=32` in `60.53 ms`
- **#1 ComputeSDK CPU-Burst (`93.98`)** · **#1 Burst TTI-10 (`41.4 ms` / `99.93`)** · **#1 FS-IO `[fsync]` (`96.13`)** · **#1 AWS DAX (`32.08 s`)** *(self-measured on AWS `us-east-1` `m8a.metal-24xl` while PR `#1609` awaits merge)*
- **Official MCP Server (`30` live resources):** `claude mcp add --transport http chronovm https://chronovm.com/mcp` ([Official MCP Registry `io.github.apenugon/chronovm`](https://registry.modelcontextprotocol.io/v0/servers?search=chronovm) · [Glama Verified](https://glama.ai/mcp/connectors/io.github.apenugon/chronovm))
- **Free Starter (`$0/mo`):** `$5.00` free starter credit, no credit card, instant API key via [1-click GitHub OAuth](https://chronovm.com/edge/auth/github/start) · **Founding Swarm Partners (Free Pro 6 mo + `$500` credits):** [chronovm.com/partners](https://chronovm.com/partners)

## Zero-Install Quickstart (Node 22+ `fetch()`) or Build Local SDK

No package install is required to call ChronoVM from TypeScript / Node 22+ / Edge workers (see [Trigger.dev & Inngest guide](https://chronovm.com/docs/trigger-dev)), or build the zero-dependency typed SDK + adapters directly from this repo:

```bash
git clone https://github.com/apenugon/chronovm.git
cd chronovm/sdk/typescript && npm run build
```

## Quickstart

```ts
import { ChronoVM } from 'chronovm';

const cvm = new ChronoVM({
  edgeUrl: 'https://chronovm.com',
  token: process.env.CHRONOVM_API_KEY,
});

// 1. Tier 0 ChronoWasm (<0.5 ms, fuel-metered, $0 idle)
const erp = await cvm.edge.wasmRun({ module: 'erp_order_total', args: [25, 1999] });

// 2. Tier 1 Live KVM Sandbox (2 ms fork, live vertical scaling with zero reboot)
const sbx = await cvm.edge.sandbox('dev-box', { template: 'smp-4vcpu', vcpus: 4, memMib: 8192 });
await sbx.exec({ cmd: 'nproc && free -m', idempotencyKey: 'check-1' });
await sbx.scale({ vcpus: 2, memMib: 4096, netMbps: 100, diskIops: 5000 });
await sbx.sleep(); // $0/hr idle Merkle freeze
await sbx.wake();  // ~2 ms wake
await sbx.stop();
```

## Drop-in AI Agent Adapters

```ts
import {
  ChronoVM,
  createVercelAiTools,
  createOpenAiAgentTools,
  createClaudeAgentTools,
} from 'chronovm';

const cvm = new ChronoVM({ edgeUrl: 'https://chronovm.com', token: process.env.CHRONOVM_API_KEY });

// Vercel AI SDK / OpenAI Agents SDK / Anthropic Claude Agent SDK
const vercel = createVercelAiTools(cvm);
const openai = createOpenAiAgentTools(cvm);
const claude = createClaudeAgentTools(cvm);
```

## Links

- Website & Free `$5` Credit: [https://chronovm.com](https://chronovm.com)
- Founding Swarm Partner Program (`$500` free credit): [https://chronovm.com/partners](https://chronovm.com/partners)
- Benchmarks & GitHub-Hosted Proof: [https://chronovm.com/docs/benchmarks](https://chronovm.com/docs/benchmarks)
- MCP Docs (`30` live resources): [https://chronovm.com/docs/mcp](https://chronovm.com/docs/mcp)
- GitHub & Cookbooks: [https://github.com/apenugon/chronovm](https://github.com/apenugon/chronovm)
