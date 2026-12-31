# ChronoVM Cookbook #19: Mastra WorkspaceSandbox Parallel Swarm

**Zero-Dependency Node 22+ ESM integration of ChronoVM with Mastra's WorkspaceSandbox for parallel agent workflow orchestration on bare-metal AMD Zen 5 KVM microVMs.**

---

## Overview

This cookbook demonstrates:

- **ChronoVMMastraSandbox**: Clean zero-dep adapter implementing Mastra's `WorkspaceSandbox` contract (`start`, `executeCommand`, `writeFile`, `readFile`, `checkpoint`, `fork`, `destroy`)
- **Parallel 3-branch Mastra Workspace fan-out** with deterministic verification
- **Live Merkle CoW checkpoint** (7.44 ms) + parallel child forks (~11.45 ms)
- **$0/hr idle freeze** during LLM waits & human approvals

---

## Verified Zen 5 Metrics

| Benchmark | Latency | Proof Run |
|-----------|---------|-----------|
| **Single TTI** | 12.47 ms (all-time min: 9.76 ms) | [#52926065715](https://github.com/apenugon/chronovm/actions/runs/52926065715) |
| **10x concurrent burst** | 29.98 ms | [#52926671722](https://github.com/apenugon/chronovm/actions/runs/52926671722) |
| **Checkpoint + fork** | 7.44 ms + 11.45 ms (Merkle CoW) | Both runs above |
| **32-vCPU SMP burst** | 42.59 ms | [#52926065715](https://github.com/apenugon/chronovm/actions/runs/52926065715) |
| **SQLite fsync** | 1.23 ms / 162,601 commits/s | [#52926671722](https://github.com/apenugon/chronovm/actions/runs/52926671722) |
| **Cost** | $0.015/hr active / $0/hr idle freeze | — |

---

## Quickstart

### Dry Run (Zero API Calls)

```bash
# Human-readable output
node swarm_mastra.mjs --dry-run

# JSON output
node swarm_mastra.mjs --dry-run --json
```

### Live Run (Requires `CHRONOVM_API_KEY`)

```bash
export CHRONOVM_API_KEY="cvm_live_..."
node swarm_mastra.mjs
```

---

## Install TypeScript SDK

```bash
npm install https://github.com/apenugon/chronovm/releases/download/v0.4.6/chronovm-0.4.6.tgz
```

Use in Mastra agent workflows:

```ts
import { ChronoVMSandbox } from 'chronovm/adapters';

const sandbox = new ChronoVMSandbox({
  id: 'mastra-swarm-worker',
  apiKey: process.env.CHRONOVM_API_KEY,
  baseUrl: 'https://chronovm.com',
  template: 'base',
  cpus: 4,
  memMib: 8192,
});

await sandbox.start();
const result = await sandbox.executeCommand('npx vitest');
await sandbox.stop();
```

---

## WorkspaceSandbox Method Mapping

| Mastra Method | ChronoVM API Call | Description |
|---------------|-------------------|-------------|
| `start()` | `POST /edge/v1/sandboxes` with `{vcpus, memory_mb}` or `{template}` | Create VM or fork from checkpoint |
| `executeCommand(cmd)` | `POST /edge/v1/sandboxes/{vm_id}/exec` with `{cmd}` | Run shell command; stdout = `resp.daemon?.clean_stdout ?? resp.stdout` |
| `writeFile(path, content)` | `executeCommand` with `printf > path` | Write file via shell redirect |
| `readFile(path)` | `executeCommand('cat path')` | Read file contents |
| `checkpoint(ckpt_id)` | `POST /edge/v1/sandboxes/{vm_id}/checkpoint` with `{ckpt_id}` | Snapshot VM state (~7.44 ms) |
| `fork(ckpt_id)` | `POST /edge/v1/sandboxes` with `{template: ckpt_id}` | Fork from checkpoint (~11.45 ms) |
| `destroy()` | `DELETE /edge/v1/sandboxes/{vm_id}` | Delete VM and release resources |

---

## Architecture

```
┌─────────────────────────────────────────────────────────────────┐
│                     Mastra Agent Workflow                       │
├─────────────────────────────────────────────────────────────────┤
│  (1) Parent Sandbox creates checkpoint 'mastra-swarm-base'      │
│      (7.44 ms Merkle CoW snapshot)                              │
└────────────────────────┬────────────────────────────────────────┘
                         │
                         ↓
         ┌───────────────┼───────────────┐
         │               │               │
         ↓               ↓               ↓
    ┌─────────┐     ┌─────────┐     ┌─────────┐
    │ Branch 1│     │ Branch 2│     │ Branch 3│
    │  (fork) │     │  (fork) │     │  (fork) │
    │ build   │     │  tests  │     │ deploy  │
    └────┬────┘     └────┬────┘     └────┬────┘
         │               │               │
         └───────────────┼───────────────┘
                         ↓
              Deterministic Verification
                (all 3 PASS)
```

---

## Why ChronoVM for Mastra

- **Sub-12.5 ms cold-start TTI**: Fork warm `node_modules` snapshots for parallel test/deploy builds
- **$0/hr idle freeze**: Sandbox pauses during LLM waits or human approvals (zero compute cost)
- **Live zero-reboot scaling**: Up to 32 vCPU / 64 GiB for `tsc`, `vitest`, Next.js builds (42.59 ms SMP burst)
- **50 ms host-side 3-way merge**: Deterministic reconciliation of parallel TypeScript edits (no Git conflicts)
- **Public verified proof**: Microsoft GitHub-hosted runs #52926065715 & #52926671722

---

## Zero Dependencies

This cookbook uses **only Node 22+ native APIs** (`fetch`, ESM modules):

- No npm packages required for the dry-run demo
- Live mode calls ChronoVM Edge REST API directly
- Clean JSDoc types on all functions for IDE IntelliSense

Use the TypeScript SDK (`chronovm/adapters`) when integrating into a Mastra app for type-safe agent workflows.

---

## Founding Swarm Partners

**Claim $500 free Pro credit** (32 VMs, up to 32 vCPU / 64 GiB live SMP + Blackwell GPU, $150/mo credit):

**[https://chronovm.com/partners](https://chronovm.com/partners)**

Free for builders, researchers, and creators running parallel agent swarms.

---

## Links

- **ChronoVM SDK v0.4.5**: [Download](https://github.com/apenugon/chronovm/releases/download/v0.4.6/chronovm-0.4.6.tgz)
- **ChronoVM Edge Docs**: [chronovm.com/docs](https://chronovm.com/docs)
- **Pro Plan ($149/mo)**: [chronovm.com/pro](https://chronovm.com/pro)
- **GitHub**: [github.com/apenugon/chronovm](https://github.com/apenugon/chronovm)
- **MCP Registry**: `io.github.apenugon/chronovm` (`https://chronovm.com/mcp`)
