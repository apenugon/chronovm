/**
 * Zero-dependency MCP tool bundle adapter for punkpeye/fastmcp backed by ChronoVM
 * bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.
 *
 * Implements 7 tools matching fastmcp's server.addTool(...) contract:
 * - chronovm_create_sandbox: provision a new microVM
 * - chronovm_exec: execute command in sandbox
 * - chronovm_sleep: suspend sandbox (checkpoint)
 * - chronovm_wake: resume suspended sandbox
 * - chronovm_delete: idempotent cleanup (404 OK)
 * - chronovm_read_file: read file from sandbox
 * - chronovm_write_file: write file to sandbox
 *
 * Uses Web-standard fetch, TextEncoder/TextDecoder, no @types/node needed.
 */

// ──────────────────────────────────────────────────────────────────────────────
// Types and interfaces (matching FastMCP's addTool contract)
// ──────────────────────────────────────────────────────────────────────────────

export interface ChronoVMOptions {
  /** ChronoVM API key. Defaults to CHRONOVM_API_KEY env var. */
  readonly apiKey?: string;
  /** ChronoVM Edge base URL. Defaults to 'https://chronovm.com'. */
  readonly baseUrl?: string;
  /** Template name. Defaults to 'coding-agent'. */
  readonly template?: string;
  /** vCPUs (1..32). Defaults to 1. */
  readonly vcpus?: number;
  /** Memory in MiB. Defaults to 2048. */
  readonly memoryMb?: number;
  /** Default HTTP timeout in ms. Defaults to 30000. */
  readonly timeoutMs?: number;
  /** Optional custom `fetch` implementation for tests. */
  readonly fetchImpl?: typeof fetch;
}

export interface ChronoVMClient {
  readonly baseUrl: string;
  readonly template: string;
  readonly vcpus: number;
  readonly memoryMb: number;
  readonly timeoutMs: number;
  createSandbox(templateOrCheckpointId: string): Promise<string>;
  execCommand(
    vmId: string,
    command: string,
    timeoutMs?: number,
    signal?: AbortSignal
  ): Promise<{ stdout: string; stderr: string; exitCode: number; timedOut?: boolean }>;
  sleepSandbox(vmId: string): Promise<void>;
  wakeSandbox(vmId: string): Promise<void>;
  deleteSandbox(vmId: string): Promise<void>;
  readFile(vmId: string, path: string): Promise<string>;
  writeFile(vmId: string, path: string, content: string): Promise<void>;
}

export type FastMCPTool = {
  readonly name: string;
  readonly description: string;
  readonly parameters: {
    readonly type: 'object';
    readonly properties: Record<string, unknown>;
    readonly required?: string[];
  };
  readonly annotations?: {
    readonly title?: string;
    readonly readOnlyHint?: boolean;
    readonly destructiveHint?: boolean;
    readonly idempotentHint?: boolean;
    readonly openWorldHint?: boolean;
  };
  readonly execute: (
    args: Record<string, unknown>,
    context: ToolContext
  ) => Promise<ToolResult>;
};

export interface ToolContext {
  readonly client: unknown;
  readonly signal: AbortSignal;
}

export type ToolResult = {
  readonly content: Array<{
    readonly type: 'text';
    readonly text: string;
  }>;
  readonly isError?: boolean;
  readonly structuredContent?: Record<string, unknown>;
};

// ──────────────────────────────────────────────────────────────────────────────
// Error class
// ──────────────────────────────────────────────────────────────────────────────

export class ChronoVMError extends Error {
  public readonly status: number;

  constructor(message: string, status: number) {
    super(message);
    this.name = 'ChronoVMError';
    this.status = status;
  }
}

// ──────────────────────────────────────────────────────────────────────────────
// Utility functions (zero-dep, Web standard)
// ──────────────────────────────────────────────────────────────────────────────

function readEnv(name: string): string | undefined {
  const proc = (globalThis as { process?: { env?: Record<string, string | undefined> } }).process;
  return proc?.env?.[name];
}

function shellQuote(s: string): string {
  return `'${s.replace(/'/g, "'\\''")}'`;
}

function utf8ToBase64(s: string): string {
  const bytes = new TextEncoder().encode(s);
  let binary = '';
  for (let i = 0; i < bytes.length; i += 0x8000) {
    binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  }
  return btoa(binary);
}

function base64ToUtf8(b64: string): string {
  const binary = atob(b64.replace(/\s+/g, ''));
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    bytes[i] = binary.charCodeAt(i);
  }
  return new TextDecoder().decode(bytes);
}

function textResult(text: string): ToolResult {
  return { content: [{ text, type: 'text' }] };
}

function errorResult(message: string, structured?: Record<string, unknown>): ToolResult {
  return {
    content: [{ text: message, type: 'text' }],
    isError: true,
    ...(structured ? { structuredContent: structured } : {})
  };
}

// ──────────────────────────────────────────────────────────────────────────────
// ChronoVMClient implementation
// ──────────────────────────────────────────────────────────────────────────────

export function createChronoVMClient(options: ChronoVMOptions = {}): ChronoVMClient {
  const apiKey = options.apiKey ?? readEnv('CHRONOVM_API_KEY') ?? '';
  const baseUrl = (options.baseUrl ?? readEnv('CHRONOVM_BASE_URL') ?? 'https://chronovm.com').replace(/\/+$/, '');
  const template = options.template ?? 'coding-agent';
  const vcpus = options.vcpus ?? 1;
  const memoryMb = options.memoryMb ?? 2048;
  const defaultTimeoutMs = options.timeoutMs ?? 30_000;
  const fetchFn = options.fetchImpl ?? globalThis.fetch;

  async function apiRequest(
    method: string,
    path: string,
    body?: Record<string, unknown>,
    timeoutMs: number = defaultTimeoutMs,
    externalSignal?: AbortSignal,
    allow404 = false
  ): Promise<Record<string, unknown>> {
    if (!apiKey) {
      throw new ChronoVMError(
        'CHRONOVM_API_KEY is required (free $5 starter key at https://chronovm.com/studio?tab=billing&mode=register)',
        401
      );
    }

    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), timeoutMs);
    const onAbort = () => controller.abort();

    if (externalSignal) {
      if (externalSignal.aborted) controller.abort();
      else externalSignal.addEventListener('abort', onAbort, { once: true });
    }

    try {
      const headers: Record<string, string> = {
        Authorization: `Bearer ${apiKey}`,
        Accept: 'application/json'
      };
      const init: RequestInit = { method, headers, signal: controller.signal };

      if (body !== undefined) {
        headers['Content-Type'] = 'application/json';
        init.body = JSON.stringify(body);
      }

      const res = await fetchFn(`${baseUrl}${path}`, init);

      if (allow404 && res.status === 404) {
        return { ok: true, alreadyGone: true };
      }

      const text = await res.text();
      if (!res.ok) {
        throw new ChronoVMError(`ChronoVM ${method} ${path} failed (${res.status})`, res.status);
      }

      if (!text.trim()) return { ok: true };
      return JSON.parse(text) as Record<string, unknown>;
    } finally {
      clearTimeout(timer);
      if (externalSignal) externalSignal.removeEventListener('abort', onAbort);
    }
  }

  async function createSandbox(templateOrCheckpointId: string): Promise<string> {
    const payload: Record<string, unknown> = {
      template: templateOrCheckpointId,
      vcpus,
      memory_mb: memoryMb
    };

    const raw = await apiRequest('POST', '/edge/v1/sandboxes', payload);
    const daemon = (raw.daemon ?? {}) as Record<string, unknown>;
    const id = String(raw.vm_id ?? raw.id ?? daemon.vm_id ?? '');

    if (!id) throw new ChronoVMError('ChronoVM create returned empty vm_id', 502);
    return id;
  }

  async function execCommand(
    vmId: string,
    command: string,
    timeoutMs: number = defaultTimeoutMs,
    signal?: AbortSignal
  ): Promise<{ stdout: string; stderr: string; exitCode: number; timedOut?: boolean }> {
    const timeoutSec = Math.max(1, Math.min(600, Math.ceil(timeoutMs / 1000)));
    const wrapped = `(${command})\n__rc=$?; printf '\\n__FM_EXIT__:%s\\n' "$__rc"`;
    const raw = await apiRequest(
      'POST',
      `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/exec`,
      { command: wrapped },
      Math.max(defaultTimeoutMs, (timeoutSec + 5) * 1000),
      signal
    );

    const daemon = (raw.daemon ?? {}) as Record<string, unknown>;
    const rawStdout = String(daemon.clean_stdout ?? daemon.stdout ?? raw.stdout ?? '');

    // Check for __FM_EXIT__:<code> sentinel
    const fmExitMatch = rawStdout.match(/(?:^|\r?\n)__FM_EXIT__:(-?\d+)(?:\r?\n|$)/);
    const fmExitCode = fmExitMatch ? Number.parseInt(fmExitMatch[1], 10) : undefined;

    // Check for __CMD_DONE__:<code> sentinel
    const cmdDoneMatch = rawStdout.match(/(?:^|\r?\n)__CMD_DONE__:(-?\d+)\r?\n?$/);
    const parsedExit = cmdDoneMatch ? Number.parseInt(cmdDoneMatch[1], 10) : undefined;
    let finalStdout = cmdDoneMatch ? rawStdout.slice(0, cmdDoneMatch.index) : rawStdout;

    // Strip __FM_EXIT__ sentinel if found
    if (fmExitMatch) {
      finalStdout = finalStdout.replace(/(?:^|\r?\n)__FM_EXIT__:(-?\d+)(?:\r?\n|$)/, '');
    }

    // Priority: __FM_EXIT__ > daemon.exit_code > raw.exit_code > __CMD_DONE__ > 0
    const exitCode = Number(
      fmExitCode ?? daemon.exit_code ?? raw.exit_code ?? parsedExit ?? 0
    );
    const stderr = String(daemon.stderr ?? raw.stderr ?? '');
    const timedOut = Boolean(daemon.timed_out ?? daemon.interrupted ?? false);

    return { stdout: finalStdout, stderr, exitCode, timedOut };
  }

  async function sleepSandbox(vmId: string): Promise<void> {
    await apiRequest('POST', `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/sleep`, {});
  }

  async function wakeSandbox(vmId: string): Promise<void> {
    await apiRequest('POST', `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/wake`, {});
  }

  async function deleteSandbox(vmId: string): Promise<void> {
    await apiRequest(
      'DELETE',
      `/edge/v1/sandboxes/${encodeURIComponent(vmId)}`,
      undefined,
      defaultTimeoutMs,
      undefined,
      true // allow404
    );
  }

  async function readFile(vmId: string, path: string): Promise<string> {
    const q = shellQuote(path);
    const script = `test -f ${q} && printf '__FILE_B64__:' && (base64 -w0 ${q} 2>/dev/null || base64 ${q} | tr -d '\\n')`;
    const result = await execCommand(vmId, script, 30_000);
    if (result.exitCode !== 0) {
      throw new ChronoVMError(`readFile(${path}) exited with ${result.exitCode}`, 404);
    }
    const idx = result.stdout.indexOf('__FILE_B64__:');
    if (idx !== -1) {
      return base64ToUtf8(result.stdout.slice(idx + '__FILE_B64__:'.length));
    }
    return result.stdout;
  }

  async function writeFile(vmId: string, path: string, content: string): Promise<void> {
    const b64 = utf8ToBase64(content);
    const script = `mkdir -p "$(dirname ${shellQuote(path)})" && printf '%s' ${shellQuote(b64)} | base64 -d > ${shellQuote(path)}`;
    const result = await execCommand(vmId, script, 30_000);
    if (result.exitCode !== 0) {
      throw new ChronoVMError(`writeFile(${path}) exited with ${result.exitCode}`, 500);
    }
  }

  return {
    baseUrl,
    template,
    vcpus,
    memoryMb,
    timeoutMs: defaultTimeoutMs,
    createSandbox,
    execCommand,
    sleepSandbox,
    wakeSandbox,
    deleteSandbox,
    readFile,
    writeFile
  };
}

// ──────────────────────────────────────────────────────────────────────────────
// Tool bundle factory
// ──────────────────────────────────────────────────────────────────────────────

export function createChronoVMTools(client: ChronoVMClient): FastMCPTool[] {
  return [
    {
      name: 'chronovm_create_sandbox',
      description:
        'Create a new ChronoVM microVM sandbox (bare-metal AMD Zen 5, Linux 6.12 KVM). Returns vm_id for subsequent operations.',
      parameters: {
        type: 'object',
        properties: {
          checkpointId: {
            description: 'Optional checkpoint ID to fork from. Defaults to coding-agent template.',
            type: 'string'
          }
        }
      },
      annotations: {
        title: 'Create Sandbox',
        destructiveHint: false,
        idempotentHint: false,
        openWorldHint: true
      },
      async execute(args: Record<string, unknown>): Promise<ToolResult> {
        try {
          const checkpointId = args.checkpointId as string | undefined;
          const vmId = await client.createSandbox(checkpointId ?? client.template);
          return textResult(`Created sandbox: ${vmId}`);
        } catch (err) {
          return errorResult(
            `Failed to create sandbox: ${err instanceof Error ? err.message : String(err)}`
          );
        }
      }
    },

    {
      name: 'chronovm_exec',
      description: 'Execute a shell command in a ChronoVM sandbox and return stdout/stderr/exitCode.',
      parameters: {
        type: 'object',
        properties: {
          vmId: { description: 'Sandbox vm_id', type: 'string' },
          command: { description: 'Shell command to execute', type: 'string' },
          timeoutMs: {
            description: 'Optional timeout in milliseconds (default 30000, max 600000)',
            type: 'number'
          }
        },
        required: ['vmId', 'command']
      },
      annotations: {
        title: 'Execute Command',
        destructiveHint: true,
        idempotentHint: false,
        openWorldHint: true
      },
      async execute(args: Record<string, unknown>): Promise<ToolResult> {
        try {
          const vmId = args.vmId as string;
          const command = args.command as string;
          const timeoutMs = (args.timeoutMs as number | undefined) ?? 30_000;

          const result = await client.execCommand(vmId, command, timeoutMs);
          return textResult(
            JSON.stringify(
              {
                exitCode: result.exitCode,
                stdout: result.stdout,
                stderr: result.stderr,
                ...(result.timedOut ? { timedOut: true } : {})
              },
              null,
              2
            )
          );
        } catch (err) {
          return errorResult(
            `Exec failed: ${err instanceof Error ? err.message : String(err)}`
          );
        }
      }
    },

    {
      name: 'chronovm_sleep',
      description:
        'Suspend a running sandbox to free resources. Sandbox can be resumed later with chronovm_wake.',
      parameters: {
        type: 'object',
        properties: {
          vmId: { description: 'Sandbox vm_id', type: 'string' }
        },
        required: ['vmId']
      },
      annotations: {
        title: 'Sleep Sandbox',
        destructiveHint: false,
        idempotentHint: true,
        openWorldHint: true
      },
      async execute(args: Record<string, unknown>): Promise<ToolResult> {
        try {
          const vmId = args.vmId as string;
          await client.sleepSandbox(vmId);
          return textResult(`Sandbox ${vmId} is now sleeping`);
        } catch (err) {
          return errorResult(
            `Sleep failed: ${err instanceof Error ? err.message : String(err)}`
          );
        }
      }
    },

    {
      name: 'chronovm_wake',
      description: 'Resume a sleeping sandbox. The sandbox will be ready for exec within seconds.',
      parameters: {
        type: 'object',
        properties: {
          vmId: { description: 'Sandbox vm_id', type: 'string' }
        },
        required: ['vmId']
      },
      annotations: {
        title: 'Wake Sandbox',
        destructiveHint: false,
        idempotentHint: true,
        openWorldHint: true
      },
      async execute(args: Record<string, unknown>): Promise<ToolResult> {
        try {
          const vmId = args.vmId as string;
          await client.wakeSandbox(vmId);
          return textResult(`Sandbox ${vmId} is now awake`);
        } catch (err) {
          return errorResult(
            `Wake failed: ${err instanceof Error ? err.message : String(err)}`
          );
        }
      }
    },

    {
      name: 'chronovm_delete',
      description:
        'Delete a sandbox (idempotent: 404 is OK if already gone). Use chronovm_sleep + checkpoint before deleting if you want to restore later.',
      parameters: {
        type: 'object',
        properties: {
          vmId: { description: 'Sandbox vm_id', type: 'string' }
        },
        required: ['vmId']
      },
      annotations: {
        title: 'Delete Sandbox',
        destructiveHint: true,
        idempotentHint: true,
        openWorldHint: true
      },
      async execute(args: Record<string, unknown>): Promise<ToolResult> {
        try {
          const vmId = args.vmId as string;
          await client.deleteSandbox(vmId);
          return textResult(`Sandbox ${vmId} deleted`);
        } catch (err) {
          return errorResult(
            `Delete failed: ${err instanceof Error ? err.message : String(err)}`
          );
        }
      }
    },

    {
      name: 'chronovm_read_file',
      description: 'Read a text file from a sandbox (path must exist). Returns UTF-8 decoded content.',
      parameters: {
        type: 'object',
        properties: {
          vmId: { description: 'Sandbox vm_id', type: 'string' },
          path: { description: 'Absolute path to file', type: 'string' }
        },
        required: ['vmId', 'path']
      },
      annotations: {
        title: 'Read File',
        destructiveHint: false,
        idempotentHint: true,
        openWorldHint: true
      },
      async execute(args: Record<string, unknown>): Promise<ToolResult> {
        try {
          const vmId = args.vmId as string;
          const path = args.path as string;
          const content = await client.readFile(vmId, path);
          return textResult(content);
        } catch (err) {
          return errorResult(
            `Read failed: ${err instanceof Error ? err.message : String(err)}`
          );
        }
      }
    },

    {
      name: 'chronovm_write_file',
      description:
        'Write a text file to a sandbox (creates parent dirs if needed). Overwrites existing file.',
      parameters: {
        type: 'object',
        properties: {
          vmId: { description: 'Sandbox vm_id', type: 'string' },
          path: { description: 'Absolute path to file', type: 'string' },
          content: { description: 'File content (UTF-8)', type: 'string' }
        },
        required: ['vmId', 'path', 'content']
      },
      annotations: {
        title: 'Write File',
        destructiveHint: true,
        idempotentHint: false,
        openWorldHint: true
      },
      async execute(args: Record<string, unknown>): Promise<ToolResult> {
        try {
          const vmId = args.vmId as string;
          const path = args.path as string;
          const content = args.content as string;
          await client.writeFile(vmId, path, content);
          return textResult(`Wrote ${content.length} bytes to ${path}`);
        } catch (err) {
          return errorResult(
            `Write failed: ${err instanceof Error ? err.message : String(err)}`
          );
        }
      }
    }
  ];
}

// ──────────────────────────────────────────────────────────────────────────────
// Registration function for FastMCP server
// ──────────────────────────────────────────────────────────────────────────────

export interface RegisterOptions {
  readonly apiKey?: string;
  readonly baseUrl?: string;
  readonly template?: string;
  readonly vcpus?: number;
  readonly memoryMb?: number;
  readonly timeoutMs?: number;
  readonly fetchImpl?: typeof fetch;
}

export function registerChronoVMTools(
  server: { addTool: (tool: FastMCPTool) => void },
  options: RegisterOptions = {}
): void {
  const client = createChronoVMClient(options);
  const tools = createChronoVMTools(client);

  for (const tool of tools) {
    server.addTool(tool);
  }
}

// ──────────────────────────────────────────────────────────────────────────────
// Convenience factory
// ──────────────────────────────────────────────────────────────────────────────

export function createChronoVMFastMCPTools(options: RegisterOptions = {}): FastMCPTool[] {
  const client = createChronoVMClient(options);
  return createChronoVMTools(client);
}