# opencowork-sandbox-chronovm

Zero-dependency **`SandboxExecutor`** adapter for [`OpenCoworkAI/open-cowork`](https://github.com/OpenCoworkAI/open-cowork) (`src/main/sandbox/types.ts`) backed by **ChronoVM** bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

## Why ChronoVM for OpenCowork

- **Zero local VM setup on Windows, macOS, and Linux:** no WSL2, Lima, or Docker daemon required — hardware KVM isolation in `<100 ms`.
- **Full `SandboxExecutor` parity:** `initialize`, `executeCommand`, `readFile`, `writeFile`, `listDirectory`, `fileExists`, `deleteFile`, `createDirectory`, `copyFile`, `shutdown`.
- **`$0/hr` `pause()` / `resume()` + Merkle CoW `checkpoint()`:** freeze idle workspaces at zero compute cost and snapshot before risky agent edits.

## Quick Start

Claim a free **$5 Hobby API key** (no credit card) at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=opencowork_sandbox_chronovm):

```ts
import { ChronoVMExecutor } from "opencowork-sandbox-chronovm";

const executor = new ChronoVMExecutor({
  apiKey: process.env.CHRONOVM_API_KEY,
  vcpus: 4,
  memMib: 4096,
});

await executor.initialize({ workspacePath: "/workspace" });
const res = await executor.executeCommand("uname -r && nproc");
console.log(res.stdout);
await executor.shutdown();
```
