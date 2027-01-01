# `openclaw-sandbox-chronovm`

Zero-dependency third-party [OpenClaw](https://github.com/openclaw/openclaw) sandbox backend plugin (`openclaw.plugin.json` + `registerSandboxBackend("chronovm", ...)`) powered by [ChronoVM](https://chronovm.com) bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

## Features
- **OpenClaw `SandboxBackendHandle` & `SandboxBackendManager` parity:** implements `runShellCommand`, `buildExecSpec`, `describeRuntime`, `removeRuntime`, and `resolveWorkdir` with zero external npm dependencies (Node 20+ native `fetch`).
- **Sub-20 ms warm KVM microVM boot & 32-vCPU elastic burst** on bare-metal AMD EPYC 9R45 Turin (Zen 5).
- **Live Merkle CoW `checkpoint()` / `fork()`** (~7–11 ms) for instant parallel agent branches.
- **`$0/hr` idle freeze (`sleep()` / `wake()`)** while waiting on LLMs or human approvals.

## Quickstart

Get a free `$5` starter API key (no credit card, 1-click GitHub OAuth) at **[chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=openclaw_plugin)** (or autonomous trial via `POST https://chronovm.com/edge/v1/agent/trial`).

```ts
import { registerSandboxBackend } from "openclaw/plugin-sdk/sandbox";
import { createChronoVMSandboxRegistration } from "openclaw-sandbox-chronovm";

registerSandboxBackend(
  "chronovm",
  createChronoVMSandboxRegistration({
    apiKey: process.env.CHRONOVM_API_KEY,
    image: "ubuntu:24.04",
    vcpus: 2,
    memoryMb: 512,
  }),
);
```
