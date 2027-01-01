/**
 * Tests for fastmcp-ts-chronovm
 *
 * Uses node:test with local http.createServer mock for zero live API calls.
 */

import { describe, it, before, after } from 'node:test';
import assert from 'node:assert';
import http from 'node:http';

describe('createChronoVMClient', () => {
  it('should create client with default options', async () => {
    const { createChronoVMClient } = await import('../dist/index.js');
    const client = createChronoVMClient({
      apiKey: 'cvm_test_key_123',
      baseUrl: 'https://test.chronovm.com'
    });

    assert.strictEqual(client.baseUrl, 'https://test.chronovm.com');
    assert.strictEqual(client.template, 'coding-agent');
    assert.strictEqual(client.vcpus, 1);
    assert.strictEqual(client.memoryMb, 2048);
  });

  it('should read CHRONOVM_API_KEY from environment', async () => {
    process.env.CHRONOVM_API_KEY = 'cvm_from_env';
    const { createChronoVMClient } = await import('../dist/index.js');
    const client = createChronoVMClient({
      baseUrl: 'https://test.chronovm.com'
    });

    assert(client !== undefined);
    delete process.env.CHRONOVM_API_KEY;
  });

  it('should use coding-agent template by default', async () => {
    let createPayload = null;
    const mockServer = http.createServer((req, res) => {
      let body = '';
      req.on('data', chunk => body += chunk);
      req.on('end', () => {
        res.writeHead(200, { 'Content-Type': 'application/json', 'Connection': 'close' });
        if (req.url === '/edge/v1/sandboxes' && req.method === 'POST') {
          createPayload = JSON.parse(body);
          res.end(JSON.stringify({ vm_id: 'vm_test123' }));
        } else {
          res.end(JSON.stringify({ ok: true }));
        }
      });
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { createChronoVMClient } = await import('../dist/index.js');
    const client = createChronoVMClient({
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    await client.createSandbox('coding-agent');

    assert(createPayload !== null);
    assert.strictEqual(createPayload.template, 'coding-agent');
    mockServer.close();
  });
});

describe('createSandbox', () => {
  it('should create sandbox and return vm_id', async () => {
    const mockServer = http.createServer((req, res) => {
      let body = '';
      req.on('data', chunk => body += chunk);
      req.on('end', () => {
        res.writeHead(201, { 'Content-Type': 'application/json', 'Connection': 'close' });
        if (req.url === '/edge/v1/sandboxes' && req.method === 'POST') {
          res.end(JSON.stringify({ vm_id: 'vm_created_123' }));
        } else {
          res.end(JSON.stringify({ ok: true }));
        }
      });
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { createChronoVMClient } = await import('../dist/index.js');
    const client = createChronoVMClient({
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    const vmId = await client.createSandbox('coding-agent');

    assert.strictEqual(vmId, 'vm_created_123');
    mockServer.close();
  });

  it('should extract vm_id from daemon.vm_id fallback', async () => {
    const mockServer = http.createServer((req, res) => {
      if (req.method === 'POST') {
        req.on('data', () => {});
        req.on('end', () => {
          res.writeHead(201, { 'Content-Type': 'application/json', 'Connection': 'close' });
          res.end(JSON.stringify({ daemon: { vm_id: 'vm_from_daemon' } }));
        });
      } else {
        res.writeHead(200, { 'Content-Type': 'application/json', 'Connection': 'close' });
        res.end(JSON.stringify({ ok: true }));
      }
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { createChronoVMClient } = await import('../dist/index.js');
    const client = createChronoVMClient({
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    const vmId = await client.createSandbox('coding-agent');
    assert.strictEqual(vmId, 'vm_from_daemon');
    mockServer.close();
  });

  it('should fork from checkpoint when provided', async () => {
    let forkPayload = null;
    const mockServer = http.createServer((req, res) => {
      let body = '';
      req.on('data', chunk => body += chunk);
      req.on('end', () => {
        res.writeHead(201, { 'Content-Type': 'application/json', 'Connection': 'close' });
        if (req.url === '/edge/v1/sandboxes' && req.method === 'POST') {
          forkPayload = JSON.parse(body);
          res.end(JSON.stringify({ vm_id: 'vm_forked_456' }));
        } else {
          res.end(JSON.stringify({ ok: true }));
        }
      });
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { createChronoVMClient } = await import('../dist/index.js');
    const client = createChronoVMClient({
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    await client.createSandbox('ckpt_123');

    assert(forkPayload !== null);
    assert.strictEqual(forkPayload.template, 'ckpt_123');
    mockServer.close();
  });

  it('should fail when no API key provided', async () => {
    const { createChronoVMClient, ChronoVMError } = await import('../dist/index.js');
    const client = createChronoVMClient({
      baseUrl: 'https://test.chronovm.com'
    });

    await assert.rejects(
      async () => await client.createSandbox('coding-agent'),
      (err) => {
        assert(err instanceof ChronoVMError);
        assert(err.message.includes('CHRONOVM_API_KEY'));
        assert.strictEqual(err.status, 401);
        return true;
      }
    );
  });
});

describe('execCommand', () => {
  it('should execute command and return exit code', async () => {
    const mockServer = http.createServer((req, res) => {
      req.on('data', () => {});
      req.on('end', () => {
        res.writeHead(200, { 'Content-Type': 'application/json', 'Connection': 'close' });
        if (req.url.includes('/exec')) {
          res.end(JSON.stringify({
            daemon: { exit_code: 0, stdout: 'hello world\n', stderr: '' }
          }));
        } else {
          res.end(JSON.stringify({ ok: true }));
        }
      });
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { createChronoVMClient } = await import('../dist/index.js');
    const client = createChronoVMClient({
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    const result = await client.execCommand('vm_test', 'echo hello');
    assert.strictEqual(result.exitCode, 0);
    assert.strictEqual(result.stdout, 'hello world\n');

    mockServer.close();
  });

  it('should parse __FM_EXIT__ sentinel', async () => {
    const mockServer = http.createServer((req, res) => {
      req.on('data', () => {});
      req.on('end', () => {
        res.writeHead(200, { 'Content-Type': 'application/json', 'Connection': 'close' });
        if (req.url.includes('/exec')) {
          res.end(JSON.stringify({
            daemon: {
              exit_code: 0,
              stdout: 'output line 1\noutput line 2\n__FM_EXIT__:42\n__CMD_DONE__:0\n',
              stderr: ''
            }
          }));
        } else {
          res.end(JSON.stringify({ ok: true }));
        }
      });
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { createChronoVMClient } = await import('../dist/index.js');
    const client = createChronoVMClient({
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    const result = await client.execCommand('vm_test', 'test command');
    assert.strictEqual(result.exitCode, 42);
    assert.strictEqual(result.stdout, 'output line 1\noutput line 2');

    mockServer.close();
  });

  it('should handle __CMD_DONE__ sentinel only', async () => {
    const mockServer = http.createServer((req, res) => {
      req.on('data', () => {});
      req.on('end', () => {
        res.writeHead(200, { 'Content-Type': 'application/json', 'Connection': 'close' });
        if (req.url.includes('/exec')) {
          res.end(JSON.stringify({
            daemon: {
              exit_code: 7,
              stdout: 'test output\n__CMD_DONE__:7\n',
              stderr: ''
            }
          }));
        } else {
          res.end(JSON.stringify({ ok: true }));
        }
      });
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { createChronoVMClient } = await import('../dist/index.js');
    const client = createChronoVMClient({
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    const result = await client.execCommand('vm_test', 'test');
    assert.strictEqual(result.exitCode, 7);
    assert.strictEqual(result.stdout, 'test output');

    mockServer.close();
  });
});

describe('sleepSandbox', () => {
  it('should sleep sandbox with empty body', async () => {
    let sleepCalled = false;
    let sleepPayload = null;

    const mockServer = http.createServer((req, res) => {
      let body = '';
      req.on('data', chunk => body += chunk);
      req.on('end', () => {
        res.writeHead(200, { 'Content-Type': 'application/json', 'Connection': 'close' });
        if (req.url.includes('/sleep')) {
          sleepCalled = true;
          sleepPayload = JSON.parse(body);
          res.end(JSON.stringify({ ok: true }));
        } else {
          res.end(JSON.stringify({ ok: true }));
        }
      });
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { createChronoVMClient } = await import('../dist/index.js');
    const client = createChronoVMClient({
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    await client.sleepSandbox('vm_sleep_test');

    assert(sleepCalled);
    assert.strictEqual(sleepPayload !== null, true);
    mockServer.close();
  });
});

describe('wakeSandbox', () => {
  it('should wake sandbox', async () => {
    let wakeCalled = false;

    const mockServer = http.createServer((req, res) => {
      req.on('data', () => {});
      req.on('end', () => {
        res.writeHead(200, { 'Content-Type': 'application/json', 'Connection': 'close' });
        if (req.url.includes('/wake')) {
          wakeCalled = true;
          res.end(JSON.stringify({ ok: true }));
        } else {
          res.end(JSON.stringify({ ok: true }));
        }
      });
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { createChronoVMClient } = await import('../dist/index.js');
    const client = createChronoVMClient({
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    await client.wakeSandbox('vm_wake_test');

    assert(wakeCalled);
    mockServer.close();
  });
});

describe('deleteSandbox', () => {
  it('should delete sandbox idempotently', async () => {
    let deleteCalled = false;

    const mockServer = http.createServer((req, res) => {
      if (req.method === 'DELETE') {
        req.on('data', () => {});
        req.on('end', () => {
          deleteCalled = true;
          res.writeHead(200, { 'Content-Type': 'application/json', 'Connection': 'close' });
          res.end(JSON.stringify({ ok: true }));
        });
      } else {
        req.on('data', () => {});
        req.on('end', () => {
          res.writeHead(200, { 'Content-Type': 'application/json', 'Connection': 'close' });
          res.end(JSON.stringify({ ok: true }));
        });
      }
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { createChronoVMClient } = await import('../dist/index.js');
    const client = createChronoVMClient({
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    await client.deleteSandbox('vm_delete_test');

    assert(deleteCalled);
    mockServer.close();
  });

  it('should treat 404 as success (idempotent)', async () => {
    const mockServer = http.createServer((req, res) => {
      req.on('data', () => {});
      req.on('end', () => {
        if (req.method === 'DELETE') {
          res.writeHead(404, { 'Content-Type': 'application/json', 'Connection': 'close' });
          res.end(JSON.stringify({ error: 'not found' }));
        } else {
          res.writeHead(200, { 'Content-Type': 'application/json', 'Connection': 'close' });
          res.end(JSON.stringify({ ok: true }));
        }
      });
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { createChronoVMClient } = await import('../dist/index.js');
    const client = createChronoVMClient({
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    // Should not throw
    await client.deleteSandbox('vm_already_gone');

    mockServer.close();
  });
});

describe('readFile', () => {
  it('should read file from sandbox', async () => {
    const mockServer = http.createServer((req, res) => {
      req.on('data', () => {});
      req.on('end', () => {
        res.writeHead(200, { 'Content-Type': 'application/json', 'Connection': 'close' });
        if (req.url.includes('/exec')) {
          res.end(JSON.stringify({
            daemon: {
              exit_code: 0,
              stdout: '__FILE_B64__:' + Buffer.from('file contents\n').toString('base64'),
              stderr: ''
            }
          }));
        } else {
          res.end(JSON.stringify({ ok: true }));
        }
      });
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { createChronoVMClient } = await import('../dist/index.js');
    const client = createChronoVMClient({
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    const content = await client.readFile('vm_test', '/test/file.txt');
    assert.strictEqual(content, 'file contents\n');

    mockServer.close();
  });
});

describe('writeFile', () => {
  it('should write file to sandbox', async () => {
    let writeExecuted = false;

    const mockServer = http.createServer((req, res) => {
      req.on('data', () => {});
      req.on('end', () => {
        res.writeHead(200, { 'Content-Type': 'application/json', 'Connection': 'close' });
        if (req.url.includes('/exec') && !writeExecuted) {
          writeExecuted = true;
          res.end(JSON.stringify({
            daemon: { exit_code: 0, stdout: '', stderr: '' }
          }));
        } else {
          res.end(JSON.stringify({ ok: true }));
        }
      });
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { createChronoVMClient } = await import('../dist/index.js');
    const client = createChronoVMClient({
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    await client.writeFile('vm_test', '/test/new.txt', 'new content');
    assert(writeExecuted);

    mockServer.close();
  });
});

describe('createChronoVMTools', () => {
  it('should create 7 tools', async () => {
    const { createChronoVMClient, createChronoVMTools } = await import('../dist/index.js');
    const client = createChronoVMClient({
      apiKey: 'cvm_test',
      baseUrl: 'https://test.chronovm.com'
    });

    const tools = createChronoVMTools(client);

    assert.strictEqual(tools.length, 7);
    assert.strictEqual(tools[0].name, 'chronovm_create_sandbox');
    assert.strictEqual(tools[1].name, 'chronovm_exec');
    assert.strictEqual(tools[2].name, 'chronovm_sleep');
    assert.strictEqual(tools[3].name, 'chronovm_wake');
    assert.strictEqual(tools[4].name, 'chronovm_delete');
    assert.strictEqual(tools[5].name, 'chronovm_read_file');
    assert.strictEqual(tools[6].name, 'chronovm_write_file');
  });

  it('should have proper annotations on each tool', async () => {
    const { createChronoVMClient, createChronoVMTools } = await import('../dist/index.js');
    const client = createChronoVMClient({
      apiKey: 'cvm_test',
      baseUrl: 'https://test.chronovm.com'
    });

    const tools = createChronoVMTools(client);

    for (const tool of tools) {
      assert(tool.annotations !== undefined, `Tool ${tool.name} missing annotations`);
      assert(tool.annotations.title !== undefined, `Tool ${tool.name} missing title`);
    }
  });
});

describe('registerChronoVMTools', () => {
  it('should register all 7 tools on server', async () => {
    const mockServer = http.createServer((req, res) => {
      req.on('data', () => {});
      req.on('end', () => {
        res.writeHead(200, { 'Content-Type': 'application/json', 'Connection': 'close' });
        res.end(JSON.stringify({ vm_id: 'vm_test' }));
      });
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { registerChronoVMTools } = await import('../dist/index.js');

    const registeredTools = [];
    const server = {
      addTool(tool) {
        registeredTools.push(tool);
      }
    };

    registerChronoVMTools(server, {
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    assert.strictEqual(registeredTools.length, 7);
    mockServer.close();
  });
});

describe('createChronoVMFastMCPTools', () => {
  it('should return 7 tools without registering', async () => {
    const { createChronoVMFastMCPTools } = await import('../dist/index.js');

    const tools = createChronoVMFastMCPTools({
      apiKey: 'cvm_test',
      baseUrl: 'https://test.chronovm.com'
    });

    assert.strictEqual(tools.length, 7);
    assert.strictEqual(tools[0].name, 'chronovm_create_sandbox');
  });
});

describe('Error handling', () => {
  it('should throw ChronoVMError on non-2xx response', async () => {
    const mockServer = http.createServer((req, res) => {
      req.on('data', () => {});
      req.on('end', () => {
        res.writeHead(500, { 'Content-Type': 'application/json', 'Connection': 'close' });
        res.end(JSON.stringify({ error: 'internal server error' }));
      });
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { createChronoVMClient, ChronoVMError } = await import('../dist/index.js');
    const client = createChronoVMClient({
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    await assert.rejects(
      async () => await client.createSandbox('coding-agent'),
      (err) => {
        assert(err instanceof ChronoVMError);
        assert.strictEqual(err.status, 500);
        return true;
      }
    );

    mockServer.close();
  });

  it('tool exec should handle errors gracefully', async () => {
    const mockServer = http.createServer((req, res) => {
      req.on('data', () => {});
      req.on('end', () => {
        res.writeHead(500, { 'Content-Type': 'application/json', 'Connection': 'close' });
        res.end(JSON.stringify({ error: 'exec failed' }));
      });
    });

    await new Promise(resolve => mockServer.listen(0, resolve));
    const port = mockServer.address().port;

    const { createChronoVMClient, createChronoVMTools } = await import('../dist/index.js');
    const client = createChronoVMClient({
      apiKey: 'cvm_test',
      baseUrl: `http://localhost:${port}`
    });

    const tools = createChronoVMTools(client);
    const execTool = tools.find(t => t.name === 'chronovm_exec');

    assert(execTool !== undefined);

    const result = await execTool.execute(
      { vmId: 'vm_test', command: 'echo hello' },
      { client: null, signal: new AbortController().signal }
    );

    assert(result.isError === true);
    assert(result.content[0].text.includes('Exec failed'));

    mockServer.close();
  });
});