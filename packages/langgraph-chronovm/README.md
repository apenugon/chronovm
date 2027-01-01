# `langgraph-chronovm` — LangGraph.js adapter for ChronoVM KVM microVMs

Zero-dependency, strict TypeScript adapter for **[LangGraph.js](https://github.com/langchain-ai/langgraphjs)** backed by **[ChronoVM](https://chronovm.com)** bare-metal AMD Zen 5 Linux 6.12 KVM microVMs (Merkle CoW snapshot/fork & $0/hr sleep/wake).

- **Zero third-party runtime dependencies.** Standard Web APIs only (`fetch`, `TextEncoder`, `TextDecoder`, `btoa`, `atob`) — runs unchanged on Node 22+, Bun, Deno, and Cloudflare Workers. No Node-only `Buffer`, no untyped globals.
- **Structural typing, no peer-dep required.** Tool definitions match the `ToolNode` / `DynamicStructuredTool` shape (`name`, `description`, `schema`, `invoke`) without importing `@langchain/core`.
- **Swarm fan-out helper** for LangGraph.js `Send()`: one checkpoint → N parallel isolated Merkle CoW forks → concurrent branch execution → typed results → idempotent `finally` cleanup.
- **Free `$5` starter key (no card):** [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=npm_langgraph_chronovm).

## Install

```sh
npm install langgraph-chronovm
```

## Tools for `ToolNode`

`createChronoVMLangGraphTools(config)` returns 7 typed tool definitions:

| Tool | Purpose |
| --- | --- |
| `chronovm_create_sandbox` | Boot a persistent KVM microVM, returns `{ vmId }` |
| `chronovm_exec` | Run a shell command, returns typed `{ exitCode, stdout, stderr }` |
| `chronovm_checkpoint` | Capture a Merkle CoW full-RAM + disk checkpoint |
| `chronovm_fork_swarm` | Checkpoint once, fork N isolated microVMs for swarm fan-out |
| `chronovm_sleep` | $0/hr idle sleep with state preserved |
| `chronovm_wake` | Instant resume from sleep |
| `chronovm_delete_sandbox` | Destroy a microVM (idempotent — 404 is OK) |

```ts
import { ToolNode } from "@langchain/langgraph/prebuilt";
import { createChronoVMLangGraphTools } from "langgraph-chronovm";

const tools = createChronoVMLangGraphTools({
  apiKey: process.env.CHRONOVM_API_KEY,
  template: "coding-agent",
});

const toolNode = new ToolNode(tools as never); // structurally compatible
```

Exec results are returned as typed objects; the ChronoVM trailing `__CMD_DONE__:<code>` sentinel is stripped from stdout automatically. Error messages never leak request bodies or env secrets.

## Swarm branch runner (`Send()` fan-out)

`createSwarmBranchRunner(config)` checkpoints the base VM **once**, forks N isolated microVMs **in parallel**, executes each branch task **concurrently**, collects typed results, and deletes all forked VMs **idempotently in `finally {}`**:

```ts
import { Send } from "@langchain/langgraph";
import { createSwarmBranchRunner } from "langgraph-chronovm";

const runner = createSwarmBranchRunner({ apiKey: process.env.CHRONOVM_API_KEY });

const results = await runner.run({
  baseVmId: "sbx-base",
  branches: [
    { branchId: "alpha", cmd: "make test", timeoutSecs: 300 },
    { branchId: "beta", cmd: "make bench" },
    {
      branchId: "gamma",
      cmd: "make lint",
      mapResult: (exec) => ({ passed: exec.exitCode === 0 }),
    },
  ],
  // cleanup defaults to true: forks are deleted even when a branch fails
});
// => [{ branchId, vmId, exec: { exitCode, stdout, stderr }, output }, ...]
```

If any branch fails, an aggregated `ChronoVMLangGraphError` (status 500) is thrown — but the `finally` cleanup has already reclaimed every forked microVM.

## Configuration

| Option | Default | Description |
| --- | --- | --- |
| `apiKey` | `process.env.CHRONOVM_API_KEY` | ChronoVM API key (`cvm_...`) |
| `baseUrl` | `https://chronovm.com` | ChronoVM Edge REST base URL |
| `template` | `base` | Template or checkpoint ID |
| `vcpus` | `1` | vCPUs (1..32) |
| `memoryMb` | `2048` | RAM in MiB (256..65536) |
| `timeoutMs` | `30000` | HTTP timeout |
| `fetchImpl` | `globalThis.fetch` | Custom fetch (tests / edge runtimes) |

## Build & test

```sh
npm run build   # tsc -p tsconfig.json (strict, ES2022, NodeNext)
npm test        # node --test test/*.test.mjs (mocked fetch only — no live API calls)
```

## License

Apache-2.0