/**
 * Tests for browserless-chronovm-backend.
 *
 * Uses node:test with an injectable mock fetch — no live API calls, no local
 * server needed. Every wire contract is asserted: `command` field on exec,
 * `{}` bodies on sleep/wake/checkpoint, `template: checkpointId` on fork,
 * sentinel exit-code parsing (__BL_EXIT__ / __CMD_DONE__), UTF-8+tab+unicode
 * base64 round-trip, auth-state checkpoint+fork, hibernate/resume, missing
 * API key error even when the env var is set, and error handling.
 */

import { describe, it } from 'node:test';
import assert from 'node:assert/strict';

/** Minimal mock fetch recorder. */
function makeMock(routes) {
  const calls = [];
  const fetchImpl = async (url, init = {}) => {
    const method = init.method ?? 'GET';
    let body = undefined;
    if (typeof init.body === 'string') {
      try {
        body = JSON.parse(init.body);
      } catch {
        body = init.body;
      }
    }
    const headers = init.headers ?? {};
    calls.push({ url: String(url), method, body, headers });
    const route = routes({ url: String(url), method, body });
    const status = route?.status ?? 200;
    const payload = route?.payload ?? { ok: true };
    const text = route?.text ?? (typeof payload === 'string' ? payload : JSON.stringify(payload));
    return new Response(text === null ? '' : text, {
      status,
      headers: { 'Content-Type': 'application/json' }
    });
  };
  return { fetchImpl, calls };
}

/** Exec response with ChronoVM daemon-appended __CMD_DONE__ sentinel. */
function execOk(stdout, { stderr = '' } = {}) {
  return {
    stdout: `${stdout}\n__CMD_DONE__:0`,
    stderr,
    exit_code: 0
  };
}

const BASE = 'https://api.test.chronovm/edge/v1';

async function importMod() {
  return import('../dist/index.js');
}

/** Shared mock route table for pool tests. */
function poolRoutes(overrides = {}) {
  return makeMock(({ url, method, body }) => {
    if (method === 'POST' && url.endsWith('/sandboxes')) {
      // Fork requests carry a checkpoint template; boots use desktop-agent.
      const isBoot = body?.template === 'desktop-agent';
      return { payload: { vm_id: isBoot ? 'vm_boot' : 'vm_forked' } };
    }
    if (url.endsWith('/exec')) {
      const cmd = body?.command ?? '';
      if (overrides.exec) return overrides.exec({ url, method, body });
      if (cmd.includes('bl_shot.png')) {
        const pngB64 = Buffer.from('fakepngbytes', 'utf8').toString('base64');
        return { payload: execOk(`__SHOT_B64__:${pngB64}`) };
      }
      if (cmd.includes('bl_eval.js')) {
        return {
          payload: execOk(JSON.stringify({ title: 'Test Page', evalResult: 'eval-ok' }))
        };
      }
      // Generic exec (e.g. runPlaywrightScript file writes).
      return { payload: execOk('') };
    }
    if (url.endsWith('/checkpoint')) return { payload: { checkpoint_id: 'ckpt_auth' } };
    if (url.endsWith('/sleep')) return { payload: { ok: true } };
    if (url.endsWith('/wake')) return { payload: { ok: true } };
    if (method === 'DELETE') return { status: 200, payload: { ok: true } };
    return { payload: { ok: true } };
  });
}

describe('ChronoVMClient wire contracts', () => {
  it('defaults baseUrl to https://chronovm.com/edge/v1 and template to desktop-agent', async () => {
    const { ChronoVMClient } = await importMod();
    const client = new ChronoVMClient({ apiKey: 'cvm_test', baseUrl: BASE });
    assert.strictEqual(client.defaultTemplate, 'desktop-agent');

    const { fetchImpl, calls } = makeMock(() => ({ payload: { vm_id: 'vm_1' } }));
    const c2 = new ChronoVMClient({ apiKey: 'cvm_test', fetchImpl });
    // Default base URL must be used when no baseUrl given.
    await c2.create();
    assert.strictEqual(calls[0].url, 'https://chronovm.com/edge/v1/sandboxes');
    assert.deepEqual(calls[0].body, { template: 'desktop-agent', vcpus: 4, mem_mib: 4096 });
  });

  it('sends Bearer auth header', async () => {
    const { ChronoVMClient } = await importMod();
    const { fetchImpl, calls } = makeMock(() => ({ payload: { vm_id: 'vm_1' } }));
    const client = new ChronoVMClient({ apiKey: 'cvm_secret', baseUrl: BASE, fetchImpl });
    await client.create();
    assert.strictEqual(calls[0].headers.Authorization, 'Bearer cvm_secret');
  });

  it('throws missing-API-key error even when CHRONOVM_API_KEY env var is set (explicit empty key)', async () => {
    const { ChronoVMClient, ChronoVMError } = await importMod();
    const prev = process.env.CHRONOVM_API_KEY;
    process.env.CHRONOVM_API_KEY = 'cvm_from_env';
    try {
      // Explicit empty apiKey must NOT fall back to the env var.
      const client = new ChronoVMClient({
        apiKey: '',
        baseUrl: BASE,
        fetchImpl: async () => {
          throw new Error('fetch should not be called');
        }
      });
      await assert.rejects(
        () => client.create(),
        (err) => err instanceof ChronoVMError && err.status === 401
      );
    } finally {
      if (prev !== undefined) process.env.CHRONOVM_API_KEY = prev;
      else delete process.env.CHRONOVM_API_KEY;
    }
  });

  it('picks up CHRONOVM_API_KEY from env when option omitted', async () => {
    const { ChronoVMClient } = await importMod();
    const { fetchImpl, calls } = makeMock(() => ({ payload: { vm_id: 'vm_env' } }));
    const prevKey = process.env.CHRONOVM_API_KEY;
    process.env.CHRONOVM_API_KEY = 'cvm_env_key';
    try {
      const client = new ChronoVMClient({ fetchImpl });
      const res = await client.create();
      assert.strictEqual(res.vmId, 'vm_env');
      assert.strictEqual(calls[0].headers.Authorization, 'Bearer cvm_env_key');
      assert.ok(calls[0].url.startsWith('https://chronovm.com/edge/v1'));
    } finally {
      if (prevKey !== undefined) process.env.CHRONOVM_API_KEY = prevKey;
      else delete process.env.CHRONOVM_API_KEY;
    }
  });

  it('picks up CHRONOVM_BASE_URL from env when option omitted', async () => {
    const { ChronoVMClient } = await importMod();
    const { fetchImpl, calls } = makeMock(() => ({ payload: { vm_id: 'vm_env2' } }));
    const prevUrl = process.env.CHRONOVM_BASE_URL;
    process.env.CHRONOVM_BASE_URL = BASE;
    try {
      const client = new ChronoVMClient({ apiKey: 'k', fetchImpl });
      await client.create();
      assert.strictEqual(calls[0].url, `${BASE}/sandboxes`);
    } finally {
      if (prevUrl !== undefined) process.env.CHRONOVM_BASE_URL = prevUrl;
      else delete process.env.CHRONOVM_BASE_URL;
    }
  });

  it('create POSTs /sandboxes with { template, vcpus, mem_mib } and accepts id or vm_id', async () => {
    const { ChronoVMClient } = await importMod();
    const { fetchImpl, calls } = makeMock(({ method }) =>
      method === 'POST' ? { payload: { id: 'vm_from_id' } } : { payload: {} }
    );
    const client = new ChronoVMClient({ apiKey: 'k', baseUrl: BASE, fetchImpl });
    const res = await client.create();
    assert.strictEqual(res.vmId, 'vm_from_id');
    assert.strictEqual(calls[0].url, `${BASE}/sandboxes`);
    assert.strictEqual(calls[0].method, 'POST');
    assert.deepEqual(calls[0].body, { template: 'desktop-agent', vcpus: 4, mem_mib: 4096 });
  });

  it('exec POSTs /sandboxes/{id}/exec with `command` field (NOT cmd), wrapped with sentinel', async () => {
    const { ChronoVMClient } = await importMod();
    const { fetchImpl, calls } = makeMock(() => ({ payload: execOk('hello world') }));
    const client = new ChronoVMClient({ apiKey: 'k', baseUrl: BASE, fetchImpl });
    const res = await client.exec('vm_1', 'echo hello world');

    assert.strictEqual(calls[0].url, `${BASE}/sandboxes/vm_1/exec`);
    assert.strictEqual(calls[0].method, 'POST');
    assert.ok('command' in calls[0].body, 'exec body must use `command` field');
    assert.ok(!('cmd' in calls[0].body), 'exec body must NOT use `cmd` field');
    assert.ok(calls[0].body.command.includes('echo hello world'));
    assert.ok(calls[0].body.command.includes('__BL_EXIT__'));
    // Sentinels stripped from clean stdout.
    assert.ok(!res.stdout.includes('__CMD_DONE__'));
    assert.ok(!res.stdout.includes('__BL_EXIT__'));
    assert.strictEqual(res.stdout.trim(), 'hello world');
    assert.strictEqual(res.exitCode, 0);
  });

  it('preserves inner exit code via __BL_EXIT__ sentinel despite daemon __CMD_DONE__:0', async () => {
    const { ChronoVMClient } = await importMod();
    // Guest daemon always appends __CMD_DONE__:0; inner rc is 42.
    const stdout = 'boom\n__BL_EXIT__:42\n__CMD_DONE__:0';
    const { fetchImpl } = makeMock(() => ({ payload: { stdout, stderr: 'err line' } }));
    const client = new ChronoVMClient({ apiKey: 'k', baseUrl: BASE, fetchImpl });
    const res = await client.exec('vm_1', 'exit 42');
    assert.strictEqual(res.exitCode, 42);
    assert.strictEqual(res.stdout.trim(), 'boom');
    assert.strictEqual(res.stderr, 'err line');
  });

  it('reads exec exit code from __CMD_DONE__ sentinel even when exit_code field lies', async () => {
    const { ChronoVMClient } = await importMod();
    const { fetchImpl } = makeMock(() => ({
      payload: { stdout: 'data\n__CMD_DONE__:7', exit_code: 0 }
    }));
    const client = new ChronoVMClient({ apiKey: 'k', baseUrl: BASE, fetchImpl });
    const res = await client.exec('vm_1', 'true');
    assert.strictEqual(res.exitCode, 7);
    assert.strictEqual(res.stdout.trim(), 'data');
  });

  it('readFile/writeFile round-trip UTF-8 + tabs + unicode safely via base64', async () => {
    const { ChronoVMClient } = await importMod();
    const content = 'line1\tline2\nunicode: éü中文 — ok\n';
    const b64 = Buffer.from(content, 'utf8').toString('base64');

    let writeBody = null;
    const { fetchImpl, calls } = makeMock(({ method, url, body }) => {
      if (method === 'POST' && url.endsWith('/exec')) {
        const cmd = body?.command ?? '';
        if (cmd.includes('base64 -d')) {
          // writeFile
          writeBody = cmd;
          return { payload: execOk('') };
        }
        // readFile
        return { payload: execOk(`__FILE_B64__:${b64}`) };
      }
      return { payload: { ok: true } };
    });
    const client = new ChronoVMClient({ apiKey: 'k', baseUrl: BASE, fetchImpl });

    await client.writeFile('vm_1', '/tmp/data/session.json', content);
    assert.ok(writeBody !== null, 'writeFile exec must have been observed');
    assert.ok(writeBody.includes('mkdir -p'), 'writeFile must mkdir -p first');
    assert.ok(writeBody.includes(b64), 'writeFile must base64-encode content');

    const readBack = await client.readFile('vm_1', '/tmp/data/session.json');
    assert.strictEqual(readBack, content);
    assert.strictEqual(calls.length, 2);
  });

  it('checkpoint POSTs /sandboxes/{id}/checkpoint with {} and reads checkpoint_id or id', async () => {
    const { ChronoVMClient } = await importMod();
    const { fetchImpl, calls } = makeMock(() => ({ payload: { checkpoint_id: 'ckpt_99' } }));
    const client = new ChronoVMClient({ apiKey: 'k', baseUrl: BASE, fetchImpl });
    const id = await client.checkpoint('vm_1');
    assert.strictEqual(id, 'ckpt_99');
    assert.strictEqual(calls[0].url, `${BASE}/sandboxes/vm_1/checkpoint`);
    assert.deepEqual(calls[0].body, {});

    const mock2 = makeMock(() => ({ payload: { id: 'ckpt_alt' } }));
    const c2 = new ChronoVMClient({ apiKey: 'k', baseUrl: BASE, fetchImpl: mock2.fetchImpl });
    assert.strictEqual(await c2.checkpoint('vm_1'), 'ckpt_alt');
  });

  it('fork passes checkpointId as `template` (NOT a checkpoint_id field)', async () => {
    const { ChronoVMClient } = await importMod();
    const { fetchImpl, calls } = makeMock(() => ({ payload: { vm_id: 'vm_forked' } }));
    const client = new ChronoVMClient({ apiKey: 'k', baseUrl: BASE, fetchImpl });
    const res = await client.fork('ckpt_99');
    assert.strictEqual(res.vmId, 'vm_forked');
    assert.strictEqual(calls[0].url, `${BASE}/sandboxes`);
    assert.deepEqual(calls[0].body, { template: 'ckpt_99', vcpus: 4, mem_mib: 4096 });
    assert.ok(!('checkpoint_id' in calls[0].body));
  });

  it('sleep and wake POST {} bodies to the right endpoints', async () => {
    const { ChronoVMClient } = await importMod();
    const { fetchImpl, calls } = makeMock(() => ({ payload: { ok: true } }));
    const client = new ChronoVMClient({ apiKey: 'k', baseUrl: BASE, fetchImpl });
    await client.sleep('vm_1');
    await client.wake('vm_1');
    assert.strictEqual(calls[0].url, `${BASE}/sandboxes/vm_1/sleep`);
    assert.strictEqual(calls[1].url, `${BASE}/sandboxes/vm_1/wake`);
    assert.deepEqual(calls[0].body, {});
    assert.deepEqual(calls[1].body, {});
  });

  it('destroy DELETEs the sandbox and tolerates 404 (idempotent)', async () => {
    const { ChronoVMClient } = await importMod();
    const { fetchImpl, calls } = makeMock(() => ({ status: 404, payload: { error: 'gone' } }));
    const client = new ChronoVMClient({ apiKey: 'k', baseUrl: BASE, fetchImpl });
    await client.destroy('vm_1');
    assert.strictEqual(calls[0].method, 'DELETE');
    assert.strictEqual(calls[0].url, `${BASE}/sandboxes/vm_1`);
  });

  it('surfaces HTTP errors as ChronoVMError with status', async () => {
    const { ChronoVMClient, ChronoVMError } = await importMod();
    const { fetchImpl } = makeMock(() => ({ status: 500, payload: { error: 'boom' } }));
    const client = new ChronoVMClient({ apiKey: 'k', baseUrl: BASE, fetchImpl });
    await assert.rejects(
      () => client.create(),
      (err) => err instanceof ChronoVMError && err.status === 500
    );
  });
});

describe('ChronoVMBrowserPool', () => {
  it('acquireSession boots a desktop-agent VM and tracks it', async () => {
    const { ChronoVMBrowserPool, ChronoVMClient } = await importMod();
    const { fetchImpl, calls } = poolRoutes();
    const client = new ChronoVMClient({ apiKey: 'k', baseUrl: BASE, fetchImpl });
    const pool = new ChronoVMBrowserPool({ client });

    const session = await pool.acquireSession();
    assert.strictEqual(session.vmId, 'vm_boot');
    assert.ok(session.sessionId.startsWith('bl-vm_boot-'));
    assert.strictEqual(session.state(), 'running');
    assert.strictEqual(pool.activeCount, 1);
    assert.strictEqual(calls[0].body.template, 'desktop-agent');
  });

  it('acquireSession forks from checkpoint with template: checkpointId', async () => {
    const { ChronoVMBrowserPool, ChronoVMClient } = await importMod();
    const { fetchImpl, calls } = poolRoutes();
    const client = new ChronoVMClient({ apiKey: 'k', baseUrl: BASE, fetchImpl });
    const pool = new ChronoVMBrowserPool({ client });

    const session = await pool.acquireSession({ fromCheckpointId: 'ckpt_auth' });
    assert.strictEqual(session.vmId, 'vm_forked');
    assert.strictEqual(session.originCheckpointId, 'ckpt_auth');
    assert.deepEqual(calls[0].body, { template: 'ckpt_auth', vcpus: 4, mem_mib: 4096 });
  });

  it('navigateAndEval runs headless Chromium script and returns structured result', async () => {
    const { ChronoVMBrowserPool, ChronoVMClient } = await importMod();
    const { fetchImpl, calls } = poolRoutes();
    const client = new ChronoVMClient({ apiKey: 'k', baseUrl: BASE, fetchImpl });
    const pool = new ChronoVMBrowserPool({ client });
    const session = await pool.acquireSession();

    const res = await pool.navigateAndEval(session.sessionId, {
      url: 'https://example.com',
      expression: "'eval-ok'",
      waitMs: 100
    });
    assert.strictEqual(res.title, 'Test Page');
    assert.strictEqual(res.evalResult, 'eval-ok');
    assert.strictEqual(res.exitCode, 0);

    const execCall = calls.find((c) => c.url.endsWith('/exec'));
    const b64Match = execCall.body.command.match(/printf '%s' '([^']+)' \| base64 -d > \/tmp\/bl_eval\.js/);
    assert.ok(b64Match, 'expected base64-encoded bl_eval.js script');
    const decoded = Buffer.from(b64Match[1], 'base64').toString('utf8');
    assert.ok(decoded.includes('playwright'));
    assert.ok(decoded.includes('https://example.com'));
    assert.ok(decoded.includes('page.evaluate'));
    assert.ok(decoded.includes('if (100 > 0)'));
  });

  it('navigateAndEval throws on nonzero exit with stderr detail', async () => {
    const { ChronoVMBrowserPool, ChronoVMClient, ChronoVMError } = await importMod();
    const { fetchImpl } = poolRoutes({
      exec: () => ({
        payload: {
          stdout: 'TimeoutError\n__BL_EXIT__:1\n__CMD_DONE__:0',
          stderr: 'TimeoutError',
          exit_code: 0
        }
      })
    });
    const client = new ChronoVMClient({ apiKey: 'k', baseUrl: BASE, fetchImpl });
    const pool = new ChronoVMBrowserPool({ client });
    const session = await pool.acquireSession();
    await assert.rejects(
      () => pool.navigateAndEval(session.sessionId, { url: 'https://x.test' }),
      (err) => err instanceof ChronoVMError && err.status === 502
    );
  });

  it('screenshotBase64 returns base64 PNG safely across guest stdout', async () => {
    const { ChronoVMBrowserPool, ChronoVMClient } = await importMod();
    const { fetchImpl, calls } = poolRoutes();
    const client = new ChronoVMClient({ apiKey: 'k', baseUrl: BASE, fetchImpl });
    const pool = new ChronoVMBrowserPool({ client });
    const session = await pool.acquireSession();

    const shot = await pool.screenshotBase64(session.sessionId, {
      url: 'https://example.com',
      width: 1920,
      height: 1080
    });
    assert.strictEqual(shot.url, 'https://example.com');
    assert.strictEqual(shot.width, 1920);
    assert.strictEqual(Buffer.from(shot.pngBase64, 'base64').toString('utf8'), 'fakepngbytes');

    const execCall = calls.find((c) => c.url.endsWith('/exec'));
    const b64Match = execCall.body.command.match(/printf '%s' '([^']+)' \| base64 -d > \/tmp\/bl_shot\.js/);
    assert.ok(b64Match, 'expected base64-encoded bl_shot.js script');
    const decoded = Buffer.from(b64Match[1], 'base64').toString('utf8');
    assert.ok(decoded.includes('1920'));
    assert.ok(decoded.includes('1080'));
  });

  it('runPlaywrightScript writes script base64-safe and runs it with node', async () => {
    const { ChronoVMBrowserPool, ChronoVMClient } = await importMod();
    const { fetchImpl, calls } = makeMock(({ url, method }) => {
      if (method === 'POST' && url.endsWith('/sandboxes')) {
        return { payload: { vm_id: 'vm_pw' } };
      }
      return { payload: execOk('script output\n') };
    });
    const client = new ChronoVMClient({ apiKey: 'k', baseUrl: BASE, fetchImpl });
    const pool = new ChronoVMBrowserPool({ client });
    const session = await pool.acquireSession();

    const script = "const { chromium } = require('playwright'); // é\ttab";
    const res = await pool.runPlaywrightScript(session.sessionId, script);
    assert.strictEqual(res.exitCode, 0);
    assert.strictEqual(res.stdout.trim(), 'script output');

    const execCall = calls.find((c) => c.url.endsWith('/exec'));
    const b64 = Buffer.from(script, 'utf8').toString('base64');
    assert.ok(execCall.body.command.includes(b64));
    assert.ok(execCall.body.command.includes('node /tmp/bl_script.js'));
  });

  it('snapshotAuthState returns checkpointId; forkFromAuthState warms a clone', async () => {
    const { ChronoVMBrowserPool, ChronoVMClient } = await importMod();
    const { fetchImpl, calls } = poolRoutes();
    const client = new ChronoVMClient({ apiKey: 'k', baseUrl: BASE, fetchImpl });
    const pool = new ChronoVMBrowserPool({ client });
    const session = await pool.acquireSession();

    const checkpointId = await pool.snapshotAuthState(session.sessionId);
    assert.strictEqual(checkpointId, 'ckpt_auth');
    assert.ok(calls.some((c) => c.url.endsWith('/checkpoint')));

    const clone = await pool.forkFromAuthState(checkpointId);
    assert.strictEqual(clone.vmId, 'vm_forked');
    assert.strictEqual(clone.originCheckpointId, 'ckpt_auth');
    assert.strictEqual(pool.activeCount, 2);
  });

  it('hibernate/resume issues sleep/wake with {} and tracks state', async () => {
    const { ChronoVMBrowserPool, ChronoVMClient } = await importMod();
    const { fetchImpl, calls } = poolRoutes();
    const client = new ChronoVMClient({ apiKey: 'k', baseUrl: BASE, fetchImpl });
    const pool = new ChronoVMBrowserPool({ client });
    const session = await pool.acquireSession();

    await pool.hibernate(session.sessionId);
    assert.strictEqual(session.state(), 'sleeping');
    const sleepCall = calls.find((c) => c.url.endsWith('/sleep'));
    assert.ok(sleepCall, 'sleep endpoint must be called');
    assert.deepEqual(sleepCall.body, {});

    await pool.resume(session.sessionId);
    assert.strictEqual(session.state(), 'running');
    const wakeCall = calls.find((c) => c.url.endsWith('/wake'));
    assert.ok(wakeCall, 'wake endpoint must be called');
    assert.deepEqual(wakeCall.body, {});
  });

  it('resume on a sleeping session wakes before evaluating', async () => {
    const { ChronoVMBrowserPool, ChronoVMClient } = await importMod();
    const { fetchImpl, calls } = poolRoutes();
    const client = new ChronoVMClient({ apiKey: 'k', baseUrl: BASE, fetchImpl });
    const pool = new ChronoVMBrowserPool({ client });
    const session = await pool.acquireSession();
    await pool.hibernate(session.sessionId);

    await pool.navigateAndEval(session.sessionId, { url: 'https://example.com' });
    const wakeIdx = calls.findIndex((c) => c.url.endsWith('/wake'));
    const execIdx = calls.findIndex((c) => c.url.endsWith('/exec'));
    assert.ok(wakeIdx !== -1 && execIdx > wakeIdx, 'wake must precede exec on resume');
  });

  it('release destroys the VM and is idempotent for unknown ids', async () => {
    const { ChronoVMBrowserPool, ChronoVMClient } = await importMod();
    const { fetchImpl, calls } = poolRoutes();
    const client = new ChronoVMClient({ apiKey: 'k', baseUrl: BASE, fetchImpl });
    const pool = new ChronoVMBrowserPool({ client });
    const session = await pool.acquireSession();

    await pool.release(session.sessionId);
    assert.strictEqual(pool.activeCount, 0);
    assert.ok(calls.some((c) => c.method === 'DELETE' && c.url.endsWith('/vm_boot')));
    assert.strictEqual(session.state(), 'released');

    // Unknown session release is a no-op.
    await pool.release('bl-unknown-999');
  });

  it('releaseAll destroys every live session', async () => {
    const { ChronoVMBrowserPool, ChronoVMClient } = await importMod();
    const { fetchImpl, calls } = poolRoutes();
    const client = new ChronoVMClient({ apiKey: 'k', baseUrl: BASE, fetchImpl });
    const pool = new ChronoVMBrowserPool({ client });
    await pool.acquireSession();
    await pool.acquireSession();
    assert.strictEqual(pool.activeCount, 2);

    await pool.releaseAll();
    assert.strictEqual(pool.activeCount, 0);
    assert.strictEqual(calls.filter((c) => c.method === 'DELETE').length, 2);
  });

  it('enforces maxSessions capacity', async () => {
    const { ChronoVMBrowserPool, ChronoVMClient, ChronoVMError } = await importMod();
    const { fetchImpl } = poolRoutes();
    const client = new ChronoVMClient({ apiKey: 'k', baseUrl: BASE, fetchImpl });
    const pool = new ChronoVMBrowserPool({ client, maxSessions: 1 });
    await pool.acquireSession();
    await assert.rejects(
      () => pool.acquireSession(),
      (err) => err instanceof ChronoVMError && err.status === 429
    );
  });

  it('unknown session throws 404', async () => {
    const { ChronoVMBrowserPool, ChronoVMClient, ChronoVMError } = await importMod();
    const { fetchImpl } = poolRoutes();
    const client = new ChronoVMClient({ apiKey: 'k', baseUrl: BASE, fetchImpl });
    const pool = new ChronoVMBrowserPool({ client });
    await assert.rejects(
      () => pool.navigateAndEval('bl-nope-1', { url: 'https://x.test' }),
      (err) => err instanceof ChronoVMError && err.status === 404
    );
  });
});

describe('createBrowserlessLifecycleHooks', () => {
  it('fires onSessionStart/onSessionIdle/onSessionEnd through the wrapped pool', async () => {
    const { ChronoVMBrowserPool, ChronoVMClient, createBrowserlessLifecycleHooks } =
      await importMod();
    const { fetchImpl } = poolRoutes();
    const client = new ChronoVMClient({ apiKey: 'k', baseUrl: BASE, fetchImpl });
    const pool = new ChronoVMBrowserPool({ client });

    const events = [];
    const hooks = createBrowserlessLifecycleHooks(pool, {
      onSessionStart: (s) => events.push(`start:${s.sessionId}`),
      onSessionIdle: (s) => events.push(`idle:${s.sessionId}`),
      onSessionEnd: (s) => events.push(`end:${s.sessionId}`)
    });

    const wrapped = hooks.wrapPool(pool);
    const session = await wrapped.acquire();
    assert.deepStrictEqual(events, [`start:${session.sessionId}`]);

    await wrapped.hibernate(session.sessionId);
    assert.deepStrictEqual(events, [`start:${session.sessionId}`, `idle:${session.sessionId}`]);

    await wrapped.release(session.sessionId);
    assert.deepStrictEqual(events, [
      `start:${session.sessionId}`,
      `idle:${session.sessionId}`,
      `end:${session.sessionId}`
    ]);
  });
});

describe('base64 helpers', () => {
  it('utf8ToBase64/base64ToUtf8 round-trip tabs, unicode, and newlines', async () => {
    const { utf8ToBase64, base64ToUtf8 } = await importMod();
    const samples = ['plain', 'tab\there\nnewline', 'emoji: 🎭🔥 — ünïcödé 中文', ''];
    for (const s of samples) {
      assert.strictEqual(base64ToUtf8(utf8ToBase64(s)), s);
    }
    // Known-good vector.
    assert.strictEqual(utf8ToBase64('hello'), 'aGVsbG8=');
  });
});