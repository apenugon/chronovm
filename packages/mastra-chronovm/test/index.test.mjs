import test from 'node:test';
import assert from 'node:assert/strict';
import { ChronoVMSandbox, createChronoVMSandbox } from '../dist/index.js';

function makeMockFetch() {
  const calls = [];
  const fetchImpl = async (url, init = {}) => {
    calls.push({ url: String(url), method: init.method, body: init.body ? JSON.parse(init.body) : null });
    const u = String(url);
    if (u.endsWith('/edge/v1/sandboxes') && init.method === 'POST') {
      return new Response(JSON.stringify({ ok: true, vm_id: 'vm-mastra-1' }), { status: 200 });
    }
    if (u.endsWith('/exec') && init.method === 'POST') {
      const body = JSON.parse(init.body);
      const isRead = String(body.cmd).startsWith('base64 -w 0');
      const stdout = isRead ? Buffer.from('hello mastra', 'utf8').toString('base64') : `ok:${body.cmd}\n`;
      return new Response(
        JSON.stringify({ ok: true, daemon: { ok: true, clean_stdout: stdout, stderr: '', exit_code: 0, elapsed_ms: 4.2 } }),
        { status: 200 },
      );
    }
    if (u.endsWith('/scale') || u.endsWith('/sleep') || u.endsWith('/wake')) {
      return new Response(JSON.stringify({ ok: true }), { status: 200 });
    }
    if (init.method === 'DELETE') {
      return new Response(JSON.stringify({ ok: true }), { status: 200 });
    }
    return new Response('not found', { status: 404 });
  };
  return { calls, fetchImpl };
}

test('ChronoVMSandbox full lifecycle, file I/O, scale, sleep/wake & destroy', async () => {
  const { calls, fetchImpl } = makeMockFetch();
  const sb = createChronoVMSandbox({ id: 'test-1', apiKey: 'cvm_test', fetchImpl });
  assert.equal(sb.status, 'stopped');
  await sb.start();
  assert.equal(sb.status, 'running');
  assert.equal(sb.vmId, 'vm-mastra-1');

  const execRes = await sb.executeCommand('echo', ['hi world'], { cwd: '/workspace', env: { FOO: 'bar' } });
  assert.equal(execRes.success, true);
  assert.equal(execRes.exitCode, 0);
  assert.match(execRes.stdout, /export FOO='bar'/);

  await sb.writeFile('/workspace/hello.txt', 'hello mastra');
  const content = await sb.readFile('/workspace/hello.txt');
  assert.equal(content, 'hello mastra');

  await sb.scale({ cpus: 8, memMib: 8192 });
  assert.equal(sb.getInfo().cpus, 8);

  await sb.sleep();
  assert.equal(sb.status, 'sleeping');
  await sb.wake();
  assert.equal(sb.status, 'running');

  await sb.destroy();
  assert.equal(sb.status, 'stopped');
  assert.equal(sb.vmId, null);
  assert.equal(calls.at(-1).method, 'DELETE');
});

test('ChronoVMSandbox throws clear error without apiKey', async () => {
  const sb = new ChronoVMSandbox({ apiKey: '' });
  await assert.rejects(() => sb.start(), /ChronoVM API key required/);
});
