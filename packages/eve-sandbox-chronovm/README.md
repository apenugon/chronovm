# eve-sandbox-chronovm

Zero-dependency **`SandboxProviderImplementation` & `SandboxConnection`** adapter for [`vercel/eve`](https://github.com/vercel/eve) (`eve/sandbox/provider`) backed by **ChronoVM** bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

## Why ChronoVM for `eve`

- **Native `prepare()` → Merkle CoW template:** `ctx.populate(connection)` captures a live Merkle CoW checkpoint (`7.44 ms`), so every `start()` forks the prepared workspace in ~`11 ms` instead of rebuilding containers.
- **Batched `writeFiles()`:** writes all files in a single exec call with automatic parent directory creation.
- **`$0/hr` `onSessionIdle()` / `stop()` + `resume()`:** maps cleanly to ChronoVM `/sleep` and `/wake` with full RAM & filesystem preservation.
- **Zero runtime dependencies:** Web-standard `fetch`, `ReadableStream`, and `TextEncoder` (Node 22+, Bun, Deno, Workers).

## Quick Start

Claim a free **$5 Hobby API key** (no credit card) at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=eve_sandbox_chronovm):

```ts
import { defineSandboxProvider } from "eve/sandbox/provider";
import { createChronoVMProvider } from "eve-sandbox-chronovm";

export const chronovm = defineSandboxProvider(
  createChronoVMProvider({
    apiKey: process.env.CHRONOVM_API_KEY,
    vcpus: 4,
    memMib: 4096,
  }),
);
```
