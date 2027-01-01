# `opencode-workspace-chronovm`

Zero-dependency strict TypeScript `WorkspaceProvider` adapter for **[`anomalyco/opencode`](https://github.com/anomalyco/opencode)** (ex `sst/opencode`) backed by **[ChronoVM](https://chronovm.com)** bare-metal AMD EPYC Zen 5 Linux 6.12 KVM microVMs.

- **Zero runtime dependencies** (Node 22+ native `fetch`, strict ESM TypeScript)
- **Implements OpenCode's `WorkspaceProvider` lifecycle:** `create`, `connect` (`exec`, UTF-8 lossless `readFile`/`writeFile`), `suspendForIdle` (Merkle CoW checkpoint + `$0/hr` sleep), and idempotent `destroy` (`404` OK)
- **Exact exit-code preservation** via `__OC_EXIT__:<code>` sentinel + `__CMD_DONE__` stripping

## Quickstart

Get a free API key ($5 starter credit) via 1-click GitHub OAuth at **[chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register)** or mint a zero-browser agent trial key:

```bash
curl -sS -X POST https://chronovm.com/edge/v1/agent/trial \
  -H "Content-Type: application/json" \
  -d '{"agent_name":"opencode-workspace"}'
```

```ts
import { createChronoVMWorkspaceProvider } from 'opencode-workspace-chronovm';

const provider = createChronoVMWorkspaceProvider({ vcpus: 4, memoryMb: 2048 });
let { binding } = await provider.create({ workspaceID: 'ws-1' });
const driver = await provider.connect({
  workspaceID: 'ws-1',
  binding,
  saveBinding: async (b) => { binding = b; },
});
await driver.writeFile('/workspace/hello.txt', 'hello from Zen 5 KVM\n');
const res = await driver.exec('cat /workspace/hello.txt');
console.log(res.stdout, res.exitCode);
await provider.suspendForIdle({ workspaceID: 'ws-1', binding, saveBinding: async (b) => { binding = b; } });
await provider.destroy({ workspaceID: 'ws-1', binding });
```
