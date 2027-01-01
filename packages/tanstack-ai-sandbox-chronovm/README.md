# `tanstack-ai-sandbox-chronovm`

ChronoVM bare-metal AMD Zen 5 KVM microVM provider implementing the `@tanstack/ai-sandbox` `SandboxProvider` and `SandboxHandle` contracts.

## Install

```bash
npm install "git+https://github.com/apenugon/chronovm.git#path:packages/tanstack-ai-sandbox-chronovm"
```

## Quickstart

```ts
import { chronovmSandbox } from "tanstack-ai-sandbox-chronovm";

const provider = chronovmSandbox({
  apiKey: process.env.CHRONOVM_API_KEY,
  vcpus: 4,
  memMib: 2048,
});

const sandbox = await provider.create({ env: { NODE_ENV: "development" } });
try {
  await sandbox.fs.write("/workspace/hello.txt", "hello from ChronoVM");
  const res = await sandbox.process.exec("cat /workspace/hello.txt && uname -r");
  console.log(res.stdout);
} finally {
  await sandbox.destroy();
}
```

## Free API Keys

- **$5 Free Starter Credit (no credit card):** https://chronovm.com/studio?tab=billing&mode=register&utm_source=tanstack_ai_sandbox
- **Zero-browser $0.25 Agent Trial Key:** `POST https://chronovm.com/edge/v1/agent/trial`
