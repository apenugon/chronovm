import test from 'node:test';
import assert from 'node:assert/strict';
import { createLlamaIndexChronoVMTools } from '../dist/index.js';

function makeMockFetch() {
  const calls = [];
  const fetchImpl = async (url, init = {}) => {
    calls.push({ url: String(url), method: init.method });
    const u = String(url);
    if (u.endsWith('/edge/v1/sandboxes') && init.method === 'POST') {
      return new Response(JSON.stringify({ ok: true, vm_id: 'vm-lijs-1' }), { status: 200 });
    }
    if (u.endsWith('/exec')) {
      const body = JSON.parse(init.body);
      return new Response(
        JSON.stringify({ ok: true, daemon: { ok: true, clean_stdout: `out:${body.cmd}\n`, stderr: '', exit_code: 0, elapsed_ms: 4.1 } }),
        { status: 200 },
      );
    }
    return new Response(JSON.stringify({ ok: true }), { status: 200 });
  };
  return { calls, fetchImpl };
}

test('createLlamaIndexChronoVMTools exposes 6 BaseTool objects and runs one-shot exec with cleanup', async () => {
  const { calls, fetchImpl } = makeMockFetch();
  const tools = createLlamaIndexChronoVMTools({ apiKey: 'cvm_test', fetchImpl });
  assert.equal(tools.length, 6);
  const runTool = tools.find((t) => t.metadata.name === 'chronovm_run_code');
  const raw = await runTool.call({ cmd: 'echo llamaindex' });
  const parsed = JSON.parse(raw);
  assert.equal(parsed.ok, true);
  assert.equal(parsed.stdout, 'out:echo llamaindex\n');
  assert.equal(calls.some((c) => c.method === 'DELETE'), true);
});

test('createLlamaIndexChronoVMTools rejects missing apiKey', async () => {
  const tools = createLlamaIndexChronoVMTools({ apiKey: '' });
  await assert.rejects(() => tools[0].call({ cmd: 'true' }), /ChronoVM API key required/);
});
