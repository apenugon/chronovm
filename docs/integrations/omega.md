# Future AGI Omega (`future-agi/omega`) + ChronoVM Bare-Metal KVM MicroVMs


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_omega) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_omega) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_omega) · [Cost Calculator](https://chronovm.com/?view=calculator)

Run **[Future AGI Omega (`future-agi/omega`)](https://github.com/future-agi/omega)** autonomous agent teams inside **bare-metal AMD Zen 5 Linux 6.12 KVM microVMs** with zero extra runtime dependencies, lossless binary file I/O, live Merkle CoW `snapshot()` / multi-branch `fork()`, and **`$0/hr` idle `pause()` / `hibernate()` / `resume()`** (`0.0%` idle host CPU).

## 1-Minute Setup

Claim a free Starter API key (**$5 credit (~330 active VM hours), no card required**, `$0/hr` idle sleep) at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=omega).

Use our zero-dependency TypeScript `HostedBackend` implementation ([`packages/omega-sandbox-chronovm`](https://github.com/apenugon/chronovm/tree/main/packages/omega-sandbox-chronovm), live-E2E verified: `115 ms` create, `32 ms` snapshot, `72 ms` `2×` parallel CoW fork):

```ts
import { createChronoVMBackend } from "omega-sandbox-chronovm";

const backend = createChronoVMBackend({
  apiKey: process.env.CHRONOVM_API_KEY,
  template: "coding-agent",
});

// 1. Boot a hardware-isolated Linux 6.12 KVM microVM
const id = await backend.create();

// 2. Run commands with secret-safe env injection (never logged in errors)
const res = await backend.run(id, {
  script: "uname -sr && nproc",
  env: { AGENT_TEAM: "omega-research" },
  timeoutSec: 30,
});
console.log(res.output);

// 3. Snapshot full RAM + disk and fork parallel candidate branches
const snap = await backend.snapshot!(id, { name: "baseline" });
const [branchA, branchB] = await backend.fork!(id, {
  snapshotId: snap.id,
  count: 2,
});

// 4. Freeze idle long-running sandboxes at $0/hr, wake on demand
await backend.pause!(id);
await backend.resume!(id);

// 5. Idempotent cleanup
await backend.remove(branchA);
await backend.remove(branchB);
await backend.remove(id);
```

## Links

- **Adapter Source (`packages/omega-sandbox-chronovm`):** [github.com/apenugon/chronovm/tree/main/packages/omega-sandbox-chronovm](https://github.com/apenugon/chronovm/tree/main/packages/omega-sandbox-chronovm)
- **Upstream Proposal:** [future-agi/omega#1045](https://github.com/future-agi/omega/issues/1045)
- **Free Starter ($5 credit, no card):** [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=omega)
- **Remote MCP Docs:** [chronovm.com/docs/mcp](https://chronovm.com/docs/mcp)
