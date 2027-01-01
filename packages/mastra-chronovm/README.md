# `mastra-chronovm`

Community **[Mastra](https://mastra.ai/)** `WorkspaceSandbox` provider backed by **[ChronoVM](https://chronovm.com)** — hardware-isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVMs (`12.47 ms` public TTI, `11.45 ms` live Merkle CoW forks, up to `32 vCPU / 64 GiB` zero-reboot scaling, `$0.00/hr` idle freeze).

Zero runtime dependencies (native Node 20+ `fetch`, TypeScript `strict` declarations).

## Install

```bash
npm install mastra-chronovm
```

Mint a free **`$5.00` starter API key** (no credit card) via [1-click GitHub OAuth](https://chronovm.com/studio?tab=billing&mode=register&utm_source=npm_mastra_chronovm), or mint an instant zero-browser `$0.25` 24-hour agent trial key via `POST https://chronovm.com/edge/v1/agent/trial`.

## Quickstart

```ts
import { ChronoVMSandbox } from 'mastra-chronovm';

const sandbox = new ChronoVMSandbox({
  id: 'mastra-worker-1',
  apiKey: process.env.CHRONOVM_API_KEY,
  template: 'base',
  cpus: 4,
  memMib: 4096,
});

await sandbox.start();
try {
  const res = await sandbox.executeCommand('uname -srm && nproc');
  console.log(res.stdout, res.exitCode);

  await sandbox.scale({ cpus: 16, memMib: 16384 }); // live zero-reboot burst
  await sandbox.sleep(); // $0.00/hr freeze
  await sandbox.wake();  // ~7 ms wake
} finally {
  await sandbox.destroy();
}
```

## API

- `new ChronoVMSandbox(options)` / `createChronoVMSandbox(options)`
- `start()` — boots a bare-metal Linux 6.12 KVM microVM (`status: 'running'`)
- `executeCommand(command, args?, options?)` — executes shell commands with `cwd`, `env`, `timeoutSecs`
- `readFile(path)` / `writeFile(path, content)` — base64-safe UTF-8 file I/O inside the microVM
- `scale({ cpus?, memMib?, netMbps? })` — live zero-reboot CPU/RAM scaling up to `32 vCPU / 64 GiB`
- `sleep()` / `wake()` — `$0.00/hr` Merkle freeze and `~7 ms` wake
- `stop()` / `destroy()` — clean teardown
- `getInfo()` / `getInstructions()` — Mastra `WorkspaceSandbox` introspection helpers

## Links

- Mastra Integration Guide: https://chronovm.com/docs/mastra
- Reproducible Benchmarks: https://chronovm.com/docs/benchmarks
- Source: https://github.com/apenugon/chronovm/tree/main/packages/mastra-chronovm
- Free Starter (`$5` credit): https://chronovm.com/studio?tab=billing&mode=register&utm_source=npm_mastra_chronovm
