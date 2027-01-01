# `langchain-chronovm` (JavaScript / TypeScript)

Community **[LangChain.js](https://js.langchain.com/) & [LangGraph.js](https://langchain-ai.github.io/langgraphjs/)** sandbox backend (`ChronoVMSandbox`) and runnable tool bundle (`createLangChainChronoVMTools`) backed by **[ChronoVM](https://chronovm.com)** — hardware-isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVMs (`12.47 ms` public TTI, `11.45 ms` live Merkle CoW forks, up to `32 vCPU / 64 GiB` zero-reboot scaling, `$0.00/hr` idle freeze).

*(For Python LangChain / Deep Agents, install `pip install langchain-chronovm` from PyPI.)*

Zero runtime dependencies (Node 20+ native `fetch`, strict TypeScript `.d.ts` declarations).

## Install

```bash
npm install langchain-chronovm
```

Mint a free **`$5.00` starter API key** (no credit card) via [1-click GitHub OAuth](https://chronovm.com/studio?tab=billing&mode=register&utm_source=npm_langchain_chronovm), or mint an instant zero-browser `$0.25` 24-hour agent trial key via `POST https://chronovm.com/edge/v1/agent/trial`.

## Quickstart (`ChronoVMSandbox`)

```ts
import { ChronoVMSandbox } from 'langchain-chronovm';

const sandbox = await ChronoVMSandbox.create({
  apiKey: process.env.CHRONOVM_API_KEY,
  cpus: 4,
  memMib: 4096,
});

try {
  const res = await sandbox.execute('uname -srm && nproc');
  console.log(res.output, res.exitCode);

  await sandbox.writeFile('/workspace/hello.txt', 'hello langchain');
  console.log(await sandbox.readFile('/workspace/hello.txt'));
} finally {
  await sandbox.close();
}
```

## LangChain.js / LangGraph.js Tools (`createLangChainChronoVMTools`)

```ts
import { createLangChainChronoVMTools } from 'langchain-chronovm';

const tools = createLangChainChronoVMTools({
  apiKey: process.env.CHRONOVM_API_KEY,
  defaultCpus: 4,
});
// Each tool exposes { name, description, schema, invoke(input) }
const out = await tools[0].invoke({ cmd: 'python3 -c "print(6 * 7)"' });
console.log(out);
```

## Links

- LangChain & LangGraph Guide: https://chronovm.com/docs/langchain
- Python Package: https://pypi.org/project/langchain-chronovm/
- Reproducible Benchmarks: https://chronovm.com/docs/benchmarks
- Source: https://github.com/apenugon/chronovm/tree/main/packages/langchain-js-chronovm
- Free Starter (`$5` credit): https://chronovm.com/studio?tab=billing&mode=register&utm_source=npm_langchain_chronovm
