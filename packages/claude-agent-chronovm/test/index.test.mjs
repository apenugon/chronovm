import test from 'node:test';
import assert from 'node:assert/strict';
import { chronovmMcpServerConfig, createClaudeChronoVMToolkit } from '../dist/index.js';

function makeMockFetch() {
  const calls = [];
  const fetchImpl = async (url, init = {}) => {
    calls.push({ url: String(url), method: init.method });
    const u = String(url);
    if (u.endsWith('/edge/v1/sandboxes') && init.method === 'POST') {
      return new Response(JSON.stringify({ ok: true, vm_id: 'vm-claude-1' }), { status: 200 });
    }
    if (u.endsWith('/exec')) {
      const body = JSON.parse(init.body);
      return new Response(
        JSON.stringify({ ok: true, daemon: { ok: true, clean_stdout: `out:${body.cmd}\n`, stderr: '', exit_code: 0, elapsed_ms: 4.3 } }),
        { status: 200 },
      );
    }
    return new Response(JSON.stringify({ ok: true }), { status: 200 });
  };
  return { calls, fetchImpl };
}

test('chronovmMcpServerConfig returns Streamable HTTP MCP config with optional auth header', () => {
  const pub = chronovmMcpServerConfig({ apiKey: '' });
  assert.equal(pub.type, 'http');
  assert.equal(pub.url, 'https://chronovm.com/mcp');
  assert.equal(pub.headers, undefined);

  const authed = chronovmMcpServerConfig({ apiKey: 'cvm_123' });
  assert.equal(authed.headers.Authorization, 'Bearer cvm_123');
});

test('createClaudeChronoVMToolkit exposes 7 Anthropic tools and handles tool_use blocks', async () => {
  const { calls, fetchImpl } = makeMockFetch();
  const kit = createClaudeChronoVMToolkit({ apiKey: 'cvm_test', fetchImpl });
  assert.equal(kit.tools.length, 7);
  for (const t of kit.tools) {
    assert.equal(t.input_schema.type, 'object');
  }
  const resultBlock = await kit.handleToolUse({
    type: 'tool_use',
    id: 'toolu_01',
    name: 'chronovm_run_code',
    input: { cmd: 'echo claude' },
  });
  assert.equal(resultBlock.type, 'tool_result');
  assert.equal(resultBlock.tool_use_id, 'toolu_01');
  assert.equal(resultBlock.is_error, undefined);
  const parsed = JSON.parse(resultBlock.content);
  assert.equal(parsed.stdout, 'out:echo claude\n');
  assert.equal(calls.some((c) => c.method === 'DELETE'), true);
});
