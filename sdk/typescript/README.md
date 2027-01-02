# `chronovm` TypeScript SDK (`v0.4.11`)

[![npm](https://img.shields.io/npm/v/chronovm?color=34d399)](https://www.npmjs.com/package/chronovm)
[![Free $5 Starter Key](https://img.shields.io/badge/Free_%245_API_Key-GitHub_OAuth-34d399)](https://chronovm.com/studio?tab=billing&mode=register&utm_source=npm_chronovm)

Zero-dependency TypeScript / JavaScript SDK for **[ChronoVM](https://chronovm.com)** — the fastest Linux microVM cloud for parallel agent swarms (bare-metal AMD EPYC Zen 5 Linux 6.12 KVM microVMs, live Merkle CoW forks, 32-vCPU burst, Spot-durable checkpoints, and `$0/hr` HITL freeze).

- **Verified Microsoft GitHub-Hosted Public Proof ([Run #53283483023 (`2027-01-02`)](https://github.com/apenugon/chronovm/actions/runs/53283483023) · [Run #52926065715](https://github.com/apenugon/chronovm/actions/runs/52926065715)):** **`12.47 ms`** median Single TTI (`5/5`) · **`29.98 ms`** median `10×` Burst (`10/10`, `142.1 ms` wall) · **`7.44 ms`** Checkpoint / **`11.45 ms`** Live Merkle CoW Fork (`7/7` Conformance PASS) · `nproc=32` in `42.59 ms`
- **#1 ComputeSDK CPU-Burst (`93.98`)** · **#1 Burst TTI-10 (`41.4 ms` / `99.93`)** · **#1 FS-IO `[fsync]` (`96.13`)** · **#1 AWS DAX (`32.08 s`)** *(self-measured on AWS `us-east-1` `m8a.metal-24xl` while PR `#1609` awaits merge)*
- **Official MCP Server (`v0.4.22` · `17` tools · `7` prompts · `39` live resources):** `claude mcp add --transport http chronovm https://chronovm.com/mcp` or `npx -y chronovm-mcp` ([Official MCP Registry `io.github.apenugon/chronovm@0.4.22`](https://registry.modelcontextprotocol.io/v0/servers?search=chronovm) · [Glama Verified](https://glama.ai/mcp/connectors/io.github.apenugon/chronovm))
- **Zero-Browser Autonomous Agent Trial:** `POST https://chronovm.com/edge/v1/agent/trial` (or MCP tool `mint_agent_trial_key`) immediately mints a 24h `cvm_trk_*` key with **`$0.25` credit** (`~30+` sandbox runs, no browser click required).
- **Free Starter (`$0/mo`):** `$5.00` free starter credit, no credit card, **unlimited team seats (billed per org)** & **hard per-worker HTTP 402 spend caps**, instant API key via [1-click GitHub OAuth](https://chronovm.com/edge/auth/github/start?utm_source=npm_chronovm) · [Interactive Cost Calculator](https://chronovm.com/?view=calculator) · **Founding Swarm Partners (Free Pro 6 mo + `$500` credits):** [chronovm.com/partners](https://chronovm.com/partners?utm_source=npm_chronovm)

## Install

Zero transitive dependencies. Works in Node 22+, Bun, Deno, Trigger.dev, Inngest, Mastra, `@ai-hero/sandcastle` (`npm install sandcastle-chronovm`), and Vercel AI SDK:

```bash
npm install chronovm
```

## Quickstart

```ts
import { ChronoVMClient } from 'chronovm';

const cvm = new ChronoVMClient({
  edgeBaseUrl: 'https://chronovm.com',
  apiKey: process.env.CHRONOVM_API_KEY,
});

// 1. Live Linux 6.12 KVM microVM (2 ms fork, live vertical scaling with zero reboot)
const sbx = await cvm.edge.sandbox('dev-box', { template: 'smp-4vcpu', vcpus: 4, memMib: 8192 });
await sbx.exec({ cmd: 'nproc && free -m', idempotencyKey: 'check-1' });
await sbx.scale({ vcpus: 2, memMib: 4096, netMbps: 100, diskIops: 5000 });
await sbx.sleep(); // $0/hr idle Merkle freeze
await sbx.wake();  // ~2 ms wake
```

## Drop-in AI Agent Adapters

```ts
import { ChronoVMClient } from 'chronovm';
import {
  createVercelAiTools,
  createOpenAiAgentTools,
  createClaudeAgentTools,
  ChronoVMSandbox, // Mastra WorkspaceSandbox
} from 'chronovm/adapters';

const cvm = new ChronoVMClient({
  edgeBaseUrl: 'https://chronovm.com',
  apiKey: process.env.CHRONOVM_API_KEY,
});

const { tools } = createVercelAiTools(cvm);
const sandbox = new ChronoVMSandbox({ id: 'swarm-worker', template: 'base' });
```

Using **`@ai-hero/sandcastle`**? Install our dedicated community provider: `npm install sandcastle-chronovm`.

## Links

- Website & Free `$5` Credit: [https://chronovm.com](https://chronovm.com?utm_source=npm_chronovm) · [Cost Calculator](https://chronovm.com/?view=calculator)
- Founding Swarm Partner Program (`$500` free credit): [https://chronovm.com/partners](https://chronovm.com/partners?utm_source=npm_chronovm)
- Benchmarks & GitHub-Hosted Proof: [https://chronovm.com/docs/benchmarks](https://chronovm.com/docs/benchmarks)
- MCP Docs (`v0.4.22` · `17` tools · `7` prompts · `39` resources): [https://chronovm.com/docs/mcp](https://chronovm.com/docs/mcp)
- Also available: [Python SDK (`pip install chronovm`)](../python) · [Official Rust Edition 2024 SDK (`sdk/rust`)](../rust)
- GitHub & Cookbooks: [https://github.com/apenugon/chronovm](https://github.com/apenugon/chronovm)
