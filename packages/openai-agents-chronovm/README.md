# `openai-agents-chronovm`

Community **[OpenAI Agents SDK (`@openai/agents`)](https://openai.github.io/openai-agents-js/)** sandbox client and strict `FunctionTool` bundle backed by **[ChronoVM](https://chronovm.com)** — hardware-isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVMs (`12.47 ms` public TTI, `11.45 ms` live Merkle CoW forks, up to `32 vCPU / 64 GiB` zero-reboot scaling, `$0.00/hr` idle freeze).

Zero runtime dependencies (Node 20+ native `fetch`, TypeScript `strict` declarations).

## Install

```bash
npm install openai-agents-chronovm
```

Mint a free **`$5.00` starter API key** (no credit card) via [1-click GitHub OAuth](https://chronovm.com/studio?tab=billing&mode=register&utm_source=npm_openai_agents_chronovm), or mint an instant zero-browser `$0.25` 24-hour agent trial key via `POST https://chronovm.com/edge/v1/agent/trial`.

## Quickstart (`@openai/agents`)

```ts
import { Agent, run } from '@openai/agents';
import { createOpenAIAgentsTools } from 'openai-agents-chronovm';

const agent = new Agent({
  name: 'ChronoVM Swarm Engineer',
  instructions: 'Use ChronoVM Linux 6.12 KVM microVMs to execute and verify code safely.',
  tools: createOpenAIAgentsTools({
    apiKey: process.env.CHRONOVM_API_KEY,
    defaultCpus: 4,
    defaultMemMib: 4096,
  }),
});

const result = await run(
  agent,
  'Run `uname -srm && nproc` inside a fresh ChronoVM microVM and report the kernel and CPU threads.',
);
console.log(result.finalOutput);
```

## Direct Sandbox Client (`ChronoVMSandboxClient`)

```ts
import { ChronoVMSandboxClient } from 'openai-agents-chronovm';

const client = new ChronoVMSandboxClient({ apiKey: process.env.CHRONOVM_API_KEY });
const vm = await client.create({ cpus: 4, memMib: 4096 });
try {
  const out = await client.exec(vm.vmId, 'uname -srm && nproc');
  console.log(out.stdout);
} finally {
  await client.delete(vm.vmId);
}
```

## Links

- OpenAI Agents SDK Integration Guide: https://chronovm.com/docs/openai-agents
- Reproducible Benchmarks: https://chronovm.com/docs/benchmarks
- Source: https://github.com/apenugon/chronovm/tree/main/packages/openai-agents-chronovm
- Free Starter (`$5` credit): https://chronovm.com/studio?tab=billing&mode=register&utm_source=npm_openai_agents_chronovm
