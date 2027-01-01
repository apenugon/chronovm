# Vercel AI SDK Agent Swarm: 2.75 ms Merkle Fork Fan-out + 50 ms 3-Way Merge + $0/hr HITL Freeze

A production-grade, zero-dependency TypeScript/Node ESM cookbook showing how a **Vercel AI SDK tool-calling agent** (`generateText` / `streamText`) drives a ChronoVM Agent Swarm through the `createVercelAiTools(cvm)` adapter:

1. **`2.75 ms`** fork of a **4-vCPU / 8 GiB SMP Merkle** base sandbox (95% shared RAM) — fan out to N parallel coding workers in the same `2.75 ms` budget.
2. **Tier 0 `wasm_run`** — fuel-metered ChronoWasm at microsecond cold start, no VM needed (builtin modules: `erp_order_total`, `material_shortage`, `json_echo_isolate`, ...).
3. Live **vertical scaling** (`scale({ vcpus: 8, memMib: 16384 })`) when an agent hits a heavy compile/test phase — zero reboot — then back down with `scale({ vcpus: 1, memMib: 2048 })`.
4. **`~50 ms` 3-way Merkle merge** of disjoint worker branches (9 µs host diff, zero `git merge`), auto-commit on clean merge via the `swarm_run` tool (`mode: 'merge'`).
5. **`$0.00/hr` HITL freeze**: ChronoGate snapshots the VM at its Merkle root and pauses a production action until a human approves or rejects — plus **$0 idle sleep / ~2 ms $0-fee wake** between LLM turns.

## Install

One-line install (zero runtime dependencies, Node ≥ 22):

```bash
git clone https://github.com/apenugon/chronovm.git && cd chronovm/sdk/typescript && npm run build
```

…or wire the MCP server into any MCP-capable agent stack in one line:

```
https://chronovm.com/mcp
```

## Run

```bash
export CHRONOVM_API_KEY="your-key-from-chronovm.com/studio"
node swarm_vercel.mjs            # live execution against https://chronovm.com

# No API key? No problem — dry-run is automatic (or force it):
node swarm_vercel.mjs --dry-run  # zero npm dependencies required
```

The script prints wall-clock timing for every swarm superpower: fork (`forkMs` from the server), fan-out exec, Wasm fast path, live scale up/down (`daemon.active_vcpus` / `daemon.live_mem_mib`), merge result, gate verdict, and sleep/wake latency.

## Architecture

```
  Vercel AI SDK (generateText / streamText tool loop)
      |  createVercelAiTools(cvm).tools -> wasm_run / sandbox_exec /
      |                                  sandbox_scale / swarm_run /
      |                                  gate_propose / gate_approve
      v
  createVercelAiTools(cvm)  -----------------> ChronoVM edge gateway (v0.4)
      |                                            |
      |   Track A: 2.75 ms 4-vCPU SMP Merkle fork  |
      |            fan-out to 4 coding workers     |
      |   Track B: ~50 ms 3-way Merkle merge       |
      |            (auto-commit on clean merge)    |
      |   Track C: ChronoGate HITL freeze          |
      |            ($0/hr Merkle snapshot until    |
      |             human approves / rejects)      |
      v
  Swarm results -> back into the Vercel AI SDK conversation
```

The Vercel side never touches the VMM: `createVercelAiTools(cvm)` returns plain `{ name, description, parameters, execute }` tool descriptors that drop straight into `generateText({ tools })`, route each call to the correct Track A/B/C endpoint, and every VM sleeps at **$0.00/hr** between LLM turns with a **$0 wake fee** (~2 ms resume).

## Key SDK calls used

```ts
import { ChronoVM } from 'chronovm';
import { createVercelAiTools } from 'chronovm/adapters';
import { generateText } from 'ai';

const cvm = new ChronoVM({ baseUrl: 'https://chronovm.com', apiKey: process.env.CHRONOVM_API_KEY });
const { tools } = createVercelAiTools(cvm);  // Vercel AI SDK tool bundle

// 1. Fork + 2.75 ms Merkle fan-out
const sbx = await cvm.edge.sandbox(undefined, { template: 'smp-4vcpu', vcpus: 4, memMib: 8192 });

// 2. Tier 0 Wasm fast path (no VM)
await tools.wasm_run.execute({ module: 'erp_order_total', args: [10, 250] });

// 3. Live vertical scaling (zero reboot)
await tools.sandbox_scale.execute({ vmId: sbx.vmId, vcpus: 8, memMib: 16384 });
await tools.sandbox_scale.execute({ vmId: sbx.vmId, vcpus: 1, memMib: 2048 });

// 4. 50 ms 3-way Merkle merge
await tools.swarm_run.execute({ mode: 'merge', tasks: [{ name: 'w', tier: 'kvm', cmd: '...' }] });

// 5. $0/hr HITL freeze, then approve + auto-sleep
const gate = await tools.gate_propose.execute({ actionType: 'deploy.promote', vmId: sbx.vmId });
if (gate.verdict === 'REQUIRE_APPROVAL') await tools.gate_approve.execute({ approvalId: gate.approvalId });
await tools.sandbox_sleep.execute({ vmId: sbx.vmId });

// Or hand the whole bundle to the model:
await generateText({ model, prompt, tools });
```

---

Start free with `$5` credit (no card) via 1-click GitHub OAuth at https://chronovm.com/studio?tab=billing&mode=register, scale to 8 concurrent VMs on **Builder (`$29/mo` with `$30` credit)** at https://chronovm.com/builder, or unlock 32 concurrent sandboxes, **up to 32 vCPU / 64 GiB live SMP** on bare-metal AMD Zen 5, and Blackwell GPU teleport on **Pro (`$149/mo` with `$150` credit)** at https://chronovm.com/pro.