# `chronovm` (v0.4.1)

Zero-dependency TypeScript / JavaScript SDK for **[ChronoVM](https://chronovm.com)** — live bare-metal AMD EPYC Zen 5 Linux 6.12 KVM microVMs that branch like Git in `~2 ms`, built for parallel AI agent swarms.

- **#1 ComputeSDK CPU-Burst (`93.98`)** · **#1 Burst TTI-10 (`41.4 ms` / `99.93`)** · **#1 FS-IO `[fsync]` (`96.13`)** · **#1 AWS DAX (`32.08 s`)** *(self-measured on AWS `us-east-1` `m8a.metal-24xl` while PR `#1609` awaits merge)*
- **Official MCP Server:** `claude mcp add --transport http chronovm https://chronovm.com/mcp` ([Official MCP Registry `io.github.apenugon/chronovm`](https://registry.modelcontextprotocol.io/v0/servers?search=chronovm) · [Glama Verified](https://glama.ai/mcp/connectors/io.github.apenugon/chronovm))
- **Free Starter (`$0/mo`):** `$5.00` free starter credit, no credit card, instant API key via GitHub OAuth at [chronovm.com/signup](https://chronovm.com/signup).

## Install

```bash
npm i chronovm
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
- Benchmarks: [https://chronovm.com/docs/benchmarks](https://chronovm.com/docs/benchmarks)
- MCP Docs: [https://chronovm.com/docs/mcp](https://chronovm.com/docs/mcp)
- GitHub & Cookbooks: [https://github.com/apenugon/chronovm](https://github.com/apenugon/chronovm)
