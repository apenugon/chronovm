/**
 * Tests for opencode-workspace-chronovm
 *
 * Uses node:test with local http.createServer mock for zero live API calls.
 */

import { describe, it, before, after } from 'node:test';
import assert from 'node:assert';
import http from 'node:http';

describe('chronovmProvider factory', () => {
  it('should create provider with default options', async () => {
    const { createChronoVMWorkspaceProvider } = await import('../dist/index.js');
    const provider = createChronoVMWorkspaceProvider({
      apiKey: 'cvm_test_key_123',
      baseUrl: 'https://test.chronovm.com'
    });

    assert(provider.options !== undefined);
    assert.strictEqual(provider.options.shell, '/bin/bash');
  });

  it('should read CHRONOVM_API_KEY from environment', async () => {
    process.env.CHRONOVM_API_KEY = 'cvm_from_env';
    const { createChronoVMWorkspaceProvider } = await import('../dist/index.js');
    const provider = createChronoVMWorkspaceProvider({
      baseUrl: 'https://test.chronovm.com'
    });

    // Provider should be created successfully
    assert(provider !== undefined);
    delete process.env.CHRONOVM_API_KEY;
  });

  it('should use coding-agent template by default', async () => {
    let createPayload = null;
    const mockServer = http.createServer((req, res) => {
      let body = '';
      req.on('data', chunk => body += chunk);
      req.on('end', () => {
        if (req.url === '/edge/v1/sandboxes' && req.method === 'POST') {
          createPayload = JSON.parse(body);
          res.writeHead(201, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({ vm_id: 'vm_test123' }));
        } else {
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({ ok: true }));
        }
      });
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { createChronoVMWorkspaceProvider } = await import('../dist/index.js');
    const provider = createChronoVMWorkspaceProvider({
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    await provider.create({ workspaceID: 'test_workspace' });

    assert(createPayload !== null);
    assert.strictEqual(createPayload.template, 'coding-agent');
    mockServer.close();
  });
});

describe('WorkspaceProvider.create', () => {
  it('should create sandbox and return binding', async () => {
    const mockServer = http.createServer((req, res) => {
      let body = '';
      req.on('data', chunk => body += chunk);
      req.on('end', () => {
        if (req.url === '/edge/v1/sandboxes' && req.method === 'POST') {
          res.writeHead(201, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({ vm_id: 'vm_created_123' }));
        } else {
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({ ok: true }));
        }
      });
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { createChronoVMWorkspaceProvider } = await import('../dist/index.js');
    const provider = createChronoVMWorkspaceProvider({
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    const result = await provider.create({ workspaceID: 'ws_abc' });

    assert(result.binding !== undefined);
    assert.strictEqual(result.binding.vmId, 'vm_created_123');
    assert.strictEqual(result.binding.workspaceID, 'ws_abc');
    assert.strictEqual(result.binding.template, 'coding-agent');

    mockServer.close();
  });

  it('should extract vm_id from daemon.vm_id fallback', async () => {
    const mockServer = http.createServer((req, res) => {
      if (req.method === 'POST') {
        res.writeHead(201, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ daemon: { vm_id: 'vm_from_daemon' } }));
      } else {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true }));
      }
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { createChronoVMWorkspaceProvider } = await import('../dist/index.js');
    const provider = createChronoVMWorkspaceProvider({
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    const result = await provider.create({ workspaceID: 'ws_test' });
    assert.strictEqual(result.binding.vmId, 'vm_from_daemon');

    mockServer.close();
  });

  it('should fail when no API key provided', async () => {
    const { createChronoVMWorkspaceProvider } = await import('../dist/index.js');
    const provider = createChronoVMWorkspaceProvider({
      baseUrl: 'https://test.chronovm.com'
    });

    await assert.rejects(
      async () => await provider.create({ workspaceID: 'ws_no_key' }),
      (err) => {
        assert(err.message.includes('CHRONOVM_API_KEY'));
        return true;
      }
    );
  });
});

describe('WorkspaceProvider.connect', () => {
  it('should return environment driver with exec', async () => {
    const mockServer = http.createServer((req, res) => {
      req.on('data', () => {}); // consume body
      req.on('end', () => {
        if (req.url.includes('/wake')) {
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({ ok: true }));
        } else if (req.url.includes('/exec')) {
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({
            daemon: { exit_code: 0, stdout: 'hello world\n', stderr: '' }
          }));
        } else {
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({ ok: true }));
        }
      });
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { createChronoVMWorkspaceProvider } = await import('../dist/index.js');
    const provider = createChronoVMWorkspaceProvider({
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    const driver = await provider.connect({
      workspaceID: 'ws_connect',
      binding: {
        workspaceID: 'ws_connect',
        vmId: 'vm_connect_test',
        createdAt: Date.now(),
        template: 'coding-agent'
      },
      saveBinding: async () => {}
    });

    assert(driver !== undefined);
    assert(driver.exec !== undefined);

    const result = await driver.exec('echo hello');
    assert.strictEqual(result.exitCode, 0);
    assert.strictEqual(result.stdout, 'hello world\n');

    mockServer.close();
  });

  it('should handle __CMD_DONE__ sentinel', async () => {
    const mockServer = http.createServer((req, res) => {
      req.on('data', () => {}); // consume body
      req.on('end', () => {
        if (req.url.includes('/exec')) {
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({
            daemon: {
              exit_code: 42,
              stdout: 'output line 1\noutput line 2\n__CMD_DONE__:42\n',
              stderr: ''
            }
          }));
        } else if (req.url.includes('/wake')) {
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({ ok: true }));
        } else {
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({ ok: true }));
        }
      });
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { createChronoVMWorkspaceProvider } = await import('../dist/index.js');
    const provider = createChronoVMWorkspaceProvider({
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    const driver = await provider.connect({
      workspaceID: 'ws_sentinel',
      binding: {
        workspaceID: 'ws_sentinel',
        vmId: 'vm_sentinel_test',
        createdAt: Date.now(),
        template: 'coding-agent'
      },
      saveBinding: async () => {}
    });

    const result = await driver.exec('test command');
    assert.strictEqual(result.exitCode, 42);
    assert.strictEqual(result.stdout, 'output line 1\noutput line 2');

    mockServer.close();
  });

  it('should handle __OC_EXIT__ sentinel', async () => {
    const mockServer = http.createServer((req, res) => {
      req.on('data', () => {}); // consume body
      req.on('end', () => {
        if (req.url.includes('/exec')) {
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({
            daemon: {
              exit_code: 0,
              stdout: 'inner output\n__OC_EXIT__:7\n__CMD_DONE__:0\n',
              stderr: ''
            }
          }));
        } else if (req.url.includes('/wake')) {
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({ ok: true }));
        } else {
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({ ok: true }));
        }
      });
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { createChronoVMWorkspaceProvider } = await import('../dist/index.js');
    const provider = createChronoVMWorkspaceProvider({
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    const driver = await provider.connect({
      workspaceID: 'ws_oc_exit',
      binding: {
        workspaceID: 'ws_oc_exit',
        vmId: 'vm_oc_exit_test',
        createdAt: Date.now(),
        template: 'coding-agent'
      },
      saveBinding: async () => {}
    });

    const result = await driver.exec('nested command');
    assert.strictEqual(result.exitCode, 7);
    assert.strictEqual(result.stdout, 'inner output');

    mockServer.close();
  });

  it('should read file successfully', async () => {
    const mockServer = http.createServer((req, res) => {
      req.on('data', () => {}); // consume body
      req.on('end', () => {
        if (req.url.includes('/exec') && req.method === 'POST') {
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({
            daemon: { exit_code: 0, stdout: 'file contents\n', stderr: '' }
          }));
        } else if (req.url.includes('/wake')) {
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({ ok: true }));
        } else {
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({ ok: true }));
        }
      });
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { createChronoVMWorkspaceProvider } = await import('../dist/index.js');
    const provider = createChronoVMWorkspaceProvider({
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    const driver = await provider.connect({
      workspaceID: 'ws_read',
      binding: {
        workspaceID: 'ws_read',
        vmId: 'vm_read_test',
        createdAt: Date.now(),
        template: 'coding-agent'
      },
      saveBinding: async () => {}
    });

    const content = await driver.readFile('/test/file.txt');
    assert.strictEqual(content, 'file contents\n');

    mockServer.close();
  });

  it('should write file successfully', async () => {
    let writeExecuted = false;
    const mockServer = http.createServer((req, res) => {
      req.on('data', () => {}); // consume body
      req.on('end', () => {
        if (req.url.includes('/exec') && !writeExecuted) {
          writeExecuted = true;
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({
            daemon: { exit_code: 0, stdout: '', stderr: '' }
          }));
        } else if (req.url.includes('/wake')) {
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({ ok: true }));
        } else {
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({ ok: true }));
        }
      });
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { createChronoVMWorkspaceProvider } = await import('../dist/index.js');
    const provider = createChronoVMWorkspaceProvider({
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    const driver = await provider.connect({
      workspaceID: 'ws_write',
      binding: {
        workspaceID: 'ws_write',
        vmId: 'vm_write_test',
        createdAt: Date.now(),
        template: 'coding-agent'
      },
      saveBinding: async () => {}
    });

    await driver.writeFile('/test/new.txt', 'new content');
    assert(writeExecuted);

    mockServer.close();
  });
});

describe('WorkspaceProvider.suspendForIdle', () => {
  it('should checkpoint and sleep sandbox', async () => {
    let checkpointed = false;
    let slept = false;
    let bindingSaved = null;

    const mockServer = http.createServer((req, res) => {
      req.on('data', () => {}); // consume body
      req.on('end', () => {
        if (req.url.includes('/checkpoint')) {
          checkpointed = true;
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({ daemon: { ckpt_id: 'ckpt_123' } }));
        } else if (req.url.includes('/sleep')) {
          slept = true;
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({ ok: true }));
        } else {
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({ ok: true }));
        }
      });
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { createChronoVMWorkspaceProvider } = await import('../dist/index.js');
    const provider = createChronoVMWorkspaceProvider({
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    await provider.suspendForIdle({
      workspaceID: 'ws_suspend',
      binding: {
        workspaceID: 'ws_suspend',
        vmId: 'vm_suspend_test',
        createdAt: Date.now(),
        template: 'coding-agent'
      },
      saveBinding: async (binding) => {
        bindingSaved = binding;
      }
    });

    assert(checkpointed);
    assert(slept);
    assert(bindingSaved !== null);
    assert.strictEqual(bindingSaved.checkpointId, 'ckpt_123');

    mockServer.close();
  });
});

describe('WorkspaceProvider.destroy', () => {
  it('should delete sandbox idempotently', async () => {
    let deleteCalled = false;

    const mockServer = http.createServer((req, res) => {
      if (req.method === 'DELETE') {
        deleteCalled = true;
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true }));
      } else {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true }));
      }
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { createChronoVMWorkspaceProvider } = await import('../dist/index.js');
    const provider = createChronoVMWorkspaceProvider({
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    await provider.destroy({
      workspaceID: 'ws_destroy',
      binding: {
        workspaceID: 'ws_destroy',
        vmId: 'vm_destroy_test',
        createdAt: Date.now(),
        template: 'coding-agent'
      }
    });

    assert(deleteCalled);
    mockServer.close();
  });

  it('should treat 404 as success (idempotent)', async () => {
    const mockServer = http.createServer((req, res) => {
      if (req.method === 'DELETE') {
        res.writeHead(404, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ error: 'not found' }));
      } else {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true }));
      }
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { createChronoVMWorkspaceProvider } = await import('../dist/index.js');
    const provider = createChronoVMWorkspaceProvider({
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    // Should not throw
    await provider.destroy({
      workspaceID: 'ws_404',
      binding: {
        workspaceID: 'ws_404',
        vmId: 'vm_already_gone',
        createdAt: Date.now(),
        template: 'coding-agent'
      }
    });

    mockServer.close();
  });

  it('should handle null binding gracefully', async () => {
    const { createChronoVMWorkspaceProvider } = await import('../dist/index.js');
    const provider = createChronoVMWorkspaceProvider({
      apiKey: 'cvm_test',
      baseUrl: 'https://test.chronovm.com'
    });

    // Should not throw
    await provider.destroy({
      workspaceID: 'ws_null',
      binding: null
    });
  });
});

describe('Registry', () => {
  it('should register and retrieve providers', async () => {
    const { registry, createChronoVMWorkspaceProvider } = await import('../dist/index.js');

    const chronovm = createChronoVMWorkspaceProvider({
      apiKey: 'cvm_test',
      baseUrl: 'https://test.chronovm.com'
    });

    const reg = registry({ chronovm });

    const found = reg.get('chronovm');
    assert(found !== undefined);
    assert.strictEqual(found, chronovm);

    const notFound = reg.get('nonexistent');
    assert.strictEqual(notFound, undefined);
  });
});

describe('Error handling', () => {
  it('should throw ChronoVMError on non-2xx response', async () => {
    const mockServer = http.createServer((req, res) => {
      if (req.method === 'POST') {
        res.writeHead(500, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ error: 'internal server error' }));
      } else {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ ok: true }));
      }
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { createChronoVMWorkspaceProvider, ChronoVMError } = await import('../dist/index.js');
    const provider = createChronoVMWorkspaceProvider({
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    await assert.rejects(
      async () => await provider.create({ workspaceID: 'ws_error' }),
      (err) => {
        assert(err instanceof ChronoVMError);
        assert.strictEqual(err.status, 500);
        return true;
      }
    );

    mockServer.close();
  });
});