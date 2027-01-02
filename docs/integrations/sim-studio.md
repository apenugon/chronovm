# Sim Studio (`simstudioai/sim`) + ChronoVM Bare-Metal KVM MicroVMs


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_sim_studio) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_sim_studio) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_sim_studio) · [Cost Calculator](https://chronovm.com/?view=calculator)

Run **[Sim Studio (`simstudioai/sim`)](https://github.com/simstudioai/sim)** remote code, shell, document, and Pi agent executions inside **bare-metal AMD Zen 5 Linux 6.12 KVM microVMs** with zero extra runtime dependencies, lossless binary file I/O (`writeFile` / `readFileWithLimit`), secret-safe environment injection, live Merkle CoW checkpoints/forks, and **`$0/hr` idle sleep**.

## 1-Minute Setup

Claim a free Starter API key (**`$5` credit, ~330 active VM hours, no card required**) at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=sim_studio).

Install our zero-dependency strict-TypeScript `SandboxProvider` directly from npm (`npm install sim-sandbox-chronovm`) matching `apps/sim/lib/execution/remote-sandbox/types.ts` ([source](https://github.com/apenugon/chronovm/tree/main/packages/sim-sandbox-chronovm), live-E2E verified: `151.3 ms` create, `63.8 ms` secret-safe `runCommand`, lossless binary `writeFile`/`readFileWithLimit`, idempotent `kill`):

```ts
import { createChronoVMSimProvider } from 'sim-sandbox-chronovm';

const provider = createChronoVMSimProvider({
  apiKey: process.env.CHRONOVM_API_KEY,
  template: 'coding-agent',
  vcpus: 4,
  memoryMb: 2048,
});

const handle = await provider.create('code');
try {
  await handle.writeFile('/workspace/hello.py', 'print("hello from Zen 5 KVM")');
  const res = await handle.runCommand('python3 /workspace/hello.py', {
    envs: { WORKFLOW_ENV: 'prod' },
    timeoutMs: 15_000,
  });
  console.log(res.stdout, res.exitCode);
} finally {
  await handle.kill();
}
```

## Links

- **Adapter Source (`packages/sim-sandbox-chronovm`):** [github.com/apenugon/chronovm/tree/main/packages/sim-sandbox-chronovm](https://github.com/apenugon/chronovm/tree/main/packages/sim-sandbox-chronovm)
- **Upstream Proposal:** [simstudioai/sim#11985](https://github.com/simstudioai/sim/issues/11985)
- **Free Starter (`$5` credit, no card):** [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=sim_studio)
- **Remote MCP Docs:** [chronovm.com/docs/mcp](https://chronovm.com/docs/mcp)
