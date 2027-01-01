# `xmcp-chronovm-tools`

Zero-dependency strict TypeScript MCP tool bundle for **[`basementstudio/xmcp`](https://github.com/basementstudio/xmcp)** backed by **[ChronoVM](https://chronovm.com)** bare-metal AMD EPYC Zen 5 Linux 6.12 KVM microVMs.

- **Zero runtime dependencies** (Node 22+ native `fetch`, strict ESM TypeScript)
- **7 xmcp-aligned tools** (`metadata` + `ToolAnnotations` + `schema` + `handler`): `runCodeTool`, `createSandboxTool`, `execCommandTool`, `checkpointSandboxTool`, `forkSandboxTool`, `sleepWakeSandboxTool`, `destroySandboxTool`, plus `ChronoVMClient`
- **Live Merkle CoW `checkpoint` → `fork`**, **`$0/hr` idle `sleep`/`wake`**, exact `__XMCP_EXIT__` exit codes, and idempotent `404` cleanup

## Quickstart

```ts
import { createChronoVMToolBundle } from 'xmcp-chronovm-tools';

const bundle = createChronoVMToolBundle();
const res = await bundle.runCodeTool.handler({
  language: 'python',
  code: "print('hello from Zen 5 KVM')",
});
console.log(res);
```
