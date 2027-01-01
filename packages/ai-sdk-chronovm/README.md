# `ai-sdk-chronovm`

Community **[Vercel AI SDK](https://ai-sdk.dev/)** toolset backed by **[ChronoVM](https://chronovm.com)** — hardware-isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVMs (`12.47 ms` public TTI, `11.45 ms` live Merkle CoW forks, up to `32 vCPU / 64 GiB` zero-reboot scaling, `$0.00/hr` idle freeze).

Zero runtime dependencies (Node 20+ native `fetch`, standard JSON Schema compatible with Vercel AI SDK `generateText` / `streamText` with zero `zod` version conflicts).

## Install

```bash
npm install ai-sdk-chronovm
```

Mint a free **`$5.00` starter API key** (no credit card) via [1-click GitHub OAuth](https://chronovm.com/studio?tab=billing&mode=register&utm_source=npm_ai_sdk_chronovm), or mint an instant zero-browser `$0.25` 24-hour agent trial key via `POST https://chronovm.com/edge/v1/agent/trial`.

## Quickstart

```ts
import { generateText } from 'ai';
import { createChronoVMTools } from 'ai-sdk-chronovm';

const tools = createChronoVMTools({
  apiKey: process.env.CHRONOVM_API_KEY,
  defaultCpus: 4,
  defaultMemMib: 4096,
});

const result = await generateText({
  model: yourModel,
  tools,
  prompt: 'Run `uname -srm && nproc` inside a fresh ChronoVM Linux microVM and report the result.',
});
console.log(result.text);
```

## Included Tools (`createChronoVMTools`)

- **`chronovm_run_code`:** One-shot execution (`boot -> exec -> automatic teardown`) inside a fresh bare-metal Linux 6.12 KVM microVM.
- **`chronovm_create_sandbox`:** Boot a persistent KVM microVM (`1–32` vCPU, up to `64 GiB` RAM) and return its `vm_id`.
- **`chronovm_exec`:** Execute a shell or Python command inside an existing `vm_id`.
- **`chronovm_scale`:** Zero-reboot live CPU & RAM scaling up to `32 vCPU / 64 GiB`.
- **`chronovm_sleep` & `chronovm_wake`:** `$0.00/hr` Merkle freeze and `~7 ms` wake.
- **`chronovm_delete_sandbox`:** Destroy a persistent microVM cleanly.

## Links

- Vercel AI SDK Integration Guide: https://chronovm.com/docs/vercel-ai
- Reproducible Benchmarks: https://chronovm.com/docs/benchmarks
- Source: https://github.com/apenugon/chronovm/tree/main/packages/ai-sdk-chronovm
- Free Starter (`$5` credit): https://chronovm.com/studio?tab=billing&mode=register&utm_source=npm_ai_sdk_chronovm
