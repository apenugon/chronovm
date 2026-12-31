# Using ChronoVM with Vercel AI SDK & Next.js Agent Swarms (2026)

Give every **Vercel AI SDK** (`generateText`, `streamText`, `ToolLoopAgent`) or **Next.js App Router** agent a hardware-isolated **bare-metal AMD Zen 5 Linux 6.12 KVM microVM** — booting in **`12.47 ms` median (`9.76 ms` min!)** over the public internet, live-forking running state in **`11.45 ms`**, bursting up to **`32 vCPU / 64 GiB`** with zero reboot, and freezing at **`$0.00/hr`** while waiting for user input or LLM streaming.

> **Independent Public Cloud Proof ([Microsoft GitHub-Hosted Run `#52901973839`](https://github.com/apenugon/chronovm/actions/runs/52901973839)):** `12.47 ms` median (`9.76 ms` min!) Single TTI (`5/5 PASS`) · `29.98 ms` `10×` Concurrent Burst (`10/10 PASS`, `144.5 ms` wall) · `7.44 ms` Merkle CoW Checkpoint + `11.45 ms` Live CoW Fork (`7/7` Conformance PASS) · `136,986` SQLite `fsync` commits/s · Hosted MCP `2025-06-18` (`15` tools, `7` prompts, `37` resources).

---

## Option 1: Native TypeScript SDK (`createVercelAiTools` — Zero External Dependencies)

Install ChronoVM `v0.4.5` (Node 22+ zero-dep ESM with built-in `createVercelAiTools`):

```bash
npm install https://github.com/apenugon/chronovm/releases/download/v0.4.6/chronovm-0.4.6.tgz
```

Mint a free `$5` starter API key in 1 click (no credit card): **[chronovm.com/edge/auth/github/start](https://chronovm.com/edge/auth/github/start)**

```ts
import { generateText } from "ai";
import { openai } from "@ai-sdk/openai";
import { ChronoVMClient, createVercelAiTools } from "chronovm";

const chronovm = new ChronoVMClient({
  baseUrl: "https://chronovm.com",
  apiKey: process.env.CHRONOVM_API_KEY!,
});

const tools = createVercelAiTools(chronovm);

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

Connect Vercel AI SDK's MCP client directly to ChronoVM's hosted `2025-06-18` Streamable HTTP endpoint (4 read-only benchmark & cost tools work immediately with zero signup):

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

| Capability | ChronoVM (`v0.4.5`, Bare-Metal Zen 5 KVM) | Typical Serverless Sandbox |
|---|---|---|
| **Public Single TTI** | **`12.47 ms` median (`9.76 ms` min!)** (`#52901973839`) | `150–1,000+ ms` cold start |
| **Live Memory + Disk Fork (Fan-Out)** | **`11.45 ms` public** (`2.75 ms` host, `95%` shared RAM) | Cold reboot / disk snapshot |
| **Parallel Swarm Result Fan-In** | **`~50 ms` 3-way Merkle merge** (no `git` conflicts) | External S3 / manual patch |
| **Zero-Reboot Live Scaling** | **`1 → 32` vCPU + `64 GiB` RAM** (`virtio-balloon`) | Recreate container |
| **Idle Cost During Streaming / HITL** | **`$0.00/hr`** (Merkle freeze + ms wake) | Billed while open |
| **Pricing** | **Free `$5` credit** · **Builder `$29/mo` (`$30` credit)** · **Pro `$149/mo` (`$150` credit)** | `$0.05–$0.12+/hr` |

- **Runnable Cookbook #4:** [`examples/vercel-ai-swarm/swarm_vercel.mjs`](https://github.com/apenugon/chronovm/tree/main/examples/vercel-ai-swarm)
- **Compare:** [ChronoVM vs Cloudflare & Vercel Sandbox](https://chronovm.com/compare/vercel) · [vs Kedge & Runloop](https://chronovm.com/compare/kedge) · [vs Browserbase & Steel](https://chronovm.com/compare/browserbase)
- **Start Free (`$5` credit, 1-click GitHub OAuth):** [chronovm.com/edge/auth/github/start](https://chronovm.com/edge/auth/github/start) · **Upgrade:** [Builder (`$29/mo`)](https://chronovm.com/builder) · [Pro (`$149/mo`)](https://chronovm.com/pro)
