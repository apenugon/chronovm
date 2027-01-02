# `agent-browser-chronovm-sandbox`

> Milestone Adapter #72 — zero-dependency strict TypeScript microVM sandbox adapter for [vercel-labs/agent-browser](https://github.com/vercel-labs/agent-browser) (★57,211, `@agent-browser/sandbox` contract), backed by **ChronoVM bare-metal AMD Zen 5 Linux 6.12 KVM microVMs**.

> [!IMPORTANT]
> ## Hosted Service Notice
> This adapter is a **thin client for a hosted cloud service**. It ships zero runtime dependencies and runs anywhere Node 22+ runs, but the sandboxes it manages are **not local**: every `create()` / `fork()` boots a real hardware-isolated KVM microVM on ChronoVM's bare-metal AMD EPYC 9R45 Turin fleet, reached over HTTPS at `https://chronovm.com`. You need a ChronoVM API key (free `$5` starter credit, no credit card) and network egress to the ChronoVM Edge API. Nothing is cached or persisted locally — no token files, no dotfiles, no background daemons. If ChronoVM is unreachable, the adapter surfaces typed `ChronoVmAgentBrowserError`s rather than degrading to a local fallback (there is none by design).

Each agent-browser session is a **hardware-isolated `desktop-agent` KVM microVM** with **Chromium pre-installed** — not a container sharing your kernel. Warm browser states are captured as Merkle CoW **snapshots** and forked in **~10 ms**; idle sessions hibernate at **$0/hr** via `sleep()` / `wake()`. Perfect for parallel browser-agent swarms, untrusted scraping, and CI browser automation.

- **Zero runtime dependencies** — Web standards only (native `fetch`, `AbortController`, `TextEncoder`/`TextDecoder`, `btoa`/`atob`), no `@types/node`, no axios, no zod.
- **Strict TypeScript** — `strict: true`, `noUncheckedIndexedAccess`, `noUnusedLocals`, no `any`.
- **Node 22+** native ESM (`node --test` for tests).

## Install

```bash
npm install agent-browser-chronovm-sandbox
```

Set your ChronoVM API key (free $5 starter key at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=agent_browser_adapter), or a zero-signup 24h `$0.25` agent trial via `POST https://chronovm.com/edge/v1/agent/trial`):

```bash
export CHRONOVM_API_KEY=cvm_...
```

## Quickstart

```ts
import { ChronoVmAgentBrowserSandbox } from 'agent-browser-chronovm-sandbox';

// Boot a hardware-isolated desktop-agent microVM with Chromium pre-installed.
// Defaults: template "desktop-agent", 4 vCPUs, 4096 MiB, https://chronovm.com
const sandbox = await ChronoVmAgentBrowserSandbox.create();

// @agent-browser/sandbox contract
const cmd = await sandbox.runCommand('echo', ['hello']);
console.log(cmd.exitCode, await cmd.stdout());

// ChronoVM-native extension: safely shell-quoted agent-browser invocation
const res = await sandbox.runAgentBrowser(['open', 'https://example.com'], {
  session: 'research-1',
  json: true
});
console.log(res.json);

// Binary-safe file IO (always base64 round-trip on the wire)
await sandbox.writeFile('/workspace/notes.txt', 'héllo ✓\n');
console.log(await sandbox.readFileText('/workspace/notes.txt'));

// Merkle CoW snapshot -> fork a warm clone in ~10 ms
const { snapshotId } = await sandbox.snapshot();
const clone = await ChronoVmAgentBrowserSandbox.fork(snapshotId);

// Hibernate at $0/hr while the swarm waits; resume in ms
await clone.sleep();
await clone.wake();

await clone.stop();  // idempotent: 404 = OK
await sandbox.stop();
```

## `@agent-browser/sandbox` contract

The adapter structurally implements the upstream contract verbatim:

```ts
interface SandboxCommand {
  readonly exitCode: number;
  stderr(): Promise<string>;
  stdout(): Promise<string>;
}

interface SandboxSession {
  readonly sandboxId: string;
  runCommand(command: string, args?: readonly string[]): Promise<SandboxCommand>;
  snapshot(): Promise<{ readonly snapshotId: string }>;
  stop(): Promise<void>;
}
```

Plus ChronoVM-native extensions on `ChronoVmAgentBrowserSandbox`:

| Method | Wire call | Notes |
| --- | --- | --- |
| `static create(options?)` | `POST /edge/v1/sandboxes` `{ template, vcpus, mem_mib }` | Defaults: `desktop-agent`, 4 vCPUs, 4096 MiB, `https://chronovm.com` |
| `static fork(snapshotId, options?)` | `POST /edge/v1/sandboxes` `{ template: snapshotId, ... }` | Merkle CoW warm fork (~10 ms) |
| `runAgentBrowser(args, opts?)` | `POST .../exec` `{ command }` | Shell-quoted `agent-browser` build; `session`, `json`, `env`, `cwd` |
| `writeFile(path, content)` | `POST .../exec` | Base64 round-trip, `mkdir -p "$(dirname ...)"`, POSIX single-quoted paths |
| `readFile(path)` / `readFileText(path)` | `POST .../exec` | Base64 round-trip; whitespace stripped before decode |
| `sleep()` / `wake()` | `POST .../sleep` / `.../wake` with `{}` | `$0/hr` idle billing |
| `stop()` | `DELETE /edge/v1/sandboxes/{id}` | 404 = idempotent OK |

## ChronoVM Edge wire rules honored

- **Public sandbox ID precedence:** top-level `vm_id` → `sandbox_id` → `id` FIRST — live Edge puts the public `sbx-...` id in top-level `vm_id`, while `daemon.vm_id` is internally tenant-prefixed and ignored.
- **Exec field is `command`** (never `cmd`), wrapped with the `__AB_CVM_EXIT__:$__rc` exit sentinel; **both** `__AB_CVM_EXIT__` and the daemon's `__CMD_DONE__` sentinels are stripped from clean stdout, and stdout is preferred `daemon.clean_stdout` → `daemon.stdout` → top-level `stdout`.
- **Checkpoint endpoint is SINGULAR:** `POST /edge/v1/sandboxes/{id}/checkpoint` with `{}` → `daemon.ckpt_id` (with top-level fallbacks).
- **Create fields are `vcpus` / `mem_mib`** (not `vcpu` / `memory_mb`).

## Development

```bash
npm run build   # tsc -p tsconfig.json (strict, emits dist/)
npm test        # node --test test/index.test.mjs (mock HTTP server, no live calls)
npm run test:live   # node test/live_e2e.mjs (gated on CHRONOVM_API_KEY)
```

## License

Apache-2.0