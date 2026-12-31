import test from 'node:test';
import assert from 'node:assert/strict';
import { ChronoVMSandboxClient, createOpenAIAgentsTools } from '../dist/index.js';

function makeMockFetch() {
  const calls = [];
  const fetchImpl = async (url, init = {}) => {
    calls.push({ url: String(url), method: init.method });
    const u = String(url);
    if (u.endsWith('/edge/v1/sandboxes') && init.method === 'POST') {
      return new Response(JSON.stringify({ ok: true, vm_id: 'vm-oai-1' }), { status: 200 });
    }
    if (u.endsWith('/exec')) {
      const body = JSON.parse(init.body);
      const isRead = String(body.cmd).startsWith('base64 -w 0');
      const stdout = isRead ? Buffer.from('hello oai', 'utf8').toString('base64') : `ok:${body.cmd}\n`;
      return new Response(
        JSON.stringify({ ok: true, daemon: { ok: true, clean_stdout: stdout, stderr: '', exit_code: 0, elapsed_ms: 4.5 } }),
        { status: 200 },
      );
    }
    return new Response(JSON.stringify({ ok: true }), { status: 200 });
  };
  return { calls, fetchImpl };
}

test('createOpenAIAgentsTools exposes 7 strict FunctionTools and invokes cleanly', async () => {
  const { calls, fetchImpl } = makeMockFetch();
  const tools = createOpenAIAgentsTools({ apiKey: 'cvm_test', fetchImpl });
  assert.equal(tools.length, 7);
  for (const t of tools) {
    assert.equal(t.type, 'function');
    assert.equal(t.strict, true);
  }
  const runTool = tools.find((t) => t.name === 'chronovm_run_code');
  const raw = await runTool.invoke({}, JSON.stringify({ cmd: 'echo hi', cpus: null, mem_mib: null }));
  const parsed = JSON.parse(raw);
  assert.equal(parsed.ok, true);
  assert.equal(parsed.stdout, 'ok:echo hi\n');
  assert.equal(calls.some((c) => c.method === 'DELETE'), true);
});

test('ChronoVMSandboxClient file I/O & lifecycle work cleanly', async () => {
  const { fetchImpl } = makeMockFetch();
  const client = new ChronoVMSandboxClient({ apiKey: 'cvm_test', fetchImpl });
  const vm = await client.create({ cpus: 4, memMib: 4096 });
  assert.equal(vm.vmId, 'vm-oai-1');
  await client.writeFile(vm.vmId, '/workspace/a.txt', 'hello oai');
  const text = await client.readFile(vm.vmId, '/workspace/a.txt');
  assert.equal(text, 'hello oai');
  await client.scale(vm.vmId, { cpus: 8 });
  await client.sleep(vm.vmId);
  await client.wake(vm.vmId);
  await client.delete(vm.vmId);
});
