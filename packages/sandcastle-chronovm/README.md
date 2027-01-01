# `sandcastle-chronovm`

Community [`@ai-hero/sandcastle`](https://github.com/mattpocock/sandcastle) `IsolatedSandboxProvider` backed by **[ChronoVM](https://chronovm.com)** — hardware-isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

## Install

```bash
npm install sandcastle-chronovm @ai-hero/sandcastle
```

## Quickstart

Get a free `$5` starter API key (no credit card) via [1-click GitHub OAuth](https://chronovm.com/studio?tab=billing&mode=register&utm_source=sandcastle), or mint an instant zero-browser `$0.25` agent trial key via `POST https://chronovm.com/edge/v1/agent/trial`.

```ts
import { run } from "@ai-hero/sandcastle";
import { chronovm } from "sandcastle-chronovm";

const result = await run({
  sandbox: chronovm({
    // Reads process.env.CHRONOVM_API_KEY by default
    template: "base",
    vcpus: 4,
    memMib: 4096,
  }),
  agent,
  prompt: "Fix the failing unit tests and commit the patch.",
});
```

## What It Implements

Built directly on `createIsolatedSandboxProvider()` from `@ai-hero/sandcastle`:

- **`create()`**: Provisions a hardware-isolated bare-metal Linux 6.12 KVM microVM via ChronoVM (`chronovm` SDK).
- **`exec()`**: Injects Sandcastle's merged `env` and `cwd`, pipes `stdin` safely via base64, invokes `onLine` for stdout lines, strips ChronoVM's exit sentinel, and honors `AbortSignal` (aborting kills guest processes tagged with `CHRONOVM_SC_MARK` and rejects with `signal.reason`).
- **`copyIn()`**: Transfers either single files (preserving exact bytes & mode bits) or full directories including `.git` via chunked tar+base64.
- **`copyFileOut()`**: Copies raw bytes out of the microVM back to the host.
- **`close()`**: Idempotently deletes the ChronoVM microVM (`DELETE /edge/v1/sandboxes/{vm_id}`).

## Links

- Sandcastle Integration Guide: https://chronovm.com/docs/sandcastle
- ChronoVM Docs & Benchmarks: https://chronovm.com/docs/benchmarks
- ChronoVM Public Repo: https://github.com/apenugon/chronovm
- Free Starter ($5 credit): https://chronovm.com/studio?tab=billing&mode=register&utm_source=sandcastle
