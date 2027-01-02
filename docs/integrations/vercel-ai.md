# Using ChronoVM with Vercel AI SDK & Next.js Agent Swarms (2026)


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_vercel_ai) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_vercel_ai) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_vercel_ai) · [Cost Calculator](https://chronovm.com/?view=calculator)

Give every **Vercel AI SDK** (`generateText`, `streamText`, `ToolLoopAgent`) or **Next.js App Router** agent a hardware-isolated **bare-metal AMD Zen 5 Linux 6.12 KVM microVM** — booting in **`12.47 ms` median (`9.76 ms` min!)** over the public internet, live-forking running state in **`11.45 ms`**, bursting up to **`32 vCPU / 64 GiB`** with zero reboot, and freezing at **`$0.00/hr`** while waiting for user input or LLM streaming.

> **Independent Public Cloud Proof ([Microsoft GitHub-Hosted Runs `#52926065715`](https://github.com/apenugon/chronovm/actions/runs/52926065715) & [`#53042286215`](https://github.com/apenugon/chronovm/actions/runs/53042286215)):** `12.47 ms` median (`9.76 ms` min!) Single TTI (`5/5 PASS`) · `29.98 ms` `10×` Concurrent Burst (`10/10 PASS`, `142.08 ms` wall) · `7.44 ms` Merkle CoW Checkpoint + `11.45 ms` Live CoW Fork (`7/7` Conformance PASS) · `162,601` SQLite `fsync` commits/s · Hosted MCP `2026-07-28` / `2025-06-18` (`16` tools, `7` prompts, `39` resources).
>
> **Dedicated npm Package (`ai-sdk-chronovm@0.1.0`, Zero Runtime Dependencies, Live E2E Verified in `260.5 ms`):** [`npm install ai-sdk-chronovm`](https://www.npmjs.com/package/ai-sdk-chronovm) — 7 drop-in Vercel AI SDK tools (`chronovm_run_code`, `chronovm_create_sandbox`, `chronovm_exec`, `chronovm_scale`, `chronovm_sleep`, `chronovm_wake`, `chronovm_delete_sandbox`) with dual `inputSchema`/`parameters` JSON Schema compatibility and zero `zod` conflicts.

---

## Option 0 (Recommended): Dedicated `ai-sdk-chronovm` Package (`npm install ai-sdk-chronovm`)

Install the zero-dependency npm package (Node 20+ native `fetch`, strict `.d.ts` types):

```bash
npm install ai-sdk-chronovm
```

Mint a free **`$5.00` starter API key** (no credit card) via [1-click GitHub OAuth](https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_vercel_ai), or mint an instant zero-browser `$0.25` 24-hour autonomous agent trial key via:

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"vercel-ai-agent"}'
```

Pass `createChronoVMTools()` straight into `generateText` or `streamText`:

```ts
import { generateText } from "ai";
import { openai } from "@ai-sdk/openai";
import { createChronoVMTools } from "ai-sdk-chronovm";

const tools = createChronoVMTools({
  apiKey: process.env.CHRONOVM_API_KEY,
  defaultCpus: 4,
  defaultMemMib: 4096,
});

const result = await generateText({
  model: openai("gpt-4.1"),
  tools,
  prompt:
    "Run `uname -srm && nproc` inside a fresh ChronoVM Linux 6.12 microVM and report the kernel and CPU threads.",
});

console.log(result.text);
```

- **Source & Tests:** [`packages/ai-sdk-chronovm`](https://github.com/apenugon/chronovm/tree/main/packages/ai-sdk-chronovm) (`tsc --strict`, `2/2` `node:test`, live E2E PASS in `260.5 ms`).

---

## Option 1: Core TypeScript SDK (`npm install chronovm` — `createVercelAiTools`)

Install ChronoVM `v0.4.11` (zero-dep ESM with built-in `createVercelAiTools`):

```bash
npm install chronovm
```

```ts
import { generateText } from "ai";
import { openai } from "@ai-sdk/openai";
import { ChronoVMClient } from "chronovm";
import { createVercelAiTools } from "chronovm/adapters";

const chronovm = new ChronoVMClient({
  edgeBaseUrl: "https://chronovm.com",
  apiKey: process.env.CHRONOVM_API_KEY!,
});

const { tools } = createVercelAiTools(chronovm);

const result = await generateText({
  model: openai("gpt-4.1"),
  tools,
  maxSteps: 10,
  prompt:
    "Fork 3 parallel Linux microVMs to benchmark our JSON parser, SQLite throughput, and Playwright DOM extraction, then merge winning artifacts in /workspace.",
});

console.log(result.text);
```

---

## Option 2: Zero-Install Remote Streamable HTTP MCP (`https://chronovm.com/mcp`)

Connect Vercel AI SDK's MCP client directly to ChronoVM's hosted Streamable HTTP endpoint (5 zero-signup tools including `mint_agent_trial_key` work immediately without an API key):

```ts
import { experimental_createMCPClient as createMCPClient } from "ai";

const mcpClient = await createMCPClient({
  transport: {
    type: "http",
    url: "https://chronovm.com/mcp",
    headers: process.env.CHRONOVM_API_KEY
      ? { Authorization: `Bearer ${process.env.CHRONOVM_API_KEY}` }
      : undefined,
  },
});

const tools = await mcpClient.tools();
// Pass `tools` straight into streamText() or generateText()!
```

---

## Why Vercel AI SDK Teams Pair ChronoVM with Next.js

| Capability | ChronoVM (`v0.4.11`, Bare-Metal Zen 5 KVM) | Typical Serverless Sandbox |
|---|---|---|
| **Public Single TTI** | **`12.47 ms` median (`9.76 ms` min!)** (`#52926065715`) | `150–1,000+ ms` cold start |
| **Live Memory + Disk Fork (Fan-Out)** | **`11.45 ms` public** (`2.75 ms` host, `95%` shared RAM) | Cold reboot / disk snapshot |
| **Parallel Swarm Result Fan-In** | **`~50 ms` 3-way Merkle merge** (no `git` conflicts) | External S3 / manual patch |
| **Zero-Reboot Live Scaling** | **`1 → 32` vCPU + `64 GiB` RAM** (`virtio-balloon`) | Recreate container |
| **Idle Cost During Streaming / HITL** | **`$0.00/hr`** (Merkle freeze + ms wake) | Billed while open |
| **Pricing** | **Free `$5` credit** · **Builder `$29/mo` (`$30` credit)** · **Pro `$149/mo` (`$150` credit)** | `$0.05–$0.12+/hr` |

- **npm Packages:** `npm install ai-sdk-chronovm` ([npmjs.com/package/ai-sdk-chronovm](https://www.npmjs.com/package/ai-sdk-chronovm)) · `npm install chronovm` ([npmjs.com/package/chronovm](https://www.npmjs.com/package/chronovm))
- **Runnable Cookbook #4:** [`examples/vercel-ai-swarm/swarm_vercel.mjs`](https://github.com/apenugon/chronovm/tree/main/examples/vercel-ai-swarm)
- **Compare:** [ChronoVM vs Cloudflare & Vercel Sandbox](https://chronovm.com/compare/vercel) · [vs Kedge & Runloop](https://chronovm.com/compare/kedge) · [vs Browserbase & Steel](https://chronovm.com/compare/browserbase)
- **Start Free (`$5` credit, 1-click GitHub OAuth):** [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_vercel_ai) · **Upgrade:** [Builder (`$29/mo`)](https://chronovm.com/builder?utm_source=docs_vercel_ai) · [Pro (`$149/mo`)](https://chronovm.com/pro?utm_source=docs_vercel_ai)
