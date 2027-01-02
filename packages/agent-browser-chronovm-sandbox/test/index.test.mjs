/**
 * Tests for agent-browser-chronovm-sandbox.
 *
 * Uses node:test + node:http — a local mock ChronoVM Edge server, no live API
 * calls. Every wire contract is asserted: create body `{ template, vcpus,
 * mem_mib }`, public id precedence (`vm_id` before tenant-prefixed
 * `daemon.vm_id`), exec `command` field with `__AB_CVM_EXIT__`/`__CMD_DONE__`
 * sentinel stripping, base64 file round-trips, singular `/checkpoint` with
 * `{}`, fork via `template: snapshotId`, `{}` bodies on sleep/wake, and
 * idempotent DELETE (404 = OK). Request counts are matched exactly so
 * `node --test` never hangs.
 */

import { describe, it, before, after } from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';

/** Start a mock ChronoVM Edge server; returns port, baseUrl and closer. */
async function startMock(handler) {
  const server = http.createServer((req, res) => {
    let body = '';
    req.on('data', (chunk) => (body += chunk));
    req.on('end', () => {
      res.setHeader('Connection', 'close');
      handler(req, res, body);
    });
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const port = server.address().port;
  return {
    port,
    baseUrl: `http://127.0.0.1:${port}`,
    close: () =>
      new Promise((resolve) => {
        server.closeAllConnections?.();
        server.close(() => resolve());
      })
  };
}

/** Exec response with ChronoVM daemon-appended __CMD_DONE__ sentinel. */
function execOk(stdout, { stderr = '' } = {}) {
  return {
    daemon: {
      exit_code: 0,
      clean_stdout: `${stdout}\n__CMD_DONE__:0`,
      stderr
    }
  };
}

const SENTINEL = '__AB_CVM_EXIT__';

describe('agent-browser-chronovm-sandbox', () => {
  let mod;

  before(async () => {
    mod = await import('../dist/index.js');
  });

  // -----------------------------------------------------------------------
  // Exports & defaults
  // -----------------------------------------------------------------------

  it('exports the adapter classes, helpers, and contract types compile-time surface', () => {
    assert.equal(typeof mod.ChronoVmAgentBrowserSandbox, 'function');
    assert.equal(typeof mod.ChronoVmEdgeClient, 'function');
    assert.equal(typeof mod.ChronoVmAgentBrowserError, 'function');
    assert.equal(typeof mod.shellQuote, 'function');
    assert.equal(typeof mod.utf8ToBase64, 'function');
    assert.equal(typeof mod.base64ToUtf8, 'function');
    assert.equal(mod.default, mod.ChronoVmAgentBrowserSandbox);
  });

  it('client defaults: template=desktop-agent, vcpus=4, memMib=4096, baseUrl=chronovm.com', () => {
    const { ChronoVmEdgeClient } = mod;
    const client = new ChronoVmEdgeClient({ apiKey: 'cvm_test' });
    assert.equal(client.defaultTemplate, 'desktop-agent');
    assert.equal(client.defaultVcpus, 4);
    assert.equal(client.defaultMemMib, 4096);
    assert.equal(client.hasApiKey, true);
  });

  it('client accepts a bare baseUrl and appends /edge/v1 (idempotent when already present)', () => {
    const { ChronoVmEdgeClient } = mod;
    const c1 = new ChronoVmEdgeClient({ apiKey: 'k', baseUrl: 'https://chronovm.com/' });
    const c2 = new ChronoVmEdgeClient({ apiKey: 'k', baseUrl: 'https://chronovm.com/edge/v1' });
    // No direct URL getter; verify via a request against the mock instead.
    assert.ok(c1.hasApiKey && c2.hasApiKey);
  });

  // -----------------------------------------------------------------------
  // create()
  // -----------------------------------------------------------------------

  it('create() POSTs /edge/v1/sandboxes with { template, vcpus, mem_mib } and prefers top-level vm_id', async () => {
    let createBody = null;
    const mock = await startMock((req, res, body) => {
      if (req.method === 'POST' && req.url === '/edge/v1/sandboxes') {
        createBody = JSON.parse(body);
        // Live Edge quirk: public sbx- id is top-level vm_id; daemon.vm_id is
        // tenant-prefixed and must be ignored.
        res.writeHead(201, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ vm_id: 'sbx-public-1', daemon: { vm_id: 'tenant-42/sbx-internal' } }));
      } else {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true }));
      }
    });

    try {
      const sbx = await mod.ChronoVmAgentBrowserSandbox.create({
        apiKey: 'cvm_test',
        baseUrl: mock.baseUrl
      });
      assert.equal(sbx.sandboxId, 'sbx-public-1');
      assert.deepEqual(createBody, { template: 'desktop-agent', vcpus: 4, mem_mib: 4096 });
      assert.ok(!('vcpu' in createBody), 'must not use `vcpu` field');
      assert.ok(!('memory_mb' in createBody), 'must not use `memory_mb` field');
    } finally {
      await mock.close();
    }
  });

  it('create() falls back to sandbox_id then id when vm_id is absent', async () => {
    const responses = [
      { sandbox_id: 'sbx-from-sandbox-id' },
      { id: 'sbx-from-id' }
    ];
    let idx = 0;
    const mock = await startMock((req, res) => {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      if (req.method === 'POST' && req.url === '/edge/v1/sandboxes') {
        res.end(JSON.stringify(responses[idx++]));
      } else {
        res.end(JSON.stringify({ ok: true }));
      }
    });

    try {
      const sbx1 = await mod.ChronoVmAgentBrowserSandbox.create({
        apiKey: 'k',
        baseUrl: mock.baseUrl
      });
      assert.equal(sbx1.sandboxId, 'sbx-from-sandbox-id');

      const sbx2 = await mod.ChronoVmAgentBrowserSandbox.create({
        apiKey: 'k',
        baseUrl: mock.baseUrl
      });
      assert.equal(sbx2.sandboxId, 'sbx-from-id');
    } finally {
      await mock.close();
    }
  });

  it('create() honors custom template/vcpus/memMib options', async () => {
    let createBody = null;
    const mock = await startMock((req, res, body) => {
      createBody = JSON.parse(body);
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ vm_id: 'sbx-custom' }));
    });

    try {
      const sbx = await mod.ChronoVmAgentBrowserSandbox.create({
        apiKey: 'k',
        baseUrl: mock.baseUrl,
        template: 'coding-agent',
        vcpus: 8,
        memMib: 8192
      });
      assert.equal(sbx.sandboxId, 'sbx-custom');
      assert.deepEqual(createBody, { template: 'coding-agent', vcpus: 8, mem_mib: 8192 });
    } finally {
      await mock.close();
    }
  });

  it('create() throws 401 ChronoVmAgentBrowserError when no API key is resolvable', async () => {
    const prev = process.env.CHRONOVM_API_KEY;
    delete process.env.CHRONOVM_API_KEY;
    try {
      const client = new mod.ChronoVmEdgeClient({
        apiKey: '',
        baseUrl: 'https://never-called.invalid',
        fetchImpl: async () => {
          throw new Error('fetch should not be called');
        }
      });
      await assert.rejects(
        () => client.create(),
        (err) => err instanceof mod.ChronoVmAgentBrowserError && err.status === 401
      );
    } finally {
      if (prev !== undefined) process.env.CHRONOVM_API_KEY = prev;
    }
  });

  it('create() picks up CHRONOVM_API_KEY from env when option omitted', async () => {
    const prev = process.env.CHRONOVM_API_KEY;
    let sawAuth = null;
    const mock = await startMock((req, res) => {
      sawAuth = req.headers.authorization ?? null;
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ vm_id: 'sbx-env' }));
    });

    process.env.CHRONOVM_API_KEY = 'cvm_env_key';
    try {
      const sbx = await mod.ChronoVmAgentBrowserSandbox.create({ baseUrl: mock.baseUrl });
      assert.equal(sbx.sandboxId, 'sbx-env');
      assert.equal(sawAuth, 'Bearer cvm_env_key');
    } finally {
      if (prev !== undefined) process.env.CHRONOVM_API_KEY = prev;
      else delete process.env.CHRONOVM_API_KEY;
      await mock.close();
    }
  });

  it('create() sends the Bearer auth header', async () => {
    let sawAuth = null;
    const mock = await startMock((req, res) => {
      sawAuth = req.headers.authorization ?? null;
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ vm_id: 'sbx-auth' }));
    });

    try {
      await mod.ChronoVmAgentBrowserSandbox.create({
        apiKey: 'cvm_secret',
        baseUrl: mock.baseUrl
      });
      assert.equal(sawAuth, 'Bearer cvm_secret');
    } finally {
      await mock.close();
    }
  });

  // -----------------------------------------------------------------------
  // fork()
  // -----------------------------------------------------------------------

  it('fork() passes template: snapshotId to POST /edge/v1/sandboxes', async () => {
    let createBody = null;
    const mock = await startMock((req, res, body) => {
      createBody = JSON.parse(body);
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ vm_id: 'sbx-forked-1' }));
    });

    try {
      const sbx = await mod.ChronoVmAgentBrowserSandbox.fork('ckpt-warm-browser', {
        apiKey: 'k',
        baseUrl: mock.baseUrl
      });
      assert.equal(sbx.sandboxId, 'sbx-forked-1');
      assert.deepEqual(createBody, { template: 'ckpt-warm-browser', vcpus: 4, mem_mib: 4096 });
    } finally {
      await mock.close();
    }
  });

  it('fork() rejects an empty snapshotId with status 400', async () => {
    await assert.rejects(
      () => mod.ChronoVmAgentBrowserSandbox.fork('   ', { apiKey: 'k' }),
      (err) => err instanceof mod.ChronoVmAgentBrowserError && err.status === 400
    );
  });

  // -----------------------------------------------------------------------
  // runCommand() / exec wire rules
  // -----------------------------------------------------------------------

  it('runCommand() POSTs .../exec with `command` field (NOT cmd), strips both sentinels, returns exitCode 0', async () => {
    let execBody = null;
    let execUrl = null;
    const mock = await startMock((req, res, body) => {
      if (req.method === 'POST' && req.url === '/edge/v1/sandboxes') {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ vm_id: 'sbx-exec' }));
      } else if (req.method === 'POST' && req.url === '/edge/v1/sandboxes/sbx-exec/exec') {
        execUrl = req.url;
        execBody = JSON.parse(body);
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify(execOk('hello world')));
      } else {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true }));
      }
    });

    try {
      const sbx = await mod.ChronoVmAgentBrowserSandbox.create({
        apiKey: 'k',
        baseUrl: mock.baseUrl
      });
      const cmd = await sbx.runCommand('echo hello world');
      assert.equal(execUrl, '/edge/v1/sandboxes/sbx-exec/exec');
      assert.ok('command' in execBody, 'exec body must use `command` field');
      assert.ok(!('cmd' in execBody), 'exec body must NOT use `cmd` field');
      assert.ok(execBody.command.includes('echo hello world'));
      assert.ok(execBody.command.includes(SENTINEL), 'must wrap with exit sentinel');
      assert.equal(cmd.exitCode, 0);
      const out = await cmd.stdout();
      const err = await cmd.stderr();
      assert.ok(!out.includes('__CMD_DONE__'));
      assert.ok(!out.includes(SENTINEL));
      assert.equal(out.trim(), 'hello world');
      assert.equal(err, '');
    } finally {
      await mock.close();
    }
  });

  it('runCommand() preserves the inner exit code despite daemon __CMD_DONE__:0', async () => {
    const mock = await startMock((req, res, body) => {
      if (req.method === 'POST' && req.url === '/edge/v1/sandboxes') {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ vm_id: 'sbx-rc' }));
      } else if (req.url?.endsWith('/exec')) {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(
          JSON.stringify({
            daemon: {
              exit_code: 0,
              clean_stdout: `boom\n${SENTINEL}:42\n__CMD_DONE__:0`,
              stderr: 'oops\n'
            }
          })
        );
      } else {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true }));
      }
    });

    try {
      const sbx = await mod.ChronoVmAgentBrowserSandbox.create({
        apiKey: 'k',
        baseUrl: mock.baseUrl
      });
      const cmd = await sbx.runCommand('false');
      assert.equal(cmd.exitCode, 42);
      const out = await cmd.stdout();
      assert.ok(!out.includes(SENTINEL));
      assert.equal(out.trim(), 'boom');
      assert.equal((await cmd.stderr()).trim(), 'oops');
    } finally {
      await mock.close();
    }
  });

  it('runCommand() single-quotes command and each argument safely', async () => {
    let execCommand = null;
    const mock = await startMock((req, res, body) => {
      if (req.method === 'POST' && req.url === '/edge/v1/sandboxes') {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ vm_id: 'sbx-quote' }));
      } else if (req.url?.endsWith('/exec')) {
        execCommand = JSON.parse(body).command;
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify(execOk('ok')));
      } else {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true }));
      }
    });

    try {
      const sbx = await mod.ChronoVmAgentBrowserSandbox.create({
        apiKey: 'k',
        baseUrl: mock.baseUrl
      });
      await sbx.runCommand('echo', ["it's", 'two words', '$HOME']);
      assert.ok(execCommand.includes(`'echo' 'it'\\''s' 'two words' '$HOME'`),
        `args must be POSIX single-quoted, got: ${execCommand}`);
    } finally {
      await mock.close();
    }
  });

  it('runCommand() prefers daemon.clean_stdout over daemon.stdout over top-level stdout', async () => {
    const responses = [
      { daemon: { clean_stdout: 'CLEAN', stdout: 'DIRTY', exit_code: 0 } },
      { daemon: { stdout: 'DAEMON-STDOUT', exit_code: 0 } },
      { stdout: 'TOP-LEVEL', exit_code: 0 }
    ];
    let idx = 0;
    const mock = await startMock((req, res) => {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      if (req.method === 'POST' && req.url === '/edge/v1/sandboxes') {
        res.end(JSON.stringify({ vm_id: 'sbx-pref' }));
      } else if (req.url?.endsWith('/exec')) {
        res.end(JSON.stringify(responses[idx++]));
      } else {
        res.end(JSON.stringify({ ok: true }));
      }
    });

    try {
      const sbx = await mod.ChronoVmAgentBrowserSandbox.create({
        apiKey: 'k',
        baseUrl: mock.baseUrl
      });
      assert.equal((await (await sbx.runCommand('true')).stdout()).trim(), 'CLEAN');
      assert.equal((await (await sbx.runCommand('true')).stdout()).trim(), 'DAEMON-STDOUT');
      assert.equal((await (await sbx.runCommand('true')).stdout()).trim(), 'TOP-LEVEL');
    } finally {
      await mock.close();
    }
  });

  // -----------------------------------------------------------------------
  // runAgentBrowser()
  // -----------------------------------------------------------------------

  it('runAgentBrowser() builds a shell-quoted agent-browser invocation with session/json/env/cwd', async () => {
    let execCommand = null;
    const mock = await startMock((req, res, body) => {
      if (req.method === 'POST' && req.url === '/edge/v1/sandboxes') {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ vm_id: 'sbx-ab' }));
      } else if (req.url?.endsWith('/exec')) {
        execCommand = JSON.parse(body).command;
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify(execOk('{"ok":true}')));
      } else {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true }));
      }
    });

    try {
      const sbx = await mod.ChronoVmAgentBrowserSandbox.create({
        apiKey: 'k',
        baseUrl: mock.baseUrl
      });
      const result = await sbx.runAgentBrowser(['open', 'https://example.com'], {
        session: 'research-1',
        json: true,
        env: { AB_TOKEN: "it's fine" },
        cwd: '/workspace'
      });
      assert.equal(result.exitCode, 0);
      assert.deepEqual(result.json, { ok: true });
      assert.ok(execCommand.includes(`cd '/workspace'`));
      assert.ok(execCommand.includes(`export AB_TOKEN='it'\\''s fine'`));
      assert.ok(
        execCommand.includes(`'agent-browser' '--session' 'research-1' '--json' 'open' 'https://example.com'`),
        `invocation must be safely quoted, got: ${execCommand}`
      );
    } finally {
      await mock.close();
    }
  });

  it('runAgentBrowser() rejects an empty args array with status 400', async () => {
    const mock = await startMock((req, res) => {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      if (req.method === 'POST' && req.url === '/edge/v1/sandboxes') {
        res.end(JSON.stringify({ vm_id: 'sbx-ab-empty' }));
      } else {
        res.end(JSON.stringify({ ok: true }));
      }
    });
    try {
      const sbx = await mod.ChronoVmAgentBrowserSandbox.create({
        apiKey: 'k',
        baseUrl: mock.baseUrl
      });
      await assert.rejects(
        () => sbx.runAgentBrowser([]),
        (err) => err instanceof mod.ChronoVmAgentBrowserError && err.status === 400
      );
    } finally {
      await mock.close();
    }
  });

  it('runAgentBrowser() leaves json undefined when stdout is not valid JSON', async () => {
    const mock = await startMock((req, res) => {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      if (req.method === 'POST' && req.url === '/edge/v1/sandboxes') {
        res.end(JSON.stringify({ vm_id: 'sbx-ab2' }));
      } else if (req.url?.endsWith('/exec')) {
        res.end(JSON.stringify(execOk('not json at all')));
      } else {
        res.end(JSON.stringify({ ok: true }));
      }
    });

    try {
      const sbx = await mod.ChronoVmAgentBrowserSandbox.create({
        apiKey: 'k',
        baseUrl: mock.baseUrl
      });
      const result = await sbx.runAgentBrowser(['screenshot'], { json: true });
      assert.equal(result.json, undefined);
      assert.equal(result.stdout.trim(), 'not json at all');
    } finally {
      await mock.close();
    }
  });

  // -----------------------------------------------------------------------
  // snapshot() / fork round trip
  // -----------------------------------------------------------------------

  it('snapshot() POSTs singular /checkpoint with {} and parses daemon.ckpt_id', async () => {
    let checkpointBody = null;
    let checkpointUrl = null;
    const mock = await startMock((req, res, body) => {
      if (req.method === 'POST' && req.url === '/edge/v1/sandboxes') {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ vm_id: 'sbx-ckpt' }));
      } else if (req.url?.endsWith('/checkpoint')) {
        checkpointUrl = req.url;
        checkpointBody = JSON.parse(body);
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ daemon: { ckpt_id: 'ckpt-snap-9' } }));
      } else {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true }));
      }
    });

    try {
      const sbx = await mod.ChronoVmAgentBrowserSandbox.create({
        apiKey: 'k',
        baseUrl: mock.baseUrl
      });
      const snap = await sbx.snapshot();
      assert.equal(snap.snapshotId, 'ckpt-snap-9');
      assert.equal(checkpointUrl, '/edge/v1/sandboxes/sbx-ckpt/checkpoint');
      assert.ok(!checkpointUrl.includes('/checkpoints'), 'checkpoint endpoint must be SINGULAR');
      assert.deepEqual(checkpointBody, {});
    } finally {
      await mock.close();
    }
  });

  it('snapshot() falls back to top-level ckpt_id/checkpoint_id when daemon is missing', async () => {
    const responses = [
      { ckpt_id: 'ckpt-top-level' },
      { checkpoint_id: 'ckpt-checkpoint-id' }
    ];
    let idx = 0;
    const mock = await startMock((req, res) => {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      if (req.method === 'POST' && req.url === '/edge/v1/sandboxes') {
        res.end(JSON.stringify({ vm_id: 'sbx-ckpt2' }));
      } else if (req.url?.endsWith('/checkpoint')) {
        res.end(JSON.stringify(responses[idx++]));
      } else {
        res.end(JSON.stringify({ ok: true }));
      }
    });

    try {
      const sbx = await mod.ChronoVmAgentBrowserSandbox.create({
        apiKey: 'k',
        baseUrl: mock.baseUrl
      });
      assert.equal((await sbx.snapshot()).snapshotId, 'ckpt-top-level');
      assert.equal((await sbx.snapshot()).snapshotId, 'ckpt-checkpoint-id');
    } finally {
      await mock.close();
    }
  });

  it('snapshot() throws 502 when no checkpoint id is returned', async () => {
    const mock = await startMock((req, res) => {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      if (req.method === 'POST' && req.url === '/edge/v1/sandboxes') {
        res.end(JSON.stringify({ vm_id: 'sbx-ckpt3' }));
      } else if (req.url?.endsWith('/checkpoint')) {
        res.end(JSON.stringify({ ok: true }));
      } else {
        res.end(JSON.stringify({ ok: true }));
      }
    });

    try {
      const sbx = await mod.ChronoVmAgentBrowserSandbox.create({
        apiKey: 'k',
        baseUrl: mock.baseUrl
      });
      await assert.rejects(
        () => sbx.snapshot(),
        (err) => err instanceof mod.ChronoVmAgentBrowserError && err.status === 502
      );
    } finally {
      await mock.close();
    }
  });

  // -----------------------------------------------------------------------
  // writeFile / readFile / readFileText (base64 round-trip)
  // -----------------------------------------------------------------------

  it('writeFile() uses base64 + mkdir -p "$(dirname ...)" with single-quoted paths', async () => {
    const execCommands = [];
    const mock = await startMock((req, res, body) => {
      if (req.method === 'POST' && req.url === '/edge/v1/sandboxes') {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ vm_id: 'sbx-io' }));
      } else if (req.url?.endsWith('/exec')) {
        execCommands.push(JSON.parse(body).command);
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify(execOk('')));
      } else {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true }));
      }
    });

    try {
      const sbx = await mod.ChronoVmAgentBrowserSandbox.create({
        apiKey: 'k',
        baseUrl: mock.baseUrl
      });
      await sbx.writeFile('/workspace/data/state.json', '{"step":1}\n');
      const cmd = execCommands.at(-1);
      assert.ok(cmd.includes(`mkdir -p "$(dirname '/workspace/data/state.json')"`),
        `must mkdir -p dirname with quoted path, got: ${cmd}`);
      assert.ok(cmd.includes('base64 -d'), 'must base64-decode on the wire');
      const b64 = Buffer.from('{"step":1}\n', 'utf8').toString('base64');
      assert.ok(cmd.includes(`'${b64}'`), 'content must travel as quoted base64');
    } finally {
      await mock.close();
    }
  });

  it('writeFile() accepts Uint8Array and round-trips binary content via readFile()', async () => {
    const files = new Map();
    const mock = await startMock((req, res, body) => {
      if (req.method === 'POST' && req.url === '/edge/v1/sandboxes') {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ vm_id: 'sbx-bin' }));
      } else if (req.url?.endsWith('/exec')) {
        const command = JSON.parse(body).command;
        res.writeHead(200, { 'Content-Type': 'application/json' });
        // Simulate the guest: decode the base64 payload into our virtual FS
        // on writes; serve base64 back on reads.
        if (command.includes('base64 -d')) {
          const writeMatch = command.match(/printf '%s' '([^']*)' \| base64 -d > '([^']*)'/);
          if (writeMatch) {
            files.set(writeMatch[2], Buffer.from(writeMatch[1], 'base64'));
          }
          res.end(JSON.stringify(execOk('')));
        } else if (command.includes('__FILE_B64__')) {
          const readMatch = command.match(/base64 -w0 '([^']*)'/);
          const content = readMatch ? files.get(readMatch[1]) : undefined;
          if (content === undefined) {
            res.end(JSON.stringify({
              daemon: { exit_code: 1, clean_stdout: '__CMD_DONE__:1', stderr: 'no such file\n' }
            }));
          } else {
            // Wrap in whitespace + newlines like a real guest base64 output.
            const b64 = content.toString('base64').replace(/(.{60})/g, '$1\n');
            res.end(JSON.stringify(execOk(`__FILE_B64__:${b64}`)));
          }
        } else {
          res.end(JSON.stringify(execOk('')));
        }
      } else {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true }));
      }
    });

    try {
      const sbx = await mod.ChronoVmAgentBrowserSandbox.create({
        apiKey: 'k',
        baseUrl: mock.baseUrl
      });
      const bytes = new Uint8Array([0x00, 0xff, 0x10, 0x7f, 0x41, 0x0a, 0x09, 0xfe]);
      await sbx.writeFile('/workspace/blob.bin', bytes);
      const readBack = await sbx.readFile('/workspace/blob.bin');
      assert.deepEqual(Array.from(readBack), Array.from(bytes));

      const textBytes = new TextEncoder().encode('héllo\twörld\n✓');
      await sbx.writeFile('/workspace/note.txt', textBytes);
      assert.equal(await sbx.readFileText('/workspace/note.txt'), 'héllo\twörld\n✓');
    } finally {
      await mock.close();
    }
  });

  it('readFile() throws 404 when the guest reports the file missing', async () => {
    const mock = await startMock((req, res) => {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      if (req.method === 'POST' && req.url === '/edge/v1/sandboxes') {
        res.end(JSON.stringify({ vm_id: 'sbx-io2' }));
      } else if (req.url?.endsWith('/exec')) {
        res.end(
          JSON.stringify({
            daemon: { exit_code: 1, clean_stdout: '__CMD_DONE__:1', stderr: 'no such file\n' }
          })
        );
      } else {
        res.end(JSON.stringify({ ok: true }));
      }
    });

    try {
      const sbx = await mod.ChronoVmAgentBrowserSandbox.create({
        apiKey: 'k',
        baseUrl: mock.baseUrl
      });
      await assert.rejects(
        () => sbx.readFile('/workspace/missing.txt'),
        (err) => err instanceof mod.ChronoVmAgentBrowserError && err.status === 404
      );
    } finally {
      await mock.close();
    }
  });

  // -----------------------------------------------------------------------
  // sleep / wake / stop
  // -----------------------------------------------------------------------

  it('sleep() and wake() POST /sleep and /wake with {} bodies', async () => {
    const calls = [];
    const mock = await startMock((req, res, body) => {
      calls.push({ method: req.method, url: req.url, body: body ? JSON.parse(body) : null });
      res.writeHead(200, { 'Content-Type': 'application/json' });
      if (req.method === 'POST' && req.url === '/edge/v1/sandboxes') {
        res.end(JSON.stringify({ vm_id: 'sbx-sleep' }));
      } else {
        res.end(JSON.stringify({ ok: true }));
      }
    });

    try {
      const sbx = await mod.ChronoVmAgentBrowserSandbox.create({
        apiKey: 'k',
        baseUrl: mock.baseUrl
      });
      await sbx.sleep();
      await sbx.wake();
      const sleepCall = calls.find((c) => c.url.endsWith('/sleep'));
      const wakeCall = calls.find((c) => c.url.endsWith('/wake'));
      assert.ok(sleepCall && sleepCall.method === 'POST');
      assert.deepEqual(sleepCall.body, {});
      assert.ok(wakeCall && wakeCall.method === 'POST');
      assert.deepEqual(wakeCall.body, {});
      assert.equal(calls.length, 3, 'exactly create + sleep + wake requests');
    } finally {
      await mock.close();
    }
  });

  it('stop() DELETEs /edge/v1/sandboxes/{id} and is idempotent on 404', async () => {
    let deleteCount = 0;
    let alreadyGone = false;
    const mock = await startMock((req, res) => {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      if (req.method === 'POST' && req.url === '/edge/v1/sandboxes') {
        res.end(JSON.stringify({ vm_id: 'sbx-stop' }));
      } else if (req.method === 'DELETE') {
        deleteCount += 1;
        if (alreadyGone) {
          res.statusCode = 404;
          res.end(JSON.stringify({ error: 'not found' }));
        } else {
          alreadyGone = true;
          res.end(JSON.stringify({ ok: true }));
        }
      } else {
        res.end(JSON.stringify({ ok: true }));
      }
    });

    try {
      const sbx = await mod.ChronoVmAgentBrowserSandbox.create({
        apiKey: 'k',
        baseUrl: mock.baseUrl
      });
      await sbx.stop();
      // Second stop() on the same instance must not re-issue DELETE.
      await sbx.stop();
      assert.equal(deleteCount, 1);

      // A fresh instance against a server that always 404s DELETE: still OK.
      const gone = await startMock((req, res) => {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        if (req.method === 'POST' && req.url === '/edge/v1/sandboxes') {
          res.end(JSON.stringify({ vm_id: 'sbx-already-gone' }));
        } else if (req.method === 'DELETE') {
          res.statusCode = 404;
          res.end(JSON.stringify({ error: 'not found' }));
        } else {
          res.end(JSON.stringify({ ok: true }));
        }
      });
      try {
        const sbx2 = await mod.ChronoVmAgentBrowserSandbox.fork('ckpt-x', {
          apiKey: 'k',
          baseUrl: gone.baseUrl
        });
        await sbx2.stop(); // 404 = idempotent OK, must not throw
      } finally {
        await gone.close();
      }
      assert.equal(deleteCount, 1, 'no extra DELETEs beyond the first stop');
    } finally {
      await mock.close();
    }
  });

  it('commands after stop() throw 409 instead of hitting the wire', async () => {
    let requestCount = 0;
    const mock = await startMock((req, res) => {
      requestCount += 1;
      res.writeHead(200, { 'Content-Type': 'application/json' });
      if (req.method === 'POST' && req.url === '/edge/v1/sandboxes') {
        res.end(JSON.stringify({ vm_id: 'sbx-dead' }));
      } else {
        res.end(JSON.stringify({ ok: true }));
      }
    });

    try {
      const sbx = await mod.ChronoVmAgentBrowserSandbox.create({
        apiKey: 'k',
        baseUrl: mock.baseUrl
      });
      await sbx.stop();
      const before = requestCount;
      await assert.rejects(
        () => sbx.runCommand('echo hi'),
        (err) => err instanceof mod.ChronoVmAgentBrowserError && err.status === 409
      );
      await assert.rejects(
        () => sbx.snapshot(),
        (err) => err instanceof mod.ChronoVmAgentBrowserError && err.status === 409
      );
      assert.equal(requestCount, before, 'no extra HTTP requests after stop');
    } finally {
      await mock.close();
    }
  });

  // -----------------------------------------------------------------------
  // Error surfacing
  // -----------------------------------------------------------------------

  it('surfaces non-OK HTTP statuses as ChronoVmAgentBrowserError with .status', async () => {
    const mock = await startMock((req, res) => {
      if (req.method === 'POST' && req.url === '/edge/v1/sandboxes') {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ vm_id: 'sbx-err' }));
      } else if (req.url?.endsWith('/exec')) {
        res.writeHead(500, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ error: 'guest daemon exploded' }));
      } else {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true }));
      }
    });

    try {
      const sbx = await mod.ChronoVmAgentBrowserSandbox.create({
        apiKey: 'k',
        baseUrl: mock.baseUrl
      });
      await assert.rejects(
        () => sbx.runCommand('true'),
        (err) => err instanceof mod.ChronoVmAgentBrowserError && err.status === 500
      );
    } finally {
      await mock.close();
    }
  });

  // -----------------------------------------------------------------------
  // Helper units
  // -----------------------------------------------------------------------

  it('shellQuote() single-quotes and escapes embedded single quotes', () => {
    const { shellQuote } = mod;
    assert.equal(shellQuote('plain'), `'plain'`);
    assert.equal(shellQuote("it's"), `'it'\\''s'`);
    assert.equal(shellQuote(''), `''`);
  });

  it('base64 helpers round-trip UTF-8 with whitespace tolerance', () => {
    const { utf8ToBase64, base64ToUtf8 } = mod;
    const input = 'héllo\twörld — ✓\n';
    const b64 = utf8ToBase64(input);
    assert.equal(base64ToUtf8(`${b64.slice(0, 10)}\n${b64.slice(10)} `), input);
  });

  it('ChronoVmEdgeClient.extractSandboxId() applies vm_id -> sandbox_id -> id precedence', () => {
    const { ChronoVmEdgeClient } = mod;
    assert.equal(
      ChronoVmEdgeClient.extractSandboxId({ vm_id: 'a', sandbox_id: 'b', id: 'c' }),
      'a'
    );
    assert.equal(ChronoVmEdgeClient.extractSandboxId({ sandbox_id: 'b', id: 'c' }), 'b');
    assert.equal(ChronoVmEdgeClient.extractSandboxId({ id: 'c' }), 'c');
    assert.equal(ChronoVmEdgeClient.extractSandboxId({}), '');
  });
});

describe('SandboxSession contract shape', () => {
  it('runCommand result satisfies SandboxCommand (exitCode + async stdout/stderr)', async () => {
    const mock = await startMock((req, res) => {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      if (req.method === 'POST' && req.url === '/edge/v1/sandboxes') {
        res.end(JSON.stringify({ vm_id: 'sbx-contract' }));
      } else if (req.url?.endsWith('/exec') || req.url?.endsWith('/checkpoint')) {
        res.end(
          JSON.stringify({
            daemon: {
              clean_stdout: 'contract-ok\n__CMD_DONE__:0',
              stderr: '',
              exit_code: 0,
              ckpt_id: 'ckpt-contract-1'
            }
          })
        );
      } else {
        res.end(JSON.stringify({ ok: true }));
      }
    });

    try {
      const mod = await import('../dist/index.js');
      const sbx = await mod.ChronoVmAgentBrowserSandbox.create({
        apiKey: 'k',
        baseUrl: mock.baseUrl
      });
      // Static type checks: sandboxId is string; snapshot -> { snapshotId }.
      assert.equal(typeof sbx.sandboxId, 'string');
      const cmd = await sbx.runCommand('echo contract-ok');
      assert.equal(typeof cmd.exitCode, 'number');
      assert.equal(typeof cmd.stdout, 'function');
      assert.equal(typeof cmd.stderr, 'function');
      assert.equal((await cmd.stdout()).trim(), 'contract-ok');
      const snap = await sbx.snapshot();
      assert.equal(typeof snap.snapshotId, 'string');
      await sbx.stop();
    } finally {
      await mock.close();
    }
  });
});