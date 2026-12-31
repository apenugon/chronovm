import test from 'node:test';
import assert from 'node:assert/strict';
import { createChronoVMTools } from '../dist/index.js';

function makeMockFetch() {
  const calls = [];
  const fetchImpl = async (url, init = {}) => {
    calls.push({ url: String(url), method: init.method });
    const u = String(url);
    if (u.endsWith('/edge/v1/sandboxes') && init.method === 'POST') {
      return new Response(JSON.stringify({ ok: true, vm_id: 'vm-aisdk-1' }), { status: 200 });
    }
    if (u.endsWith('/exec')) {
      const body = JSON.parse(init.body);
      return new Response(
        JSON.stringify({ ok: true, daemon: { ok: true, clean_stdout: `out:${body.cmd}\n`, stderr: '', exit_code: 0, elapsed_ms: 5.1 } }),
        { status: 200 },
      );
    }
    return new Response(JSON.stringify({ ok: true }), { status: 200 });
  };
  return { calls, fetchImpl };
}

test('createChronoVMTools exposes 7 Vercel AI SDK tools and executes lifecycle cleanly', async () => {
  const { calls, fetchImpl } = makeMockFetch();
  const tools = createChronoVMTools({ apiKey: 'cvm_test', fetchImpl });
  assert.equal(Object.keys(tools).length, 7);

  const runRes = await tools.chronovm_run_code.execute({ cmd: 'echo ok' });
  assert.equal(runRes.ok, true);
  assert.equal(runRes.stdout, 'out:echo ok\n');
  assert.equal(calls.some((c) => c.method === 'DELETE'), true);

  const created = await tools.chronovm_create_sandbox.execute({ cpus: 4, mem_mib: 4096 });
  assert.equal(created.vm_id, 'vm-aisdk-1');
  await tools.chronovm_scale.execute({ vm_id: 'vm-aisdk-1', cpus: 8 });
  await tools.chronovm_sleep.execute({ vm_id: 'vm-aisdk-1' });
  await tools.chronovm_wake.execute({ vm_id: 'vm-aisdk-1' });
  await tools.chronovm_delete_sandbox.execute({ vm_id: 'vm-aisdk-1' });
});

test('createChronoVMTools requires apiKey', async () => {
  const tools = createChronoVMTools({ apiKey: '' });
  await assert.rejects(() => tools.chronovm_run_code.execute({ cmd: 'true' }), /ChronoVM API key required/);
});
