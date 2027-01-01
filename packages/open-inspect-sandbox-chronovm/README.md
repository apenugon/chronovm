# `open-inspect-sandbox-chronovm`

Zero-dependency TypeScript `SandboxProvider` implementation for [Open-Inspect](https://github.com/open-inspect/background-agents) backed by [ChronoVM](https://chronovm.com) bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

## Capabilities
- `supportsSandboxTimeout: true` (`auto_sleep_secs`)
- `supportsSnapshots: true` & `snapshotRequiresShutdown: false` (live Merkle CoW checkpointing via `POST /edge/v1/sandboxes/{id}/checkpoint`)
- `supportsRestore: true` (millisecond live CoW fork from snapshot ID)
- `supportsPersistentResume: true` & `supportsExplicitStop: true` (`intent: "preserve"` -> `$0/hr` `/sleep`; `intent: "destroy"` -> `DELETE`; status-aware `resumeSandbox` -> `/wake`)
- Circuit-breaker `SandboxProviderError` classification (`502`/`503`/`504`/`429` & network errors -> `transient`; `400`/`401`/`403`/`422` -> `permanent`)

## Quickstart
Get a free `$5` starter API key (no card) at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=github&utm_medium=package&utm_campaign=open_inspect_sandbox_chronovm), or mint a zero-browser 24h `$0.25` agent trial key via `POST https://chronovm.com/edge/v1/agent/trial`.

```ts
import { ChronoVMSandboxProvider } from "open-inspect-sandbox-chronovm";

const provider = new ChronoVMSandboxProvider({ apiKey: process.env.CHRONOVM_API_KEY });
const sbx = await provider.createSandbox({ sessionId: "sess-1", sandboxId: "oi-1" });
await provider.stopSandbox({ providerObjectId: sbx.providerObjectId!, sessionId: "sess-1", reason: "idle", intent: "preserve" });
await provider.resumeSandbox({ providerObjectId: sbx.providerObjectId!, sessionId: "sess-1", sandboxId: "oi-1" });
await provider.stopSandbox({ providerObjectId: sbx.providerObjectId!, sessionId: "sess-1", reason: "done", intent: "destroy" });
```
