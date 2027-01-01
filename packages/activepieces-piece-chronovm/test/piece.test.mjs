import { test } from 'node:test';
import assert from 'node:assert/strict';

// Node 24 ships native TypeScript type stripping, so the .ts source is
// imported directly with zero build step.
const {
  chronovm,
  chronovmAuth,
  runCodeAction,
  createSandboxAction,
  execCommandAction,
  checkpointAndForkAction,
  manageSandboxAction,
  ChronoVMClient,
  stripCmdDone,
  CHRONOVM_DEFAULT_BASE_URL,
  Property,
  createPiece,
  createAction,
} = await import('../src/index.ts');

/**
 * Minimal mock fetch. `routes` maps "METHOD /pathname" to either a JSON body
 * object (optionally with `__status`) or a handler function. Every call is
 * recorded in `calls`.
 */
function mockFetch(routes) {
  const calls = [];
  const fn = async (url, init) => {
    const method = init?.method ?? 'GET';
    const body = init?.body !== undefined ? JSON.parse(init.body) : null;
    calls.push({ url, method, body, headers: init?.headers ?? {} });
    const key = `${method} ${new URL(url).pathname}`;
    const handler = routes[key];
    const resolved = typeof handler === 'function' ? await handler({ url, method, body }) : handler;
    if (resolved === undefined) {
      return new Response(JSON.stringify({}), { status: 200, headers: { 'content-type': 'application/json' } });
    }
    const status = resolved.__status ?? 200;
    const payload = { ...resolved };
    delete payload.__status;
    return new Response(JSON.stringify(payload), { status, headers: { 'content-type': 'application/json' } });
  };
  return { fn, calls };
}

const API_KEY = 'cvm_test_key_abc123';

/** Props that route an action's internal client through the mock fetch. */
const props = (mock, extra = {}) => ({
  __chronovm_api_key: API_KEY,
  __chronovm_fetch: mock.fn,
  ...extra,
});

test('piece definition: 5 actions with expected names and SecretText auth', () => {
  assert.equal(chronovm.displayName, 'ChronoVM');
  assert.equal(chronovm.auth.__pieceAuthType, 'SECRET_TEXT');
  assert.equal(chronovm.auth.authProperty.displayName, 'API Key');
  assert.equal(chronovm.auth.authProperty.required, true);
  const names = chronovm.actions.map((a) => a.name);
  assert.deepEqual(names, [
    'run_code',
    'create_sandbox',
    'exec_command',
    'checkpoint_and_fork',
    'manage_sandbox',
  ]);
  for (const action of chronovm.actions) {
    assert.ok(action.displayName.length > 0);
    assert.ok(action.description.length > 0);
    assert.equal(typeof action.run, 'function');
  }
});

test('auth validate: empty key rejected, non-empty accepted', async () => {
  const empty = await chronovmAuth.authProperty.validate({ auth: { type: 'secret_text', secret_text: '' } });
  assert.equal(empty.valid, false);
  const ok = await chronovmAuth.authProperty.validate({ auth: { type: 'secret_text', secret_text: 'cvm_x' } });
  assert.equal(ok.valid, true);
});

test('stripCmdDone: strips trailing __CMD_DONE__:<rc> sentinel and parses exit code', () => {
  assert.deepEqual(stripCmdDone('__CMD_DONE__:0\nHello World'), { clean: '__CMD_DONE__:0\nHello World', exitCode: null });
  // The daemon appends the sentinel AFTER output, so it is at the end:
  assert.deepEqual(stripCmdDone('Hello World\n__CMD_DONE__:0'), { clean: 'Hello World', exitCode: 0 });
  assert.deepEqual(stripCmdDone('boom\n__CMD_DONE__:127'), { clean: 'boom', exitCode: 127 });
  assert.deepEqual(stripCmdDone('plain output'), { clean: 'plain output', exitCode: null });
});

test('ChronoVMClient.createSandbox: POST /edge/v1/sandboxes, parses vm_id + daemon.merkle_root', async () => {
  const { fn, calls } = mockFetch({
    'POST /edge/v1/sandboxes': {
      vm_id: 'sbx-123',
      tenant_daemon_boot_ms: 11.4,
      daemon: { merkle_root: 'ab12' },
    },
  });
  const client = new ChronoVMClient({ apiKey: API_KEY, fetchFn: fn });
  const sandbox = await client.createSandbox({ template: 'dev-box', vmId: 'sbx-123', vcpus: 4 });
  assert.equal(sandbox.vmId, 'sbx-123');
  assert.equal(sandbox.merkleRoot, 'ab12');
  assert.equal(sandbox.forkMs, 11.4);
  assert.equal(calls.length, 1);
  assert.equal(calls[0].method, 'POST');
  assert.equal(calls[0].url, `${CHRONOVM_DEFAULT_BASE_URL}/edge/v1/sandboxes`);
  assert.equal(calls[0].body.template, 'dev-box');
  assert.equal(calls[0].body.vcpus, 4);
  assert.equal(calls[0].headers.Authorization, `Bearer ${API_KEY}`);
});

test('ChronoVMClient.createSandbox: falls back to `id` when vm_id absent', async () => {
  const { fn } = mockFetch({ 'POST /edge/v1/sandboxes': { id: 'vm-from-id-field' } });
  const client = new ChronoVMClient({ apiKey: API_KEY, fetchFn: fn });
  const sandbox = await client.createSandbox();
  assert.equal(sandbox.vmId, 'vm-from-id-field');
});

test('ChronoVMClient.exec: parses daemon.stdout + daemon.ckpt_id, strips sentinel', async () => {
  const { fn, calls } = mockFetch({
    'POST /edge/v1/sandboxes/sbx-1/exec': {
      ok: true,
      vm_id: 'sbx-1',
      daemon: { stdout: 'total 0\n__CMD_DONE__:0', ckpt_id: 'ckpt_9f3' },
    },
  });
  const client = new ChronoVMClient({ apiKey: API_KEY, fetchFn: fn });
  const result = await client.exec('sbx-1', { cmd: 'ls', idempotencyKey: 'k1' });
  assert.equal(result.stdout, 'total 0');
  assert.equal(result.exitCode, 0);
  assert.equal(result.ckptId, 'ckpt_9f3');
  assert.equal(calls[0].body.idempotency_key, 'k1');
  assert.equal(calls[0].body.cmd, 'ls');
});

test('ChronoVMClient.sleep returns daemon ckpt_id; fork uses template=ckpt_id', async () => {
  const { fn, calls } = mockFetch({
    'POST /edge/v1/sandboxes/sbx-1/sleep': { vm_id: 'sbx-1', sleep_ckpt_id: 'ckpt_sleep1' },
    'POST /edge/v1/sandboxes': { vm_id: 'child-1', daemon: {} },
  });
  const client = new ChronoVMClient({ apiKey: API_KEY, fetchFn: fn });
  const ckpt = await client.sleep('sbx-1');
  assert.equal(ckpt.ckptId, 'ckpt_sleep1');
  await client.createSandbox({ template: ckpt.ckptId });
  assert.equal(calls[1].body.template, 'ckpt_sleep1');
});

test('ChronoVMClient.deleteSandbox: idempotent — 404 treated as success', async () => {
  const { fn, calls } = mockFetch({
    'DELETE /edge/v1/sandboxes/gone': { __status: 404, error: 'sandbox not found' },
  });
  const client = new ChronoVMClient({ apiKey: API_KEY, fetchFn: fn });
  assert.equal(await client.deleteSandbox('gone'), true);
  assert.equal(calls[0].method, 'DELETE');
});

test('run_code: success path — create -> exec -> delete ordering and stdout returned', async () => {
  const mock = mockFetch({
    'POST /edge/v1/sandboxes': { vm_id: 'eph-1', daemon: {} },
    'POST /edge/v1/sandboxes/eph-1/exec': {
      ok: true,
      vm_id: 'eph-1',
      daemon: { stdout: 'hello world\n__CMD_DONE__:0' },
    },
    'DELETE /edge/v1/sandboxes/eph-1': { ok: true },
  });
  const result = await runCodeAction.run({ props: props(mock, { code: 'echo hello world' }) });
  assert.equal(result.stdout, 'hello world');
  assert.equal(result.exitCode, 0);
  assert.equal(result.vmId, 'eph-1');
  assert.deepEqual(mock.calls.map((c) => `${c.method} ${new URL(c.url).pathname}`), [
    'POST /edge/v1/sandboxes',
    'POST /edge/v1/sandboxes/eph-1/exec',
    'DELETE /edge/v1/sandboxes/eph-1',
  ]);
});

test('run_code: delete still runs in finally when exec fails', async () => {
  const mock = mockFetch({
    'POST /edge/v1/sandboxes': { vm_id: 'eph-2', daemon: {} },
    'POST /edge/v1/sandboxes/eph-2/exec': { __status: 500, error: 'daemon timeout' },
    'DELETE /edge/v1/sandboxes/eph-2': { ok: true },
  });
  await assert.rejects(
    () => runCodeAction.run({ props: props(mock, { code: 'false' }) }),
    /daemon timeout/,
  );
  const methods = mock.calls.map((c) => c.method);
  assert.deepEqual(methods, ['POST', 'POST', 'DELETE']); // delete ran in finally
});

test('create_sandbox action: passes template, vmId, vcpus, mem_mib to POST /edge/v1/sandboxes', async () => {
  const mock = mockFetch({ 'POST /edge/v1/sandboxes': { vm_id: 'cs-1', daemon: {} } });
  const result = await createSandboxAction.run({
    props: props(mock, { template: 'ckpt_77', vmId: 'cs-1', vcpus: '2', memMib: '4096' }),
  });
  assert.equal(result.vmId, 'cs-1');
  assert.equal(mock.calls[0].body.template, 'ckpt_77');
  assert.equal(mock.calls[0].body.vcpus, 2);
  assert.equal(mock.calls[0].body.mem_mib, 4096);
  assert.equal(mock.calls[0].body.vm_id, 'cs-1');
});

test('exec_command action: runs command and rejects missing command', async () => {
  const mock = mockFetch({
    'POST /edge/v1/sandboxes/mg-9/exec': {
      ok: true,
      vm_id: 'mg-9',
      daemon: { stdout: 'ok\n__CMD_DONE__:0', ckpt_id: 'ckpt_e' },
    },
  });
  const result = await execCommandAction.run({
    props: props(mock, { vmId: 'mg-9', command: 'echo ok', idempotencyKey: 'ik-1' }),
  });
  assert.equal(result.stdout, 'ok');
  assert.equal(result.ckptId, 'ckpt_e');
  assert.equal(mock.calls[0].body.idempotency_key, 'ik-1');
  await assert.rejects(
    () => execCommandAction.run({ props: props(mock, { vmId: 'mg-9' }) }),
    /Command is required/,
  );
});

test('checkpoint_and_fork: sleep yields ckpt_id used as fork template; optional parent delete', async () => {
  const mock = mockFetch({
    'POST /edge/v1/sandboxes/parent/sleep': { vm_id: 'parent', sleep_ckpt_id: 'ckpt_p1' },
    'POST /edge/v1/sandboxes': { vm_id: 'child', daemon: {} },
    'DELETE /edge/v1/sandboxes/parent': { ok: true },
  });
  const result = await checkpointAndForkAction.run({
    props: props(mock, { vmId: 'parent', childVmId: 'child', deleteParent: 'yes' }),
  });
  assert.deepEqual(result, { parentVmId: 'parent', ckptId: 'ckpt_p1', childVmId: 'child' });
  const sequence = mock.calls.map((c) => `${c.method} ${new URL(c.url).pathname}`);
  assert.deepEqual(sequence, [
    'POST /edge/v1/sandboxes/parent/sleep',
    'POST /edge/v1/sandboxes',
    'DELETE /edge/v1/sandboxes/parent',
  ]);
  assert.equal(mock.calls[1].body.template, 'ckpt_p1'); // fork FROM the checkpoint
  assert.equal(mock.calls[1].body.vm_id, 'child');
});

test('manage_sandbox: sleep/wake/delete routing; unsupported operation throws', async () => {
  const sleepMock = mockFetch({
    'POST /edge/v1/sandboxes/mg-1/sleep': { vm_id: 'mg-1', sleep_ckpt_id: 'ckpt_x' },
  });
  const slept = await manageSandboxAction.run({
    props: props(sleepMock, { vmId: 'mg-1', operation: 'sleep' }),
  });
  assert.match(slept.detail, /ckpt_x/);

  const wakeMock = mockFetch({
    'POST /edge/v1/sandboxes/mg-1/wake': { vm_id: 'mg-1', status: 'running' },
  });
  const woke = await manageSandboxAction.run({
    props: props(wakeMock, { vmId: 'mg-1', operation: 'wake' }),
  });
  assert.match(woke.detail, /running/);

  const deleteMock = mockFetch({ 'DELETE /edge/v1/sandboxes/mg-1': { ok: true } });
  const deleted = await manageSandboxAction.run({
    props: props(deleteMock, { vmId: 'mg-1', operation: 'delete' }),
  });
  assert.match(deleted.detail, /Deleted/);

  await assert.rejects(
    () => manageSandboxAction.run({ props: props(deleteMock, { vmId: 'mg-1', operation: 'teleport' }) }),
    /Unsupported operation/,
  );
});

test('framework shape helpers: Property/createAction/createPiece structural sanity', () => {
  const prop = Property.ShortText({ displayName: 'X', required: true });
  assert.equal(prop.__propertyType, 'SHORT_TEXT');
  assert.equal(prop.required, true);
  const action = createAction({ name: 'a', displayName: 'A', description: 'd', props: {}, run: async () => 1 });
  assert.equal(action.__action, true);
  const piece = createPiece({ displayName: 'P', description: 'p', actions: [action] });
  assert.equal(piece.version, '0.1.0');
  assert.equal(piece.actions.length, 1);
});

test('client throws on non-2xx with server error message', async () => {
  const { fn } = mockFetch({ 'POST /edge/v1/sandboxes': { __status: 402, error: 'insufficient credits' } });
  const client = new ChronoVMClient({ apiKey: API_KEY, fetchFn: fn });
  await assert.rejects(() => client.createSandbox(), /insufficient credits/);
});

test('client falls back to generic HTTP error message when body has no error field', async () => {
  const { fn } = mockFetch({ 'POST /edge/v1/sandboxes': { __status: 503 } });
  const client = new ChronoVMClient({ apiKey: API_KEY, fetchFn: fn });
  await assert.rejects(() => client.createSandbox(), /HTTP 503/);
});