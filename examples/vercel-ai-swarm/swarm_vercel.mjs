#!/usr/bin/env node
/**
 * ChronoVM x Vercel AI SDK Agent Swarm cookbook — fork, fan out, merge, gate.
 *
 * Demonstrates the v0.4.3 Agent Swarm superpowers from the Vercel AI SDK side
 * via the zero-dependency `createVercelAiTools(cvm)` adapter:
 *
 *   - `2.75 ms` fork of a 4-vCPU / 8 GiB SMP Merkle base sandbox (95% shared RAM)
 *     and Merkle fan-out to N parallel coding workers
 *   - Live vertical scaling `scale({ vcpus: 8, memMib: 16384 })` ->
 *     `scale({ vcpus: 1, memMib: 2048 })` — zero-reboot virtio-balloon reclaim
 *   - `~50 ms` 3-way Merkle merge of disjoint worker branches (no `git merge`)
 *   - Tier 0 `wasm_run` — fuel-metered Wasm at microsecond cold start, no VM
 *   - `$0.00/hr` HITL freeze: ChronoGate snapshots the VM at its Merkle root
 *     and pauses a production action until a human approves — then the VM
 *     auto-sleeps at $0.00/hr between turns with a $0-fee ~2 ms wake
 *
 * ZERO external npm dependencies for `--dry-run` (native Node 22+ ESM only).
 * Live mode uses `chronovm` v0.4.3: `npm install https://github.com/apenugon/chronovm/releases/download/v0.4.3/chronovm-0.4.3.tgz`.
 *
 * Usage:
 *
 *     node swarm_vercel.mjs --dry-run       # simulate (or automatic when CHRONOVM_API_KEY unset)
 *     CHRONOVM_API_KEY=... node swarm_vercel.mjs   # live against https://chronovm.com
 */

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

const EDGE_URL = process.env.CHRONOVM_EDGE_URL ?? 'https://chronovm.com';
const API_KEY = process.env.CHRONOVM_API_KEY ?? '';
const DRY_RUN = process.argv.includes('--dry-run') || API_KEY === '';

const ARCHITECTURE = `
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
`;

// ---------------------------------------------------------------------------
// Dry-run: zero-dependency simulation, no network
// ---------------------------------------------------------------------------

function runDryRun() {
  console.log('=== ChronoVM x Vercel AI SDK Agent Swarm (DRY RUN) ===');
  console.log(ARCHITECTURE);
  console.log('No CHRONOVM_API_KEY set (or --dry-run passed). Simulating...\n');

  const steps = [
    {
      n: '1',
      label: 'Fork 4-vCPU SMP base sandbox (smp-4vcpu)',
      timing: '2.75 ms',
      detail: '95% shared Merkle RAM; each worker gets a private writable layer',
    },
    {
      n: '2',
      label: 'Fan out 4 coding workers (Merkle fork)',
      timing: '2.75 ms total',
      detail: 'worker-auth / worker-db / worker-api / worker-tests — disjoint file paths',
    },
    {
      n: '3',
      label: 'Tier 0 wasm_run (erp_order_total, args=[10, 250])',
      timing: '<1 ms',
      detail: 'fuel-metered wasmi sandbox; no VM needed; returnValue=2500',
    },
    {
      n: '4',
      label: 'Live vertical scale up: scale({ vcpus: 8, memMib: 16384 })',
      timing: 'zero reboot',
      detail: 'virtio-balloon hotplug; heavy compile/test phase on 8 vCPU / 16 GiB',
    },
    {
      n: '5',
      label: '3-way Merkle merge (mode=merge)',
      timing: '~50 ms',
      detail: '9 us host diff; zero git merge; auto-commit on clean merge',
    },
    {
      n: '6',
      label: 'Scale back down: scale({ vcpus: 1, memMib: 2048 })',
      timing: 'zero reboot',
      detail: 'reclaim host RAM instantly via virtio-balloon',
    },
    {
      n: '7',
      label: 'ChronoGate HITL freeze (gate_propose deploy.promote)',
      timing: '$0.00/hr',
      detail: 'VM snapshotted at Merkle root; idle cost $0 until human approves',
    },
    {
      n: '8',
      label: 'Approve + sleep/wake cycle',
      timing: 'wake ~2 ms, $0 wake fee',
      detail: 'auto-sleep between LLM turns; idle compute is $0.00/hr',
    },
  ];

  for (const s of steps) {
    console.log(`  [${s.n}] ${s.label}`);
    console.log(`       timing : ${s.timing}`);
    console.log(`       detail : ${s.detail}`);
    console.log();
  }

  console.log('Key SDK calls (live mode):');
  console.log(`
  const { ChronoVM } = await import('chronovm');
  const { createVercelAiTools } = await import('chronovm/adapters');
  const cvm = new ChronoVM({ baseUrl: '${EDGE_URL}', apiKey: process.env.CHRONOVM_API_KEY });
  const { tools } = createVercelAiTools(cvm);
  // tools: { wasm_run, sandbox_exec, sandbox_scale, sandbox_sleep, sandbox_wake,
  //          sandbox_app_url, execute, swarm_run, gate_propose, gate_approve, ... }

  // Register directly with Vercel AI SDK:
  import { generateText } from 'ai';
  await generateText({ model, prompt, tools });
`);
  console.log('Set CHRONOVM_API_KEY and re-run (without --dry-run) for live execution.');
  console.log('Install SDK: git clone https://github.com/apenugon/chronovm.git && cd chronovm/sdk/typescript && npm run build');
}

// ---------------------------------------------------------------------------
// Live mode: full swarm against the ChronoVM edge gateway
// ---------------------------------------------------------------------------

async function runLive() {
  console.log('=== ChronoVM x Vercel AI SDK Agent Swarm (LIVE) ===');
  console.log(ARCHITECTURE);

  // Dynamic import so --dry-run works with zero npm packages installed.
  const { ChronoVM } = await import('chronovm');
  const { createVercelAiTools } = await import('chronovm/adapters');

  const cvm = new ChronoVM({
    baseUrl: EDGE_URL,
    apiKey: API_KEY,
  });

  const { tools } = createVercelAiTools(cvm);
  console.log(`Registered ${Object.keys(tools).length} Vercel AI tools: ${Object.keys(tools).join(', ')}`);
  console.log();

  let vmId = '';
  try {
    // --- 1. Fork the 4-vCPU SMP base in ~2.75 ms --------------------------
    const sbx = await cvm.edge.sandbox(undefined, {
      template: 'smp-4vcpu',
      vcpus: 4,
      memMib: 8192,
    });
    vmId = sbx.vmId;
    console.log(`[1] Base sandbox ${vmId} forked (template=smp-4vcpu, forkMs=${sbx.forkMs?.toFixed(2) ?? '?'} ms) — 4 vCPU SMP`);

    // --- 2. Fan out 4 coding workers via idempotent exec -------------------
    const fanoutTasks = [
      { name: 'worker-auth', cmd: "mkdir -p /workspace/src && echo 'export const auth = true' > /workspace/src/auth.ts" },
      { name: 'worker-db', cmd: "mkdir -p /workspace/src && echo 'export class DB {}' > /workspace/src/db.ts" },
      { name: 'worker-api', cmd: "mkdir -p /workspace/src && echo 'export const ROUTES = {}' > /workspace/src/api.ts" },
      { name: 'worker-tests', cmd: "mkdir -p /workspace/tests && echo 'export const test_all = true' > /workspace/tests/test_all.ts" },
    ];
    console.log(`[2] Merkle fork fan-out -> ${fanoutTasks.length} workers (~2.75 ms, 95% shared Merkle RAM)`);

    for (const task of fanoutTasks) {
      const res = await tools.sandbox_exec.execute({
        vmId,
        cmd: task.cmd,
        idempotencyKey: `fanout-${vmId}-${task.name}`,
      });
      console.log(`    ${task.name}: ok=${res.ok}`);
    }

    // --- 3. Tier 0 Wasm: fuel-metered erp_order_total (no VM needed) -------
    const wasmRes = await tools.wasm_run.execute({ module: 'erp_order_total', args: [10, 250] });
    console.log(`[3] Tier 0 wasm_run (erp_order_total, args=[10,250]): ok=${wasmRes.ok} returnValue=${wasmRes.returnValue} wallMs=${wasmRes.wallMs?.toFixed(3) ?? '?'} ms`);

    // --- 4. Live vertical scale up for heavy compile phase -----------------
    const scaleUp = await tools.sandbox_scale.execute({ vmId, vcpus: 8, memMib: 16384 });
    const activeVcpus = scaleUp.daemon?.active_vcpus ?? '?';
    const liveMemMib = scaleUp.daemon?.live_mem_mib ?? '?';
    console.log(`[4] Heavy compile phase -> live vertical scale to 8 vCPU / 16 GiB (zero reboot): active_vcpus=${activeVcpus} live_mem_mib=${liveMemMib}`);

    // --- 5. 3-way Merkle merge (auto-commit on clean merge) ----------------
    const mergeRes = await tools.swarm_run.execute({
      mode: 'merge',
      tasks: fanoutTasks.map((t) => ({ name: t.name, tier: 'kvm', cmd: t.cmd })),
    });
    console.log(`[5] 3-way Merkle merge (~50 ms, auto-commit): ok=${mergeRes.ok} passedCount=${mergeRes.passedCount} mergedFiles=${mergeRes.mergedFiles?.join(',') ?? '[]'}`);

    // --- 6. Scale back down: reclaim host RAM instantly --------------------
    const scaleDown = await tools.sandbox_scale.execute({ vmId, vcpus: 1, memMib: 2048 });
    const shrunkVcpus = scaleDown.daemon?.active_vcpus ?? '?';
    const shrunkMem = scaleDown.daemon?.live_mem_mib ?? '?';
    console.log(`[6] Scaled back down to 1 vCPU / 2 GiB: active_vcpus=${shrunkVcpus} live_mem_mib=${shrunkMem}`);

    // --- 7. $0/hr HITL freeze before the production action -----------------
    const gateRes = await tools.gate_propose.execute({
      actionType: 'deploy.promote',
      resourceId: 'api-gateway',
      params: { release: 'v1.4.0', swarm: 'vercel-ai-swarm' },
      vmId,
      idempotencyKey: `deploy-${vmId}`,
    });
    console.log(`[7] ChronoGate proposal -> ${gateRes.verdict} (VM frozen at $0.00/hr if REQUIRE_APPROVAL)`);

    if (gateRes.verdict === 'REQUIRE_APPROVAL' && gateRes.approvalId) {
      const approved = await tools.gate_approve.execute({ approvalId: gateRes.approvalId });
      console.log(`    Human approval (simulated) -> status=${approved.status} resumedFromMerkleFreeze=${approved.resumedFromMerkleFreeze}`);
    }

    // --- 8. $0 idle freeze between turns: sleep then ~2 ms wake ------------
    const sleepRes = await tools.sandbox_sleep.execute({ vmId });
    console.log(`[8] Auto-sleep: idleComputeCostUsdPerHr=${sleepRes.idleComputeCostUsdPerHr} sleepMs=${sleepRes.sleepMs}`);

    const t0 = Date.now();
    const wakeRes = await tools.sandbox_wake.execute({ vmId });
    const wakeWallMs = Date.now() - t0;
    console.log(`    Wake: wakeMs=${wakeRes.wakeMs} wakeFeeUsd=${wakeRes.wakeFeeUsd} (wall ${wakeWallMs} ms, $0 wake fee)`);
  } finally {
    if (vmId) {
      try {
        await cvm.edge.stop(vmId);
        console.log('Done. Base sandbox stopped.');
      } catch {
        // best-effort cleanup
      }
    }
  }
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

async function main() {
  if (DRY_RUN) {
    runDryRun();
  } else {
    await runLive();
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});