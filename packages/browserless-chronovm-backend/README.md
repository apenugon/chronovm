# browserless-chronovm-backend

> Milestone Adapter #62 — zero-dependency strict TypeScript microVM browser-session backend adapter for [browserless/browserless](https://github.com/browserless/browserless) (and CDP/Playwright/Puppeteer workflows), backed by **ChronoVM bare-metal AMD Zen 5 Linux 6.12 KVM microVMs**.

Every browser session is a **hardware-isolated `desktop-agent` KVM microVM** running headless Chromium under Xvfb — not a container sharing your kernel. Warm, logged-in browser states are snapshotted as checkpoints and forked via Merkle CoW in **~30ms**; idle sessions hibernate at **$0/hr** and wake in **~80ms**. Perfect for parallel logged-in browser swarms, untrusted scraping, and CI browser automation.

- **Zero runtime dependencies** — Web standards only (`fetch`, `AbortController`, `TextEncoder`/`TextDecoder`, `btoa`/`atob`), no `@types/node`, no axios, no zod.
- **Strict TypeScript** — `strict: true`, `noUncheckedIndexedAccess`, no `any`.
- **Node 22+** native ESM.

## Install

```bash
npm install browserless-chronovm-backend
```

Set your ChronoVM API key (free $5 starter key at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register)):

```bash
export CHRONOVM_API_KEY=cvm_...
```

## Quickstart

```ts
import { ChronoVMBrowserPool, ChronoVMClient } from 'browserless-chronovm-backend';

const client = new ChronoVMClient(); // reads CHRONOVM_API_KEY / CHRONOVM_BASE_URL
const pool = new ChronoVMBrowserPool({ client, maxSessions: 10 });

// Boot a hardware-isolated desktop-agent microVM with Chromium.
const session = await pool.acquireSession();

// Navigate + evaluate in headless Chromium inside the microVM.
const res = await pool.navigateAndEval(session.sessionId, {
  url: 'https://example.com',
  expression: 'document.querySelector("h1")?.textContent',
  waitMs: 250
});
console.log(res.title, res.evalResult);

// Full-page screenshot — PNG bytes returned base64-safe across guest stdout.
const shot = await pool.screenshotBase64(session.sessionId, {
  url: 'https://example.com',
  width: 1920,
  height: 1080
});
Buffer.from(shot.pngBase64, 'base64'); // -> PNG bytes

await pool.releaseAll();
```

## Auth-state fork (killer feature: parallel logged-in swarms)

Log in once, checkpoint the browser state, then fork N isolated microVMs from it in ~30ms via Merkle CoW:

```ts
const session = await pool.acquireSession();

// ... drive a login flow with runPlaywrightScript ...
await pool.runPlaywrightScript(session.sessionId, `
  const { chromium } = require('playwright');
  const browser = await chromium.launch({ headless: true, args: ['--no-sandbox'] });
  const page = await browser.newPage();
  await page.goto('https://app.example.com/login');
  await page.fill('#email', 'user@example.com');
  await page.fill('#password', process.env.APP_PASSWORD);
  await page.click('button[type=submit]');
  await page.waitForURL('**/dashboard');
  await browser.close();
`);

// Snapshot the authenticated browser state.
const checkpointId = await pool.snapshotAuthState(session.sessionId);

// Fork 50 fresh, fully isolated, already-logged-in microVMs.
const workers = await Promise.all(
  Array.from({ length: 50 }, () => pool.forkFromAuthState(checkpointId))
);

// Hibernate everything when idle — $0/hr until resumed.
await pool.releaseAll();
```

## Hibernation ($0/hr idle)

```ts
await pool.hibernate(session.sessionId); // -> POST /sleep, $0/hr billing
// ... hours later ...
await pool.resume(session.sessionId);    // -> POST /wake, ~80ms
```

Sleeping sessions auto-wake on the next `navigateAndEval` / `screenshotBase64` / `runPlaywrightScript` call.

## Browserless lifecycle hooks

```ts
import { createBrowserlessLifecycleHooks } from 'browserless-chronovm-backend';

const hooks = createBrowserlessLifecycleHooks(pool, {
  onSessionStart: (s) => console.log('browser up:', s.sessionId),
  onSessionIdle: (s) => console.log('browser idle:', s.sessionId),
  onSessionEnd: (s) => console.log('browser gone:', s.sessionId)
});

const wrapped = hooks.wrapPool(pool);
await wrapped.acquire(); // fires onSessionStart
await wrapped.release(session.sessionId); // fires onSessionIdle
```

## Low-level client

All ChronoVM Edge wire traffic flows through `ChronoVMClient` (injectable `fetch` for tests):

```ts
import { ChronoVMClient } from 'browserless-chronovm-backend';

const client = new ChronoVMClient({ apiKey: 'cvm_...', fetchImpl: myFetch });
const { vmId } = await client.create();                  // POST /sandboxes { template, vcpu, memory_mb }
await client.exec(vmId, 'echo hi');                      // POST /sandboxes/{id}/exec { command }
await client.writeFile(vmId, '/tmp/a.txt', 'content');   // base64 round-trip, mkdir -p
const text = await client.readFile(vmId, '/tmp/a.txt');
const ckpt = await client.checkpoint(vmId);              // POST .../checkpoint {}
await client.fork(ckpt);                                 // POST /sandboxes { template: ckpt }
await client.sleep(vmId); await client.wake(vmId);       // {} bodies, $0/hr idle
await client.destroy(vmId);                              // DELETE, idempotent
```

Exec exit codes are preserved accurately: commands are wrapped with a `__BL_EXIT__:<rc>` sentinel that survives transport even though the ChronoVM guest daemon appends `__CMD_DONE__:0`. Both sentinels are stripped from clean stdout.

## Hardware positioning (honest)

- **Not containers.** Each session is a full Linux 6.12 KVM microVM on bare-metal AMD Zen 5 hosts — separate kernel, separate page tables, separate `/tmp`, real hardware entropy. Untrusted code cannot escape into a neighbor via kernel exploits the way it can in shared-kernel containers.
- **`desktop-agent` template** ships Chromium, Xvfb, Node, and Playwright preinstalled — browser workloads start warm.
- **Merkle CoW checkpoints** make fork ~30ms (copy-on-write memory pages), not a reboot; sleep is true memory-to-disk hibernation at $0/hr compute.
- **What you pay for:** vCPU + memory per live microVM (`vcpu: 4`, `memory_mb: 4096` defaults). Hibernated sessions cost $0/hr; destroyed sessions cost nothing.

## Development

```bash
npm run build   # tsc -p tsconfig.json -> dist/
npm test        # node --test test/*.test.mjs (mock fetch, no live API calls)
```

## License

Apache-2.0