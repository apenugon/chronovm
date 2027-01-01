# `trigger-chronovm`

Community **[Trigger.dev](https://trigger.dev/) & [Inngest](https://www.inngest.com/)** durable background-task sandbox runner backed by **[ChronoVM](https://chronovm.com)** — hardware-isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVMs (`12.47 ms` public TTI, `11.45 ms` live Merkle CoW forks, up to `32 vCPU / 64 GiB` zero-reboot scaling, `$0.00/hr` idle freeze across durable `wait.for` / `step.sleep` pauses).

Zero runtime dependencies (Node 20+ native `fetch`, strict TypeScript `.d.ts` declarations).

## Install

```bash
npm install trigger-chronovm
```

Mint a free **`$5.00` starter API key** (no credit card) via [1-click GitHub OAuth](https://chronovm.com/studio?tab=billing&mode=register&utm_source=npm_trigger_chronovm), or mint an instant zero-browser `$0.25` 24-hour agent trial key via `POST https://chronovm.com/edge/v1/agent/trial`.

## Quickstart (`runInChronoVM` inside a Trigger.dev Task)

```ts
import { task } from '@trigger.dev/sdk/v3';
import { runInChronoVM } from 'trigger-chronovm';

export const runAgentJob = task({
  id: 'run-agent-job',
  run: async (payload: { cmd: string }) => {
    const res = await runInChronoVM(payload.cmd, {
      cpus: 4,
      memMib: 4096,
    });
    return {
      exitCode: res.exitCode,
      stdout: res.stdout,
      elapsedMs: res.elapsedMs,
    };
  },
});
```

## Persistent Multi-Step Sandbox with `$0/hr` Freeze (`ChronoVMTaskSandbox`)

```ts
import { ChronoVMTaskSandbox } from 'trigger-chronovm';

const sb = await ChronoVMTaskSandbox.create({ cpus: 4, memMib: 4096 });
try {
  await sb.exec('git clone --depth 1 https://github.com/apenugon/chronovm /workspace/repo');
  await sb.sleep(); // $0.00/hr while waiting on Trigger.dev wait.for() or human approval
  await sb.wake();  // ~7 ms wake with full RAM + disk intact
  const out = await sb.exec('ls -la /workspace/repo');
  console.log(out.stdout);
} finally {
  await sb.destroy();
}
```

## Links

- Trigger.dev & Inngest Guide: https://chronovm.com/docs/trigger-dev
- Reproducible Benchmarks: https://chronovm.com/docs/benchmarks
- Source: https://github.com/apenugon/chronovm/tree/main/packages/trigger-chronovm
- Free Starter (`$5` credit): https://chronovm.com/studio?tab=billing&mode=register&utm_source=npm_trigger_chronovm
