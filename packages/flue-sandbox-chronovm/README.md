# `flue-sandbox-chronovm`

Zero-dependency [`withastro/flue`](https://github.com/withastro/flue) `SandboxDriver` adapter backed by **[ChronoVM](https://chronovm.com)** bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

Implements `@flue/runtime`'s exact `SandboxDriver` contract (`readFile`, `writeFile`, `stat`, `readdir`, `exec`) plus ChronoVM-native `checkpoint()`, `$0/hr` `sleep()` / `wake()`, and `destroy()`.

## Get a Free $5 Hobby API Key

Claim an instant API key with **$5 free hobby credit** (no credit card required):
👉 **[https://chronovm.com/studio?tab=billing&mode=register&utm_source=flue_sandbox_chronovm](https://chronovm.com/studio?tab=billing&mode=register&utm_source=flue_sandbox_chronovm)**

## Usage with `@flue/runtime`

```ts
'use agent';
import { type SandboxFactory, sandboxFromDriver, useModel, useSandbox } from '@flue/runtime';
import { createChronoVMDriver } from 'flue-sandbox-chronovm';

const chronovmSandbox: SandboxFactory = {
  async createSandbox(options) {
    const driver = createChronoVMDriver({ vcpus: 4, memMib: 2048 });
    await driver.ensureSandbox();
    const pwd = await driver.exec('pwd');
    return sandboxFromDriver(driver, pwd.stdout.trim()).createSandbox(options);
  },
};

export function MyAgent() {
  useModel('anthropic/claude-sonnet-4-6');
  useSandbox(chronovmSandbox);
  return 'You have a bare-metal ChronoVM KVM microVM sandbox.';
}
```
