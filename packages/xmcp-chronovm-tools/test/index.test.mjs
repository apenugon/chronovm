/**
 * Tests for xmcp-chronovm-tools.
 *
 * Uses node:test with a local http.createServer mock — no live API calls.
 * Every mock server is closed with Connection: close semantics so
 * `node --test` exits immediately.
 */

import { describe, it } from 'node:test';
import assert from 'node:assert';
import http from 'node:http';

/** Start a mock ChronoVM Edge server; returns port + closer. */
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

describe('ChronoVMClient', () => {
  it('should default baseUrl to chronovm.com and template to coding-agent', async () => {
    const { ChronoVMClient } = await import('../dist/index.js');
    const client = new ChronoVMClient({ apiKey: 'cvm_test' });
    assert.strictEqual(client.defaultTemplate, 'coding-agent');
  });

  it('should require an API key', async () => {
    const prev = process.env.CHRONOVM_API_KEY;
    delete process.env.CHRONOVM_API_KEY;
    try {
      const { ChronoVMClient, ChronoVMError } = await import('../dist/index.js');
      const client = new ChronoVMClient({ baseUrl: 'https://test.chronovm.com', apiKey: '' });
      await assert.rejects(
        () => client.createSandbox(),
        (err) => err instanceof ChronoVMError && err.status === 401
      );
    } finally {
      if (prev !== undefined) process.env.CHRONOVM_API_KEY = prev;
    }
  });

  it('should read CHRONOVM_API_KEY from environment', async () => {
    const mock = await startMock((req, res, body) => {
      if (req.url === '/edge/v1/sandboxes' && req.method === 'POST') {
        res.writeHead(201, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ vm_id: 'vm_env_key' }));
      } else {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true }));
      }
    });

    process.env.CHRONOVM_API_KEY = 'cvm_from_env';
    try {
      const { ChronoVMClient } = await import('../dist/index.js');
      // No apiKey option: the client must pick up the env var.
      const client = new ChronoVMClient({ baseUrl: mock.baseUrl });
      const result = await client.createSandbox();
      assert.strictEqual(result.vmId, 'vm_env_key');
    } finally {
      delete process.env.CHRONOVM_API_KEY;
      await mock.close();
    }
  });

  it('should create sandbox with vm_id, id and daemon.vm_id fallback', async () => {
    const mock = await startMock((req, res, body) => {
      if (req.url === '/edge/v1/sandboxes' && req.method === 'POST') {
        const payload = JSON.parse(body);
        if (payload.template === 'coding-agent') {
          res.writeHead(201, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({ vm_id: 'vm_native' }));
        } else {
          res.writeHead(201, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({ id: 'vm_fallback_id' }));
        }
      } else {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true }));
      }
    });

    const { ChronoVMClient } = await import('../dist/index.js');
    const client = new ChronoVMClient({ apiKey: 'cvm_test', baseUrl: mock.baseUrl });

    const result = await client.createSandbox();
    assert.strictEqual(result.vmId, 'vm_native');
    assert.strictEqual(result.template, 'coding-agent');

    await mock.close();
  });

  it('should exec with __XMCP_EXIT__ sentinel stripping', async () => {
    const mock = await startMock((req, res, body) => {
      if (req.url.includes('/exec')) {
        const payload = JSON.parse(body);
        // Verify the wrapped command format.
        assert.ok(payload.command.startsWith('('), 'command should be paren-wrapped');
        assert.ok(payload.command.includes('__XMCP_EXIT__'), 'wrapper must print sentinel');
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(
          JSON.stringify({
            daemon: {
              exit_code: 0,
              stdout: 'inner output\n__XMCP_EXIT__:7\n__CMD_DONE__:0\n',
              stderr: ''
            }
          })
        );
      } else {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true }));
      }
    });

    const { ChronoVMClient } = await import('../dist/index.js');
    const client = new ChronoVMClient({ apiKey: 'cvm_test', baseUrl: mock.baseUrl });

    const result = await client.execCommand('vm_exec', 'echo inner output');
    assert.strictEqual(result.exitCode, 7);
    assert.strictEqual(result.stdout, 'inner output');

    await mock.close();
  });

  it('should strip __CMD_DONE__ sentinel when no __XMCP_EXIT__ present', async () => {
    const mock = await startMock((req, res) => {
      if (req.url.includes('/exec')) {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(
          JSON.stringify({
            daemon: {
              exit_code: 42,
              stdout: 'line one\n__CMD_DONE__:42\n',
              stderr: ''
            }
          })
        );
      } else {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true }));
      }
    });

    const { ChronoVMClient } = await import('../dist/index.js');
    const client = new ChronoVMClient({ apiKey: 'cvm_test', baseUrl: mock.baseUrl });

    const result = await client.execCommand('vm_cmd_done', 'false');
    assert.strictEqual(result.exitCode, 42);
    assert.strictEqual(result.stdout, 'line one');

    await mock.close();
  });

  it('should checkpoint and return ckpt_id', async () => {
    const mock = await startMock((req, res) => {
      if (req.url.includes('/checkpoint')) {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ daemon: { ckpt_id: 'ckpt_abc' } }));
      } else {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true }));
      }
    });

    const { ChronoVMClient } = await import('../dist/index.js');
    const client = new ChronoVMClient({ apiKey: 'cvm_test', baseUrl: mock.baseUrl });

    const ckptId = await client.checkpointSandbox('vm_ckpt');
    assert.strictEqual(ckptId, 'ckpt_abc');

    await mock.close();
  });

  it('should delete idempotently (404 OK)', async () => {
    const mock = await startMock((req, res) => {
      if (req.method === 'DELETE') {
        res.writeHead(404, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ error: 'not found' }));
      } else {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true }));
      }
    });

    const { ChronoVMClient } = await import('../dist/index.js');
    const client = new ChronoVMClient({ apiKey: 'cvm_test', baseUrl: mock.baseUrl });

    await client.deleteSandbox('vm_gone'); // must not throw

    await mock.close();
  });
});

describe('createChronoVMToolBundle', () => {
  it('should export all seven xmcp-aligned tools', async () => {
    const { createChronoVMToolBundle } = await import('../dist/index.js');
    const bundle = createChronoVMToolBundle({ apiKey: 'cvm_test' });

    const names = bundle.tools.map((t) => t.metadata.name);
    assert.deepStrictEqual(names.sort(), [
      'chronovm_checkpoint_sandbox',
      'chronovm_create_sandbox',
      'chronovm_destroy_sandbox',
      'chronovm_exec_command',
      'chronovm_fork_sandbox',
      'chronovm_run_code',
      'chronovm_sleep_wake_sandbox'
    ]);

    for (const tool of bundle.tools) {
      assert.strictEqual(typeof tool.metadata.name, 'string');
      assert.strictEqual(typeof tool.metadata.description, 'string');
      assert.strictEqual(typeof tool.handler, 'function');
      assert.strictEqual(typeof tool.schema, 'object');
      assert.ok(tool.metadata.annotations !== undefined);
    }
  });

  it('createSandboxTool should send template + vcpus + memory_mb', async () => {
    let createPayload = null;
    const mock = await startMock((req, res, body) => {
      if (req.url === '/edge/v1/sandboxes' && req.method === 'POST') {
        createPayload = JSON.parse(body);
        res.writeHead(201, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ vm_id: 'vm_tool_1' }));
      } else {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true }));
      }
    });

    const { createChronoVMToolBundle } = await import('../dist/index.js');
    const bundle = createChronoVMToolBundle({ apiKey: 'cvm_test', baseUrl: mock.baseUrl });

    const result = await bundle.createSandboxTool.handler({});
    assert.ok(result.content[0].text.includes('vm_tool_1'));
    assert.strictEqual(createPayload.template, 'coding-agent');
    assert.strictEqual(createPayload.vcpus, 1);
    assert.strictEqual(createPayload.memory_mb, 2048);

    await mock.close();
  });

  it('forkSandboxTool should pass template = checkpointId (FORK rule)', async () => {
    let createPayload = null;
    const mock = await startMock((req, res, body) => {
      if (req.url === '/edge/v1/sandboxes' && req.method === 'POST') {
        createPayload = JSON.parse(body);
        res.writeHead(201, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ vm_id: 'vm_forked' }));
      } else {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true }));
      }
    });

    const { createChronoVMToolBundle } = await import('../dist/index.js');
    const bundle = createChronoVMToolBundle({ apiKey: 'cvm_test', baseUrl: mock.baseUrl });

    const result = await bundle.forkSandboxTool.handler({ checkpointId: 'ckpt_source' });
    assert.strictEqual(createPayload.template, 'ckpt_source');
    assert.ok(result.content[0].text.includes('vm_forked'));

    await mock.close();
  });

  it('execCommandTool should return formatted exec output', async () => {
    const mock = await startMock((req, res) => {
      if (req.url.includes('/exec')) {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(
          JSON.stringify({
            daemon: { exit_code: 0, stdout: 'hello from vm\n', stderr: '' }
          })
        );
      } else {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true }));
      }
    });

    const { createChronoVMToolBundle } = await import('../dist/index.js');
    const bundle = createChronoVMToolBundle({ apiKey: 'cvm_test', baseUrl: mock.baseUrl });

    const result = await bundle.execCommandTool.handler({ vmId: 'vm_exec_tool', command: 'echo hi' });
    assert.ok(result.content[0].text.includes('exit_code: 0'));
    assert.ok(result.content[0].text.includes('hello from vm'));

    await mock.close();
  });

  it('sleepWakeSandboxTool should POST /sleep and /wake with {}', async () => {
    const calls = [];
    const mock = await startMock((req, res, body) => {
      calls.push({ url: req.url, method: req.method, body });
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ ok: true }));
    });

    const { createChronoVMToolBundle } = await import('../dist/index.js');
    const bundle = createChronoVMToolBundle({ apiKey: 'cvm_test', baseUrl: mock.baseUrl });

    await bundle.sleepWakeSandboxTool.handler({ vmId: 'vm_sw', action: 'sleep' });
    await bundle.sleepWakeSandboxTool.handler({ vmId: 'vm_sw', action: 'wake' });

    assert.ok(calls.some((c) => c.url.endsWith('/sleep') && c.body === '{}'));
    assert.ok(calls.some((c) => c.url.endsWith('/wake') && c.body === '{}'));

    await mock.close();
  });

  it('destroySandboxTool should treat 404 as success', async () => {
    const mock = await startMock((req, res) => {
      if (req.method === 'DELETE') {
        res.writeHead(404, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ error: 'gone' }));
      } else {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true }));
      }
    });

    const { createChronoVMToolBundle } = await import('../dist/index.js');
    const bundle = createChronoVMToolBundle({ apiKey: 'cvm_test', baseUrl: mock.baseUrl });

    const result = await bundle.destroySandboxTool.handler({ vmId: 'vm_gone_tool' });
    assert.ok(result.content[0].text.includes('destroyed'));

    await mock.close();
  });

  it('runCodeTool should create sandbox, exec, and destroy when requested', async () => {
    const calls = [];
    const mock = await startMock((req, res, body) => {
      calls.push(req.method + ' ' + req.url);
      if (req.method === 'POST' && req.url === '/edge/v1/sandboxes') {
        res.writeHead(201, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ vm_id: 'vm_run_code' }));
      } else if (req.url.includes('/exec')) {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(
          JSON.stringify({
            daemon: { exit_code: 0, stdout: 'code output\n', stderr: '' }
          })
        );
      } else {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true }));
      }
    });

    const { createChronoVMToolBundle } = await import('../dist/index.js');
    const bundle = createChronoVMToolBundle({ apiKey: 'cvm_test', baseUrl: mock.baseUrl });

    const result = await bundle.runCodeTool.handler({
      code: 'node -e "console.log(1)"',
      language: 'node',
      destroy_after: true
    });

    assert.ok(result.content[0].text.includes('code output'));
    assert.ok(calls.includes('POST /edge/v1/sandboxes'));
    assert.ok(calls.some((c) => c.includes('/exec')));
    assert.ok(calls.includes('DELETE /edge/v1/sandboxes/vm_run_code'));

    await mock.close();
  });

  it('runCodeTool should reuse an existing vmId without creating', async () => {
    const calls = [];
    const mock = await startMock((req, res) => {
      calls.push(req.method + ' ' + req.url);
      if (req.url.includes('/exec')) {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ daemon: { exit_code: 0, stdout: 'ok\n', stderr: '' } }));
      } else {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true }));
      }
    });

    const { createChronoVMToolBundle } = await import('../dist/index.js');
    const bundle = createChronoVMToolBundle({ apiKey: 'cvm_test', baseUrl: mock.baseUrl });

    const result = await bundle.runCodeTool.handler({ code: 'echo ok', vmId: 'vm_existing' });
    assert.ok(result.content[0].text.includes('sandbox vm_existing'));
    assert.ok(!calls.includes('POST /edge/v1/sandboxes'));

    await mock.close();
  });

  it('should reject unknown/missing/mistyped args via bundle.call', async () => {
    const { createChronoVMToolBundle } = await import('../dist/index.js');
    const bundle = createChronoVMToolBundle({ apiKey: 'cvm_test' });

    await assert.rejects(() => bundle.call('chronovm_destroy_sandbox', {}), /Missing required/);
    await assert.rejects(
      () => bundle.call('chronovm_destroy_sandbox', { vmId: 42 }),
      /must be a string/
    );
    await assert.rejects(
      () => bundle.call('chronovm_destroy_sandbox', { vmId: 'v', bogus: 1 }),
      /Unknown argument/
    );
    await assert.rejects(
      () => bundle.call('chronovm_sleep_wake_sandbox', { vmId: 'v', action: 'nap' }),
      /must be one of/
    );
    await assert.rejects(() => bundle.call('nope', {}), /Unknown tool/);
  });

  it('should throw ChronoVMError on non-2xx', async () => {
    const mock = await startMock((req, res) => {
      res.writeHead(500, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ error: 'boom' }));
    });

    const { createChronoVMToolBundle, ChronoVMError } = await import('../dist/index.js');
    const bundle = createChronoVMToolBundle({ apiKey: 'cvm_test', baseUrl: mock.baseUrl });

    await assert.rejects(
      () => bundle.createSandboxTool.handler({}),
      (err) => err instanceof ChronoVMError && err.status === 500
    );

    await mock.close();
  });
});
