# Using ChronoVM with Mastra & Vercel AI SDK (TypeScript)

[ChronoVM](https://chronovm.com) is **the fastest Linux microVM cloud for parallel agent swarms** — providing bare-metal AMD Zen 5 **KVM microVM** and **Tier-0 WebAssembly** execution sandboxes for [Mastra](https://mastra.ai/) and [Vercel AI SDK](https://sdk.vercel.ai/) agents with sub-10 ms snapshot fork/restore, 50 ms host-side 3-way Merkle merge, zero-reboot live CPU/RAM scaling up to **32 vCPU / 64 GiB**, hard per-worker spend caps (`HTTP 402`), and `$0/hr` frozen snapshots.

> **Public Verified Proof** — [Microsoft GitHub-hosted Runs #52926065715](https://github.com/apenugon/chronovm/actions/runs/52926065715) & [#52926671722](https://github.com/apenugon/chronovm/actions/runs/52926671722): **`12.47 ms`** median single-sandbox TTI (`5/5 PASS`), **`29.98 ms`** `10×` concurrent burst TTI (`10/10 PASS`), `7.44 ms` Merkle CoW checkpoint + `11.45 ms` live CoW fork, `32-vCPU` SMP burst in `42.59 ms`, `1.23 ms` (`162,601` commits/s) SQLite `fsync`, `7/7` conformance PASS.
>
> **Runnable Zero-Dep Cookbook #19:** [`examples/mastra-workspace-swarm/`](https://github.com/apenugon/chronovm/tree/main/examples/mastra-workspace-swarm) (`node swarm_mastra.mjs --dry-run` or live with `CHRONOVM_API_KEY` — live-verified 3/3 parallel fork & exec).

You can use ChronoVM from TypeScript today in three ways:

1. **Hosted Streamable HTTP MCP (`https://chronovm.com/mcp`)** — zero extra packages, works immediately without an API key for read-only benchmark & pricing tools.
2. **Mastra `WorkspaceSandbox` (`ChronoVMSandbox`)** — drop-in Mastra workspace sandbox adapter shipped in `sdk/typescript`.
3. **Vercel AI SDK Tools (`createVercelAiTools`)** — zero-dependency TypeScript tool bundle for parallel agent swarms.

---

## Option 1: Hosted MCP Server with Mastra (`MCPClient`)

```ts
import { MCPClient } from '@mastra/mcp';
import { Agent } from '@mastra/core/agent';

const apiKey = process.env.CHRONOVM_API_KEY;

const mcp = new MCPClient({
  servers: {
    chronovm: {
      url: new URL('https://chronovm.com/mcp'),
      requestInit: apiKey
        ? { headers: { Authorization: `Bearer ${apiKey}` } }
        : undefined,
    },
  },
});

export const swarmAgent = new Agent({
  name: 'ChronoVM Swarm Engineer',
  instructions:
    'Run Tier-0 WebAssembly checks, estimate swarm ROI, and execute code inside bare-metal ChronoVM KVM microVMs.',
  model: 'anthropic/claude-sonnet-4-5',
  tools: await mcp.getTools(),
});
```

---

## Option 2: Mastra `WorkspaceSandbox` (`ChronoVMSandbox`)

Install the zero-dependency TypeScript SDK (`v0.4.5`):

```bash
npm install https://github.com/apenugon/chronovm/releases/download/v0.4.5/chronovm-0.4.5.tgz
```

Drop `ChronoVMSandbox` directly into Mastra:

```ts
import { ChronoVMSandbox } from 'chronovm/adapters';

const sandbox = new ChronoVMSandbox({
  id: 'mastra-swarm-worker',
  apiKey: process.env.CHRONOVM_API_KEY,
  baseUrl: 'https://chronovm.com',
  template: 'base',
  cpus: 4,
  memMib: 8192,
});

await sandbox.start();
try {
  const result = await sandbox.executeCommand('uname -sr && nproc');
  console.log(result);
} finally {
  await sandbox.stop();
}
```

---

## Option 3: Vercel AI SDK (`createVercelAiTools`)

```ts
import { ChronoVMClient } from './chronovm/sdk/typescript/dist/index.mjs';
import { createVercelAiTools } from './chronovm/sdk/typescript/dist/adapters.mjs';

const client = new ChronoVMClient({
  edgeBaseUrl: 'https://chronovm.com',
  token: process.env.CHRONOVM_API_KEY,
});

const { tools } = createVercelAiTools(client);
// Pass `tools` directly into Vercel AI SDK `generateText({ model, tools, ... })`
```

---

## Why ChronoVM for TypeScript Agent Swarms

- **Sub-10 ms Snapshot Forking (`2.75 ms` 4-vCPU / 8 GiB SMP):** Fork parallel Mastra / Vercel AI SDK workers from one warm `node_modules` state with 95% shared Merkle RAM.
- **50 ms Host-Side 3-Way Merge:** Reconcile parallel TypeScript edits deterministically without Git merge conflicts.
- **Live Zero-Reboot Scaling:** Scale up to `32 vCPU / 64 GiB` (`virtio-balloon` + `MADV_DONTNEED`) for `tsc` / `vitest` / Next.js builds and shrink back instantly.
- **$0.00/hr Idle Freeze:** Freeze sandboxes during LLM waits or human approvals without paying idle compute.

---

## Links & Onboarding

- **Free Starter (`$0/mo`, `$5` credit, no card):** 1-click GitHub OAuth at [chronovm.com/edge/auth/github/start](https://chronovm.com/edge/auth/github/start) or [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register)
- **Builder (`$29/mo`, `$30` credit, 8 VMs):** [chronovm.com/builder](https://chronovm.com/builder)
- **Pro (`$149/mo`, `$150` credit, 32 VMs, up to 32 vCPU / 64 GiB live SMP + Blackwell GPU):** [chronovm.com/pro](https://chronovm.com/pro)
- **Founding Swarm Partners:** [$500 free Pro credits](https://chronovm.com/partners) for builders, researchers, and creators running parallel agent swarms
- **Official MCP Registry:** `io.github.apenugon/chronovm` (`https://chronovm.com/mcp`)
