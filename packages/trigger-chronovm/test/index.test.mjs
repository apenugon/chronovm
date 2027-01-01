import test from 'node:test';
import assert from 'node:assert/strict';
import { ChronoVMTaskSandbox, runInChronoVM } from '../dist/index.js';

function makeMockFetch() {
  const calls = [];
  const fetchImpl = async (url, init = {}) => {
    calls.push({ url: String(url), method: init.method });
    const u = String(url);
    if (u.endsWith('/edge/v1/sandboxes') && init.method === 'POST') {
      return new Response(JSON.stringify({ ok: true, vm_id: 'vm-trig-1' }), { status: 200 });
    }
    if (u.endsWith('/exec')) {
      const body = JSON.parse(init.body);
      const isRead = String(body.cmd).startsWith('base64 -w 0');
      const stdout = isRead ? Buffer.from('durable-ok', 'utf8').toString('base64') : `ok:${body.cmd}\n`;
      return new Response(
        JSON.stringify({ ok: true, daemon: { ok: true, clean_stdout: stdout, stderr: '', exit_code: 0, elapsed_ms: 4.4 } }),
        { status: 200 },
      );
    }
    return new Response(JSON.stringify({ ok: true }), { status: 200 });
  };
  return { calls, fetchImpl };
}

test('runInChronoVM runs one-shot task command and destroys microVM', async () => {
  const { calls, fetchImpl } = makeMockFetch();
  const res = await runInChronoVM('echo hi', { apiKey: 'cvm_test', fetchImpl });
  assert.equal(res.ok, true);
  assert.equal(res.stdout, 'ok:echo hi\n');
  assert.equal(calls.some((c) => c.method === 'DELETE'), true);
});

test('ChronoVMTaskSandbox supports attach, file I/O, sleep/wake & scale across steps', async () => {
  const { calls, fetchImpl } = makeMockFetch();
  const sb = await ChronoVMTaskSandbox.create({ apiKey: 'cvm_test', fetchImpl });
  await sb.writeFile('/workspace/step.txt', 'durable-ok');
  await sb.sleep();

  const resumed = ChronoVMTaskSandbox.attach(sb.vmId, { apiKey: 'cvm_test', fetchImpl });
  await resumed.wake();
  assert.equal(await resumed.readFile('/workspace/step.txt'), 'durable-ok');
  await resumed.scale({ cpus: 8, memMib: 8192 });
  await resumed.destroy();
  assert.equal(calls.at(-1).method, 'DELETE');
});
