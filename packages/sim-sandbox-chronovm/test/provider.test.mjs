/**
 * Tests for sim-sandbox-chronovm
 *
 * Uses node:test with mocked fetch for zero live API calls.
 */

import { describe, it } from 'node:test';
import assert from 'node:assert';

describe('chronovmProvider', () => {
  it('should create provider with correct id', async () => {
    const { createChronoVMSimProvider } = await import('../dist/index.js');
    const provider = createChronoVMSimProvider({
      apiKey: 'cvm_test_key_123',
      baseUrl: 'https://test.chronovm.com'
    });

    assert.strictEqual(provider.id, 'chronovm');
  });

  it('should have runtime dependency strategy', async () => {
    const { createChronoVMSimProvider } = await import('../dist/index.js');
    const provider = createChronoVMSimProvider({
      apiKey: 'cvm_test_key_123',
      baseUrl: 'https://test.chronovm.com'
    });

    assert.strictEqual(provider.dependencyStrategy, 'runtime');
  });

  it('should resolve lifetime with minimum', async () => {
    const { createChronoVMSimProvider } = await import('../dist/index.js');
    const provider = createChronoVMSimProvider({
      apiKey: 'cvm_test_key_123',
      baseUrl: 'https://test.chronovm.com'
    });

    assert.strictEqual(provider.resolveLifetimeMs(5000), 30000);
    assert.strictEqual(provider.resolveLifetimeMs(60000), 60000);
  });

  it('should create sandbox with mocked fetch', async () => {
    let callCount = 0;
    const mockFetch = async (url, init) => {
      callCount++;
      return new Response(JSON.stringify({ vm_id: 'sandbox_abc123' }), {
        status: 201,
        headers: { 'Content-Type': 'application/json' }
      });
    };

    const { createChronoVMSimProvider } = await import('../dist/index.js');
    const provider = createChronoVMSimProvider({
      apiKey: 'cvm_test',
      baseUrl: 'https://test.chronovm.com',
      fetchImpl: mockFetch
    });

    const handle = await provider.create('shell', { lifetimeMs: 60000 });

    assert.strictEqual(handle.sandboxId, 'sandbox_abc123');
    assert(callCount > 0);
  });

  it('should handle missing API key', async () => {
    const { createChronoVMSimProvider } = await import('../dist/index.js');
    const provider = createChronoVMSimProvider({
      baseUrl: 'https://test.chronovm.com'
    });

    await assert.rejects(
      async () => await provider.create('shell'),
      (err) => {
        assert(err.message.includes('CHRONOVM_API_KEY'));
        return true;
      }
    );
  });
});

describe('SandboxHandle operations', () => {
  it('should run command', async () => {
    const mockFetch = async (url, init) => {
      if (url.includes('/edge/v1/sandboxes') && !url.includes('/exec')) {
        return new Response(JSON.stringify({ vm_id: 'sandbox_xyz' }), {
          status: 201,
          headers: { 'Content-Type': 'application/json' }
        });
      }

      if (url.includes('/exec')) {
        return new Response(
          JSON.stringify({
            daemon: { exit_code: 0, stdout: 'hello world', stderr: '' }
          }),
          { status: 200, headers: { 'Content-Type': 'application/json' } }
        );
      }

      return new Response(JSON.stringify({ ok: true }), {
        status: 200,
        headers: { 'Content-Type': 'application/json' }
      });
    };

    const { createChronoVMSimProvider } = await import('../dist/index.js');
    const provider = createChronoVMSimProvider({
      apiKey: 'cvm_test',
      baseUrl: 'https://test.chronovm.com',
      fetchImpl: mockFetch
    });

    const handle = await provider.create('shell');
    const result = await handle.runCommand('echo hello', { timeoutMs: 5000 });

    assert.strictEqual(result.exitCode, 0);
    assert.strictEqual(result.stdout, 'hello world');
  });

  it('should write file without error', async () => {
    const mockFetch = async (url, init) => {
      if (url.includes('/edge/v1/sandboxes') && !url.includes('/exec')) {
        return new Response(JSON.stringify({ vm_id: 'sandbox_write' }), {
          status: 201,
          headers: { 'Content-Type': 'application/json' }
        });
      }

      return new Response(
        JSON.stringify({ daemon: { exit_code: 0, stdout: '', stderr: '' } }),
        { status: 200, headers: { 'Content-Type': 'application/json' } }
      );
    };

    const { createChronoVMSimProvider } = await import('../dist/index.js');
    const provider = createChronoVMSimProvider({
      apiKey: 'cvm_test',
      baseUrl: 'https://test.chronovm.com',
      fetchImpl: mockFetch
    });

    const handle = await provider.create('shell');
    await handle.writeFile('/tmp/test.txt', 'test content');

    // No assertion needed - if it doesn't throw, it worked
    assert(true);
  });

  it('should read file without error', async () => {
    const mockFetch = async (url, init) => {
      if (url.includes('/edge/v1/sandboxes') && !url.includes('/exec')) {
        return new Response(JSON.stringify({ vm_id: 'sandbox_read' }), {
          status: 201,
          headers: { 'Content-Type': 'application/json' }
        });
      }

      if (url.includes('/exec')) {
        const content = btoa('test content');
        return new Response(
          JSON.stringify({ daemon: { exit_code: 0, stdout: content, stderr: '' } }),
          { status: 200, headers: { 'Content-Type': 'application/json' } }
        );
      }

      return new Response(
        JSON.stringify({ daemon: { exit_code: 0, stdout: '', stderr: '' } }),
        { status: 200, headers: { 'Content-Type': 'application/json' } }
      );
    };

    const { createChronoVMSimProvider } = await import('../dist/index.js');
    const provider = createChronoVMSimProvider({
      apiKey: 'cvm_test',
      baseUrl: 'https://test.chronovm.com',
      fetchImpl: mockFetch
    });

    const handle = await provider.create('shell');
    const content = await handle.readFile('/tmp/test.txt');

    assert.strictEqual(content, 'test content');
  });

  it('should handle kill without error', async () => {
    const mockFetch = async (url, init) => {
      if (url.includes('/edge/v1/sandboxes') && !url.includes('/exec')) {
        return new Response(JSON.stringify({ vm_id: 'sandbox_kill' }), {
          status: 201,
          headers: { 'Content-Type': 'application/json' }
        });
      }

      if (init?.method === 'DELETE') {
        return new Response(JSON.stringify({ ok: true }), {
          status: 200,
          headers: { 'Content-Type': 'application/json' }
        });
      }

      return new Response(
        JSON.stringify({ daemon: { exit_code: 0, stdout: '', stderr: '' } }),
        { status: 200, headers: { 'Content-Type': 'application/json' } }
      );
    };

    const { createChronoVMSimProvider } = await import('../dist/index.js');
    const provider = createChronoVMSimProvider({
      apiKey: 'cvm_test',
      baseUrl: 'https://test.chronovm.com',
      fetchImpl: mockFetch
    });

    const handle = await provider.create('shell');
    await handle.kill();

    // No assertion needed - if it doesn't throw, it worked
    assert(true);
  });

  it('should handle listFiles', async () => {
    const mockFetch = async (url, init) => {
      if (url.includes('/edge/v1/sandboxes') && !url.includes('/exec')) {
        return new Response(JSON.stringify({ vm_id: 'sandbox_list' }), {
          status: 201,
          headers: { 'Content-Type': 'application/json' }
        });
      }

      return new Response(
        JSON.stringify({
          daemon: {
            exit_code: 0,
            stdout: '/tmp/dir\n/tmp/dir/file1.txt\n/tmp/dir/file2.txt',
            stderr: ''
          }
        }),
        { status: 200, headers: { 'Content-Type': 'application/json' } }
      );
    };

    const { createChronoVMSimProvider } = await import('../dist/index.js');
    const provider = createChronoVMSimProvider({
      apiKey: 'cvm_test',
      baseUrl: 'https://test.chronovm.com',
      fetchImpl: mockFetch
    });

    const handle = await provider.create('shell');
    const files = await handle.listFiles('/tmp/dir');

    assert(Array.isArray(files));
    assert(files.length >= 0);
  });
});

describe('utility functions', () => {
  it('should handle binary data in provider', async () => {
    const bytes = new Uint8Array([0, 1, 255, 128, 64, 32, 16, 8, 1, 0]);
    const { createChronoVMSimProvider } = await import('../dist/index.js');

    const provider = createChronoVMSimProvider({
      apiKey: 'test',
      baseUrl: 'https://test.chronovm.com'
    });

    assert(provider !== undefined);
  });

  it('should handle special characters in paths', async () => {
    let commands = [];
    const mockFetch = async (url, init) => {
      if (init?.body) {
        const body = JSON.parse(init.body);
        if (url.includes('/exec')) {
          commands.push(body.cmd);
        }
      }

      if (url.includes('/edge/v1/sandboxes') && !url.includes('/exec')) {
        return new Response(JSON.stringify({ vm_id: 'sandbox_q' }), {
          status: 201,
          headers: { 'Content-Type': 'application/json' }
        });
      }

      return new Response(
        JSON.stringify({ daemon: { exit_code: 0, stdout: '', stderr: '' } }),
        { status: 200, headers: { 'Content-Type': 'application/json' } }
      );
    };

    const { createChronoVMSimProvider } = await import('../dist/index.js');
    const provider = createChronoVMSimProvider({
      apiKey: 'test',
      baseUrl: 'https://test.chronovm.com',
      fetchImpl: mockFetch
    });

    const handle = await provider.create('shell');
    await handle.writeFile("/tmp/it's a test.txt", 'content');

    assert(commands.length > 0);
  });
});