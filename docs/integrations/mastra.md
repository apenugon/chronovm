# Using ChronoVM with Mastra & Vercel AI SDK (TypeScript)


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_mastra) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_mastra) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_mastra) · [Cost Calculator](https://chronovm.com/?view=calculator)

[ChronoVM](https://chronovm.com) is **the fastest Linux microVM cloud for parallel agent swarms** — providing bare-metal AMD Zen 5 **KVM microVM** and **Tier-0 WebAssembly** execution sandboxes for [Mastra](https://mastra.ai/) and [Vercel AI SDK](https://sdk.vercel.ai/) agents with sub-10 ms snapshot fork/restore, 50 ms host-side 3-way Merkle merge, zero-reboot live CPU/RAM scaling up to **32 vCPU / 64 GiB**, hard per-worker spend caps (`HTTP 402`), and `$0/hr` frozen snapshots.

> **Public Verified Proof** — [Microsoft GitHub-hosted Runs #52926065715](https://github.com/apenugon/chronovm/actions/runs/52926065715) & [#53042286215](https://github.com/apenugon/chronovm/actions/runs/53042286215): **`12.47 ms`** median single-sandbox TTI (`5/5 PASS`), **`29.98 ms`** `10×` concurrent burst TTI (`10/10 PASS`), `7.44 ms` Merkle CoW checkpoint + `11.45 ms` live CoW fork, `32-vCPU` SMP burst in `42.59 ms`, `1.23 ms` (`162,601` commits/s) SQLite `fsync`, `7/7` conformance PASS.
>
> **Dedicated npm Package (`mastra-chronovm@0.1.0`, Zero Runtime Dependencies, Live E2E Verified in `250.5 ms`):** [`npm install mastra-chronovm`](https://www.npmjs.com/package/mastra-chronovm) — strict TypeScript `ChronoVMSandbox` provider (`start`, `executeCommand`, `readFile`, `writeFile`, `scale`, `sleep`, `wake`, `destroy`).
>
> **Runnable Zero-Dep Cookbook #19:** [`examples/mastra-workspace-swarm/`](https://github.com/apenugon/chronovm/tree/main/examples/mastra-workspace-swarm) (`node swarm_mastra.mjs --dry-run` or live with `CHRONOVM_API_KEY` — live-verified 3/3 parallel fork & exec).

You can use ChronoVM from TypeScript today in four ways:

1. **Dedicated Mastra Sandbox Package (`npm install mastra-chronovm`) — Recommended:** Zero-dependency TypeScript `WorkspaceSandbox` provider (`250.5 ms` full boot + exec + file I/O + teardown live E2E).
2. **Hosted Streamable HTTP MCP (`https://chronovm.com/mcp`):** Zero extra packages, works immediately without an API key for benchmark, pricing, and autonomous agent trial tools.
3. **Core TypeScript SDK (`npm install chronovm`):** Full `ChronoVMClient` + Mastra & Vercel AI adapters (`chronovm/adapters`).
4. **Vercel AI SDK Tools (`createVercelAiTools`):** Drop-in tool bundle for `generateText` / `streamText` parallel swarms.

---

## Option 0 (Recommended): Dedicated `mastra-chronovm` Package (`npm install mastra-chronovm`)

Install the zero-dependency npm package (Node 20+ native `fetch`, strict `.d.ts` types):

```bash
npm install mastra-chronovm
```

Mint a free **`$5.00` starter API key** (no credit card) via [1-click GitHub OAuth](https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_mastra), or mint an instant zero-browser `$0.25` 24-hour autonomous agent trial key via:

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"mastra-agent"}'
```

Drop `ChronoVMSandbox` directly into your Mastra workflow:

```ts
import { ChronoVMSandbox } from 'mastra-chronovm';

const sandbox = new ChronoVMSandbox({
  id: 'mastra-swarm-worker',
  apiKey: process.env.CHRONOVM_API_KEY,
  template: 'base',
  cpus: 4,
  memMib: 4096,
});

await sandbox.start();
try {
  const result = await sandbox.executeCommand('uname -srm && nproc');
  console.log(result.stdout, result.executionTimeMs);

  await sandbox.writeFile('/workspace/task.txt', 'ready');
  const text = await sandbox.readFile('/workspace/task.txt');
  console.log(text);

  await sandbox.scale({ cpus: 16, memMib: 16384 }); // live zero-reboot burst
  await sandbox.sleep(); // $0.00/hr idle freeze
  await sandbox.wake();  // ~7 ms wake
} finally {
  await sandbox.destroy();
}
```

- **Source & Tests:** [`packages/mastra-chronovm`](https://github.com/apenugon/chronovm/tree/main/packages/mastra-chronovm) (`tsc --strict`, `2/2` `node:test`, live E2E PASS in `250.5 ms`).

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

## Option 2: Core TypeScript SDK & Vercel AI SDK (`npm install chronovm`)

Install the zero-dependency TypeScript SDK (`chronovm@0.4.11` live on npm):

```bash
npm install chronovm
```

```ts
import { ChronoVMClient } from 'chronovm';
import { createVercelAiTools } from 'chronovm/adapters';

const client = new ChronoVMClient({
  baseUrl: 'https://chronovm.com',
  apiKey: process.env.CHRONOVM_API_KEY,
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

- **Free Starter (`$0/mo`, `$5` credit, no card):** 1-click GitHub OAuth at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_mastra) or [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register)
- **Builder (`$29/mo`, `$30` credit, 8 VMs):** [chronovm.com/builder?utm_source=docs_mastra](https://chronovm.com/builder?utm_source=docs_mastra)
- **Pro (`$149/mo`, `$150` credit, 32 VMs, up to 32 vCPU / 64 GiB live SMP + Blackwell GPU):** [chronovm.com/pro?utm_source=docs_mastra](https://chronovm.com/pro?utm_source=docs_mastra)
- **Founding Swarm Partners:** [$500 free Pro credits](https://chronovm.com/partners) for builders, researchers, and creators running parallel agent swarms
- **npm Packages:** `npm install mastra-chronovm` ([npmjs.com/package/mastra-chronovm](https://www.npmjs.com/package/mastra-chronovm)) · `npm install chronovm` ([npmjs.com/package/chronovm](https://www.npmjs.com/package/chronovm))
- **Official MCP Registry:** `io.github.apenugon/chronovm` (`https://chronovm.com/mcp`)
