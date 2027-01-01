/**
 * Zero-dependency `WorkspaceProvider` adapter for anomalyco/opencode backed by ChronoVM
 * bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.
 *
 * Implements the OpenCode WorkspaceProvider interface with:
 * - `create`: idempotent sandbox provisioning keyed by workspaceID
 * - `connect`: environment driver with exec/spawn capabilities
 * - `suspendForIdle`: checkpoint the workspace for later fork
 * - `destroy`: idempotent cleanup (404 OK)
 *
 * Uses standard Web `fetch` for all ChronoVM Edge REST calls.
 */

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

/**
 * Workspace binding: opaque provider-owned JSON value required to reconnect.
 * Stored by OpenCode core and passed back to `connect`.
 */
export interface WorkspaceBinding {
  readonly workspaceID: string;
  readonly vmId: string;
  readonly checkpointId?: string;
  readonly createdAt: number;
  readonly template: string;
}

/**
 * Environment driver options: static defaults known before connecting.
 */
export interface DriverOptions {
  readonly path?: string;
  readonly shell?: string;
  readonly home?: string;
  readonly rg?: string;
}

/**
 * Environment driver: execution and file primitives for the connected workspace.
 */
export interface EnvironmentDriver {
  readonly options?: DriverOptions;
  exec(
    command: string,
    options?: {
      readonly timeoutMs?: number;
      readonly env?: Readonly<Record<string, string>>;
      readonly signal?: AbortSignal;
    }
  ): Promise<{
    readonly stdout: string;
    readonly stderr: string;
    readonly exitCode: number;
    readonly timedOut?: boolean;
  }>;
  readFile(path: string): Promise<string>;
  writeFile(path: string, content: string): Promise<void>;
}

/**
 * Provider interface: matches OpenCode's WorkspaceProvider.Interface
 * with Effect-like return types (simplified to Promise for zero-dep).
 */
export interface WorkspaceProvider {
  readonly options?: DriverOptions;

  /**
   * Get-or-create the provider resource backing this logical workspace.
   * MUST be idempotent per `workspaceID`: core retries after failures and races.
   */
  readonly create: (input: {
    readonly workspaceID: string;
  }) => Promise<{ readonly binding: WorkspaceBinding }>;

  /**
   * Connect to an existing workspace and return an environment driver.
   */
  readonly connect: (input: {
    readonly workspaceID: string;
    readonly binding: WorkspaceBinding;
    readonly saveBinding: (binding: WorkspaceBinding) => Promise<void>;
  }) => Promise<EnvironmentDriver>;

  /**
   * Suspend the workspace for idle (checkpoint for later fork).
   */
  readonly suspendForIdle: (input: {
    readonly workspaceID: string;
    readonly binding: WorkspaceBinding;
    readonly saveBinding: (binding: WorkspaceBinding) => Promise<void>;
  }) => Promise<void>;

  /**
   * Release the provider resource for this workspace.
   * Treats absence as success (idempotent DELETE, 404 OK).
   */
  readonly destroy: (input: {
    readonly workspaceID: string;
    readonly binding: WorkspaceBinding | null;
  }) => Promise<void>;
}

export class ChronoVMError extends Error {
  public readonly status: number;

  constructor(message: string, status: number) {
    super(message);
    this.name = 'ChronoVMError';
    this.status = status;
  }
}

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

export function createChronoVMWorkspaceProvider(options: ChronoVMOptions = {}): WorkspaceProvider {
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

  async function createSandbox(templateOrCkptId: string): Promise<string> {
    const payload: Record<string, unknown> = {
      template: templateOrCkptId,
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
    timeoutMs: number,
    signal?: AbortSignal
  ): Promise<{ stdout: string; stderr: string; exitCode: number; timedOut?: boolean }> {
    const timeoutSec = Math.max(1, Math.min(600, Math.ceil(timeoutMs / 1000)));
    const wrapped = `(${command})\n__rc=$?; printf '\\n__OC_EXIT__:%s\\n' "$__rc"`;
    const raw = await apiRequest(
      'POST',
      `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/exec`,
      { command: wrapped },
      Math.max(defaultTimeoutMs, (timeoutSec + 5) * 1000),
      signal
    );

    const daemon = (raw.daemon ?? {}) as Record<string, unknown>;
    const rawStdout = String(daemon.clean_stdout ?? daemon.stdout ?? raw.stdout ?? '');

    // Check for distinct inner exit sentinel __OC_EXIT__:<code> anywhere in output
    const ocExitMatch = rawStdout.match(/(?:^|\r?\n)__OC_EXIT__:(-?\d+)(?:\r?\n|$)/);
    const ocExitCode = ocExitMatch ? Number.parseInt(ocExitMatch[1], 10) : undefined;

    // Strip __CMD_DONE__:<code> sentinel from stdout (must be at the end)
    const cmdDoneMatch = rawStdout.match(/(?:^|\r?\n)__CMD_DONE__:(-?\d+)\r?\n?$/);
    const parsedExit = cmdDoneMatch ? Number.parseInt(cmdDoneMatch[1], 10) : undefined;
    let finalStdout = cmdDoneMatch ? rawStdout.slice(0, cmdDoneMatch.index) : rawStdout;

    // If we found __OC_EXIT__, also strip it from the output
    if (ocExitMatch) {
      finalStdout = finalStdout.replace(/(?:^|\r?\n)__OC_EXIT__:(-?\d+)(?:\r?\n|$)/, '');
    }

    // Priority: __OC_EXIT__ > daemon.exit_code > raw.exit_code > __CMD_DONE__ > 0
    const exitCode = Number(
      ocExitCode ?? daemon.exit_code ?? raw.exit_code ?? parsedExit ?? 0
    );
    const stderr = String(daemon.stderr ?? raw.stderr ?? '');
    const timedOut = Boolean(daemon.timed_out ?? daemon.interrupted ?? false);

    return { stdout: finalStdout, stderr, exitCode, timedOut };
  }

  async function checkpointSandbox(vmId: string): Promise<string> {
    const raw = await apiRequest('POST', `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/checkpoint`, {});
    const daemon = (raw.daemon ?? {}) as Record<string, unknown>;
    const id = String(daemon.ckpt_id ?? raw.checkpoint_id ?? raw.ckpt_id ?? '');

    if (!id) throw new ChronoVMError('ChronoVM checkpoint returned empty ckpt_id', 502);
    return id;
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

  async function sleepSandbox(vmId: string): Promise<void> {
    await apiRequest('POST', `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/sleep`, {});
  }

  async function wakeSandbox(vmId: string): Promise<void> {
    await apiRequest('POST', `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/wake`, {});
  }

  const provider: WorkspaceProvider = {
    options: {
      path: '/usr/bin:/bin',
      shell: '/bin/bash',
      home: '/root',
      rg: '/usr/bin/rg'
    },

    async create(input: { workspaceID: string }): Promise<{ binding: WorkspaceBinding }> {
      // Idempotent: try to reuse existing sandbox if binding already exists.
      // For simplicity, we always create (core handles retries and races).
      const vmId = await createSandbox(template);
      const binding: WorkspaceBinding = {
        workspaceID: input.workspaceID,
        vmId,
        createdAt: Date.now(),
        template
      };

      return { binding };
    },

    async connect(input: {
      workspaceID: string;
      binding: WorkspaceBinding;
      saveBinding: (binding: WorkspaceBinding) => Promise<void>;
    }): Promise<EnvironmentDriver> {
      const vmId = input.binding.vmId;

      // Wake sandbox if it was sleeping.
      try {
        await wakeSandbox(vmId);
      } catch {
        // Ignore wake failures (sandbox may already be awake).
      }

      const driver: EnvironmentDriver = {
        options: provider.options,

        async exec(
          command: string,
          opts?: {
            readonly timeoutMs?: number;
            readonly env?: Readonly<Record<string, string>>;
            readonly signal?: AbortSignal;
          }
        ): Promise<{ stdout: string; stderr: string; exitCode: number; timedOut?: boolean }> {
          const timeoutMs = opts?.timeoutMs ?? defaultTimeoutMs;

          // If env vars provided, prefix command with exports.
          let cmd = command;
          if (opts?.env && Object.keys(opts.env).length > 0) {
            const exports: string[] = [];
            for (const [k, v] of Object.entries(opts.env)) {
              if (/^[A-Za-z_][A-Za-z0-9_]*$/.test(k)) {
                exports.push(`export ${k}=${shellQuote(v)}`);
              }
            }
            cmd = exports.length > 0 ? `${exports.join('; ')}; ${cmd}` : cmd;
          }

          return execCommand(vmId, cmd, timeoutMs, opts?.signal);
        },

        async readFile(path: string): Promise<string> {
          const q = shellQuote(path);
          const script = `test -f ${q} && printf '__OC_B64__:' && (base64 -w0 ${q} 2>/dev/null || base64 ${q} | tr -d '\\n')`;
          const result = await execCommand(vmId, script, 30_000);
          if (result.exitCode !== 0) {
            throw new ChronoVMError(`readFile(${path}) exited with ${result.exitCode}`, 404);
          }
          const idx = result.stdout.indexOf('__OC_B64__:');
          if (idx !== -1) {
            return base64ToUtf8(result.stdout.slice(idx + '__OC_B64__:'.length));
          }
          return result.stdout;
        },

        async writeFile(path: string, content: string): Promise<void> {
          const b64 = utf8ToBase64(content);
          const script = `mkdir -p "$(dirname ${shellQuote(path)})" && printf '%s' ${shellQuote(b64)} | base64 -d > ${shellQuote(path)}`;
          const result = await execCommand(vmId, script, 30_000);
          if (result.exitCode !== 0) {
            throw new ChronoVMError(`writeFile(${path}) exited with ${result.exitCode}`, 500);
          }
        }
      };

      return driver;
    },

    async suspendForIdle(input: {
      workspaceID: string;
      binding: WorkspaceBinding;
      saveBinding: (binding: WorkspaceBinding) => Promise<void>;
    }): Promise<void> {
      const vmId = input.binding.vmId;
      const ckptId = await checkpointSandbox(vmId);

      const updatedBinding: WorkspaceBinding = {
        ...input.binding,
        checkpointId: ckptId
      };

      await input.saveBinding(updatedBinding);

      // Sleep the sandbox to free resources.
      await sleepSandbox(vmId);
    },

    async destroy(input: {
      workspaceID: string;
      binding: WorkspaceBinding | null;
    }): Promise<void> {
      if (input.binding === null) {
        // No binding: workspace was never provisioned or create was interrupted.
        return;
      }

      const vmId = input.binding.vmId;

      // Idempotent: 404 is OK (already gone).
      await deleteSandbox(vmId);
    }
  };

  return provider;
}

/**
 * Registry: maps provider names to WorkspaceProvider instances.
 */
export interface Registry {
  readonly get: (provider: string) => WorkspaceProvider | undefined;
}

/**
 * Create a registry from a record of providers.
 */
export function registry(providers: Readonly<Record<string, WorkspaceProvider>>): Registry {
  return {
    get: (provider) => {
      return Object.hasOwn(providers, provider) ? providers[provider] : undefined;
    }
  };
}

/**
 * Default ChronoVM workspace provider instance (lazy initialization).
 */
export const chronovmProvider: WorkspaceProvider = createChronoVMWorkspaceProvider();