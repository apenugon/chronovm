# `llamaindex-chronovm` (TypeScript / JavaScript)

Community **[LlamaIndex.TS](https://ts.llamaindex.ai/)** `BaseTool` / `FunctionTool` toolset backed by **[ChronoVM](https://chronovm.com)** — hardware-isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVMs (`12.47 ms` public TTI, `11.45 ms` live Merkle CoW forks, up to `32 vCPU / 64 GiB` zero-reboot scaling, `$0.00/hr` idle freeze).

*(For Python LlamaIndex, install `pip install llama-index-tools-chronovm` from PyPI.)*

Zero runtime dependencies (Node 20+ native `fetch`, strict TypeScript `.d.ts` declarations).

## Install

```bash
npm install llamaindex-chronovm
```

Mint a free **`$5.00` starter API key** (no credit card) via [1-click GitHub OAuth](https://chronovm.com/studio?tab=billing&mode=register&utm_source=npm_llamaindex_chronovm), or mint an instant zero-browser `$0.25` 24-hour agent trial key via `POST https://chronovm.com/edge/v1/agent/trial`.

## Quickstart (`createLlamaIndexChronoVMTools`)

```ts
import { createLlamaIndexChronoVMTools } from 'llamaindex-chronovm';

const tools = createLlamaIndexChronoVMTools({
  apiKey: process.env.CHRONOVM_API_KEY,
  defaultCpus: 4,
  defaultMemMib: 4096,
});

// Pass `tools` into LlamaIndex.TS `agent({ llm, tools })` or invoke directly:
const out = await tools[0].call({ cmd: 'uname -srm && nproc' });
console.log(out);
```

## Included Tools (`6` LlamaIndex.TS `BaseTool`-compatible Tools)

- **`chronovm_run_code`:** One-shot execution (`boot -> exec -> automatic teardown`) inside a fresh Linux 6.12 KVM microVM.
- **`chronovm_create_sandbox`:** Boot a persistent KVM microVM (`1–32` vCPU, up to `64 GiB` RAM) and return its `vm_id`.
- **`chronovm_exec`:** Run a shell or Python command inside an existing `vm_id`.
- **`chronovm_scale`:** Zero-reboot live CPU & RAM scaling up to `32 vCPU / 64 GiB`.
- **`chronovm_sleep` & `chronovm_wake`:** `$0.00/hr` Merkle freeze and `~7 ms` wake.
- **`chronovm_delete_sandbox`:** Destroy a persistent microVM cleanly.

## Links

- LlamaIndex Integration Guide: https://chronovm.com/docs/llamaindex
- Python Package: https://pypi.org/project/llama-index-tools-chronovm/
- Source: https://github.com/apenugon/chronovm/tree/main/packages/llamaindex-js-chronovm
- Free Starter (`$5` credit): https://chronovm.com/studio?tab=billing&mode=register&utm_source=npm_llamaindex_chronovm
