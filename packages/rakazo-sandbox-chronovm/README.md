# `rakazo-sandbox-chronovm`

Zero-dependency TypeScript `RemoteDesktopSdk` & `RemoteDesktop` adapter for [Rakazo](https://github.com/elie222/rakazo) backed by [ChronoVM](https://chronovm.com) bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

## Features
- **Matches Rakazo's `RemoteDesktopSdk` boundary (`packages/adapters/src/computers/sandbox/remote-desktop-sandbox.ts`):** `create`, status-aware `connect`, `isRunning`, `$0/hr` Merkle `pause` (`/sleep`), and `kill`.
- **Zero idle burn during approval/takeover pauses:** `pause()` freezes full VM RAM + disk to a Merkle checkpoint at `$0.00/hr`; `connect()` inspects `GET /edge/v1/sandboxes/{id}` first and only calls `/wake` when sleeping/paused.
- **Binary-safe file I/O & BusyBox portability:** `files.write` / `files.read({ format: "bytes" })` preserve raw bytes, and `files.list` / `files.getInfo` work across both Alpine BusyBox and Debian/Ubuntu images.
- **Rate-limit compatibility:** Surfaces HTTP `429` as `Error` with `name === "RateLimitError"` so Rakazo's `withRateLimitErrors` wraps it cleanly as `SandboxRateLimitError`.

## Quickstart
Get a free `$5` starter API key (no card) at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=github&utm_medium=package&utm_campaign=rakazo_sandbox_chronovm), or mint a zero-browser 24h `$0.25` agent trial key via `POST https://chronovm.com/edge/v1/agent/trial`.

```ts
import { createChronoVMRakazoSdk } from "rakazo-sandbox-chronovm";

const sdk = createChronoVMRakazoSdk({ apiKey: process.env.CHRONOVM_API_KEY });
const vm = await sdk.create("base", {}, "medium");
const res = await vm.commands.run("uname -a && nproc");
await sdk.pause(vm.sandboxId);     // $0/hr Merkle checkpoint
await sdk.connect(vm.sandboxId);   // wakes with RAM + /workspace intact
await sdk.kill(vm.sandboxId);
```
