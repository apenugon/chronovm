# `rivet-sandbox-adapter-chronovm`

ChronoVM bare-metal AMD Zen 5 KVM microVM provider implementing `@rivet-dev/sandbox-adapter`'s `SandboxProvider` & `Sandbox` contracts (with `$0.00/hr` Merkle `suspend()` and millisecond `connect()` wake for Rivet Actors).

## Quickstart

```ts
import { chronovmProvider } from "rivet-sandbox-adapter-chronovm";

const provider = chronovmProvider({
  apiKey: process.env.CHRONOVM_API_KEY,
  vcpus: 2,
  memMib: 1024,
  cwd: "/workspace",
});
```

## Free API Keys

- **$5 Free Starter Credit (no card):** https://chronovm.com/studio?tab=billing&mode=register&utm_source=rivet_sandbox_adapter
- **Zero-browser $0.25 Agent Trial Key:** `POST https://chronovm.com/edge/v1/agent/trial`
