import test from 'node:test';
import assert from 'node:assert/strict';
import { ChronoVMSandbox, createLangChainChronoVMTools } from '../dist/index.js';

function makeMockFetch() {
  const calls = [];
  const fetchImpl = async (url, init = {}) => {
    calls.push({ url: String(url), method: init.method });
    const u = String(url);
    if (u.endsWith('/edge/v1/sandboxes') && init.method === 'POST') {
      return new Response(JSON.stringify({ ok: true, vm_id: 'vm-lcjs-1' }), { status: 200 });
    }
    if (u.endsWith('/exec')) {
      const body = JSON.parse(init.body);
      const isRead = String(body.cmd).startsWith('base64 -w 0');
      const stdout = isRead ? Buffer.from('hello lcjs', 'utf8').toString('base64') : `ok:${body.cmd}\n`;
      return new Response(
        JSON.stringify({ ok: true, daemon: { ok: true, clean_stdout: stdout, stderr: '', exit_code: 0, elapsed_ms: 4.8 } }),
        { status: 200 },
      );
    }
    return new Response(JSON.stringify({ ok: true }), { status: 200 });
  };
  return { calls, fetchImpl };
}

test('ChronoVMSandbox full lifecycle, file I/O, scale, sleep/wake & close', async () => {
  const { calls, fetchImpl } = makeMockFetch();
  const sb = await ChronoVMSandbox.create({ apiKey: 'cvm_test', cpus: 4, memMib: 4096, fetchImpl });
  assert.equal(sb.id, 'vm-lcjs-1');
  const res = await sb.execute('echo ok');
  assert.equal(res.exitCode, 0);
  await sb.writeFile('/workspace/a.txt', 'hello lcjs');
  assert.equal(await sb.readFile('/workspace/a.txt'), 'hello lcjs');
  await sb.scale({ cpus: 8 });
  await sb.sleep();
  await sb.wake();
  await sb.close();
  assert.equal(calls.at(-1).method, 'DELETE');
});

test('createLangChainChronoVMTools invokes run_code and cleans up', async () => {
  const { calls, fetchImpl } = makeMockFetch();
  const tools = createLangChainChronoVMTools({ apiKey: 'cvm_test', fetchImpl });
  assert.equal(tools.length, 4);
  const raw = await tools[0].invoke({ cmd: 'echo lc' });
  const parsed = JSON.parse(raw);
  assert.equal(parsed.ok, true);
  assert.equal(calls.some((c) => c.method === 'DELETE'), true);
});
