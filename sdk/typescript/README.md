# `@chronovm/sdk` (v0.4.0)

Zero-dependency TypeScript/JavaScript SDK for **ChronoVM** — live Linux microVMs that branch like Git in `~2 ms` (including `4-vCPU / 8 GiB` SMP), Tier 0 ChronoWasm (`wasmi`) capability isolates (`<0.5 ms`), parallel swarms with 3-way Merkle merge, ChronoGate `$0`-idle HITL freeze, live zero-downtime scaling, and drop-in adapters for **Vercel AI SDK**, **OpenAI Agents SDK**, and **Anthropic Claude Agent SDK**.

## Install

```bash
npm i @chronovm/sdk
```

## Quickstart

```ts
import { ChronoVM } from '@chronovm/sdk';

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
} from '@chronovm/sdk';

const cvm = new ChronoVM({ edgeUrl: 'https://chronovm.com', token: process.env.CHRONOVM_API_KEY });

// Vercel AI SDK
const vercel = createVercelAiTools(cvm);

// OpenAI Agents / Responses API
const openai = createOpenAiAgentTools(cvm);

// Anthropic Claude Agent SDK
const claude = createClaudeAgentTools(cvm);
```

## Build & Live Verification

```bash
npm run build
node test/v04_live.mjs
```
