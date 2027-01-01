# `omega-sandbox-chronovm` — ChronoVM `HostedBackend` for `future-agi/omega`

Zero-dependency TypeScript `HostedBackend` implementation for **[`future-agi/omega`](https://github.com/future-agi/omega)** (`packages/sandbox-hosted-provider/src/backend.ts`), powered by **[ChronoVM](https://chronovm.com)** bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

- **Full `HostedBackend` parity**: `create`, `run` (secret-safe `env`), lossless binary `writeFile` / `readFile`, idempotent `remove`, plus `pause` / `hibernate` / `resume` (`$0/hr` idle, `0.0%` idle CPU), `snapshot`, `restoreSnapshot`, and multi-branch `fork`.
- **Zero runtime dependencies** (standard ESM + `fetch` + strict TypeScript declarations).
- **Upstream proposal:** [future-agi/omega#1045](https://github.com/future-agi/omega/issues/1045).
- **Free `$5` Starter Key (no card):** [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=omega_pkg).

## Usage

```ts
import { createChronoVMBackend } from "omega-sandbox-chronovm";

const backend = createChronoVMBackend({
  apiKey: process.env.CHRONOVM_API_KEY,
  template: "coding-agent",
});

const id = await backend.create();
const res = await backend.run(id, { script: "uname -sr && nproc", env: {}, timeoutSec: 30 });
const snap = await backend.snapshot!(id, { name: "baseline" });
const [branchA, branchB] = await backend.fork!(id, { snapshotId: snap.id, count: 2 });
await backend.remove(branchA);
await backend.remove(branchB);
await backend.remove(id);
```
