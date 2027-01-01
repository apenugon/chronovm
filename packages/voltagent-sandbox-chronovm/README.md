# `voltagent-sandbox-chronovm`

Zero-dependency bare-metal AMD Zen 5 Linux 6.12 KVM microVM `WorkspaceSandbox` provider for [VoltAgent](https://github.com/VoltAgent/voltagent) (`@voltagent/core`), structurally matching `@voltagent/sandbox-daytona` and `@voltagent/sandbox-e2b`.

## Features
- **Drop-in `WorkspaceSandbox` parity:** `name = "chronovm"`, lazy VM provisioning, `execute({ command, args, cwd, env, timeoutMs, maxOutputBytes, signal })` returning `{ stdout, stderr, exitCode, durationMs, timedOut, aborted, stdoutTruncated, stderrTruncated }`.
- **Sub-20 ms warm KVM microVM boot & 32-vCPU elastic Zen 5 burst** on bare-metal AMD EPYC 9R45 Turin.
- **Live Merkle CoW `checkpoint()` & `fork()`** (~7–11 ms) for instant parallel agent branches.
- **`$0/hr` idle freeze (`sleep()` / `wake()`)** during LLM or human-in-the-loop waits.
- **Zero runtime dependencies:** pure Web-standard `fetch` + `TextEncoder` (`tsc --strict`).

## Quickstart

Claim a free `$5` starter API key (no credit card, 1-click GitHub OAuth) at **[chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=voltagent_adapter)** (or autonomous agent trial via `POST https://chronovm.com/edge/v1/agent/trial`).

```ts
import { ChronoVMSandbox } from "voltagent-sandbox-chronovm";

const sandbox = new ChronoVMSandbox({
  apiKey: process.env.CHRONOVM_API_KEY,
  image: "ubuntu:24.04",
  vcpus: 2,
  memoryMb: 512,
});

const res = await sandbox.execute({
  command: "echo",
  args: ["hello from VoltAgent x ChronoVM"],
});
console.log(res.stdout);

await sandbox.destroy();
```
