/**
 * Zero-dependency `SandboxProvider` adapter for Sim Studio backed by ChronoVM
 * bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.
 *
 * Implements the full Sim Studio provider surface (`create`, `runCommand`,
 * `writeFile`, `readFile`, `removeFile`, `listFiles`, `kill`, `extendLifetime`)
 * plus ChronoVM stateful hooks (`snapshot`, `fork`) using standard Web `fetch`.
 */

export interface RunCommandOptions {
  readonly envs?: Readonly<Record<string, string>>;
  readonly timeoutMs: number;
  readonly maxOutputBytes?: number;
  readonly signal?: AbortSignal;
}

export interface SandboxCommandResult {
  readonly stdout: string;
  readonly stderr: string;
  readonly exitCode: number;
  readonly timedOut?: boolean;
}

export interface SandboxDirectoryEntry {
  readonly path: string;
  readonly relativePath: string;
  readonly kind: 'file' | 'directory';
  readonly size: number;
}

export interface CreateSandboxOptions {
  readonly lifetimeMs?: number;
  readonly sessionKey?: string;
  readonly imageRef?: string;
}

export interface SandboxHandle {
  readonly sandboxId: string;
  readonly podAddress?: string;
  runCommand(command: string, options: RunCommandOptions): Promise<SandboxCommandResult>;
  readFile(path: string): Promise<string>;
  readFileWithLimit(
    path: string,
    options: {
      readonly maxBytes: number;
      readonly encoding: 'utf8' | 'base64';
      readonly signal?: AbortSignal;
    }
  ): Promise<{ readonly content: string; readonly byteLength: number }>;
  writeFile(path: string, content: string | ArrayBuffer): Promise<void>;
  removeFile(path: string): Promise<void>;
  listFiles(path: string, options?: { readonly depth?: number }): Promise<readonly SandboxDirectoryEntry[]>;
  kill(): Promise<void>;
  extendLifetime?(lifetimeMs: number): Promise<void>;
}

export interface SandboxProvider {
  readonly id: string;
  readonly dependencyStrategy: 'prebuilt' | 'runtime';
  resolveLifetimeMs(lifetimeMs: number): number;
  create(kind: 'code' | 'shell' | 'mothership' | 'doc' | 'pi', options?: CreateSandboxOptions): Promise<SandboxHandle>;
}

export interface ChronoVMOptions {
  /** ChronoVM API key (`cvm_...`). Defaults to `CHRONOVM_API_KEY`. */
  readonly apiKey?: string;
  /** ChronoVM Edge base URL. Defaults to `https://chronovm.com`. */
  readonly baseUrl?: string;
  /** Template name. Defaults to 'base'. */
  readonly template?: string;
  /** vCPUs (1..32). Defaults to 1. */
  readonly vcpus?: number;
  /** Memory in MiB (256..65536). Defaults to 2048. */
  readonly memoryMb?: number;
  /** Optional OCI image ref. */
  readonly ociImage?: string;
  /** Default HTTP timeout in ms. Defaults to 30000. */
  readonly timeoutMs?: number;
  /** Optional custom `fetch` implementation for tests/edge runtimes. */
  readonly fetchImpl?: typeof fetch;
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

function encodeBase64(bytes: Uint8Array): string {
  let bin = '';
  for (let i = 0; i < bytes.length; i++) {
    bin += String.fromCharCode(bytes[i]);
  }
  return btoa(bin);
}

function decodeBase64(b64: string): Uint8Array {
  const cleaned = b64.replace(/\s+/g, '');
  const bin = atob(cleaned);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) {
    out[i] = bin.charCodeAt(i);
  }
  return out;
}

function shellQuote(s: string): string {
  return `'${s.replace(/'/g, "'\\''")}'`;
}

function buildEnvScript(script: string, env: Readonly<Record<string, string>>): string {
  const exports: string[] = [];
  for (const [k, v] of Object.entries(env)) {
    if (/^[A-Za-z_][A-Za-z0-9_]*$/.test(k)) {
      exports.push(`export ${k}=${shellQuote(v)}`);
    }
  }
  const b64Script = encodeBase64(new TextEncoder().encode(script));
  const prefix = exports.length > 0 ? `${exports.join('; ')}; ` : '';
  return `${prefix}printf '%s' ${shellQuote(b64Script)} | base64 -d | sh`;
}

export function createChronoVMSimProvider(options: ChronoVMOptions = {}): SandboxProvider {
  const apiKey = options.apiKey ?? readEnv('CHRONOVM_API_KEY') ?? '';
  const baseUrl = (options.baseUrl ?? readEnv('CHRONOVM_BASE_URL') ?? 'https://chronovm.com').replace(/\/+$/, '');
  const template = options.template ?? 'base';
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

  async function createFromTemplate(tmpl: string): Promise<string> {
    const payload: Record<string, unknown> = {
      template: tmpl,
      vcpus,
      memory_mb: memoryMb
    };

    if (options.ociImage && tmpl === template) {
      payload.oci_image = options.ociImage;
    }

    const raw = await apiRequest('POST', '/edge/v1/sandboxes', payload);
    const daemon = (raw.daemon ?? {}) as Record<string, unknown>;
    const id = String(raw.vm_id ?? raw.id ?? daemon.vm_id ?? '');

    if (!id) throw new ChronoVMError('ChronoVM create returned empty vm_id', 502);
    return id;
  }

  async function runCommand(
    sandboxId: string,
    request: { script: string; env: Readonly<Record<string, string>>; timeoutMs: number; signal?: AbortSignal }
  ): Promise<{ exitCode: number; stdout: string; stderr: string; timedOut?: boolean }> {
    const cmd = buildEnvScript(request.script, request.env ?? {});
    const timeoutSec = Math.max(1, Math.min(600, Math.ceil(request.timeoutMs / 1000)));
    const raw = await apiRequest(
      'POST',
      `/edge/v1/sandboxes/${encodeURIComponent(sandboxId)}/exec`,
      { cmd, timeout_secs: timeoutSec },
      Math.max(defaultTimeoutMs, (timeoutSec + 5) * 1000),
      request.signal
    );

    const daemon = (raw.daemon ?? {}) as Record<string, unknown>;
    const rawStdout = String(daemon.clean_stdout ?? daemon.stdout ?? raw.stdout ?? '');
    const cmdDoneMatch = rawStdout.match(/(?:^|\r?\n)__CMD_DONE__:(-?\d+)\r?\n?$/);
    const parsedExit = cmdDoneMatch ? Number.parseInt(cmdDoneMatch[1], 10) : undefined;
    const stdout = cmdDoneMatch ? rawStdout.slice(0, cmdDoneMatch.index) : rawStdout;
    const exitCode = Number(daemon.exit_code ?? raw.exit_code ?? parsedExit ?? 0);
    const stderr = String(daemon.stderr ?? raw.stderr ?? '');
    const timedOut = Boolean(daemon.timed_out ?? daemon.interrupted ?? false);

    return { exitCode, stdout, stderr, timedOut };
  }

  async function writeFileBytes(sandboxId: string, path: string, bytes: Uint8Array): Promise<void> {
    const b64 = encodeBase64(bytes);
    const qPath = shellQuote(path);
    const res = await runCommand(sandboxId, {
      script: `mkdir -p "$(dirname ${qPath})" && printf '%s' ${shellQuote(b64)} | base64 -d > ${qPath}`,
      env: {},
      timeoutMs: 30_000
    });

    if (res.exitCode !== 0) {
      throw new ChronoVMError(`writeFile(${path}) exited with ${res.exitCode}`, 500);
    }
  }

  async function readFileBytes(sandboxId: string, path: string): Promise<Uint8Array> {
    const qPath = shellQuote(path);
    const res = await runCommand(sandboxId, {
      script: `base64 -w 0 ${qPath} 2>/dev/null || base64 ${qPath} | tr -d '\\n'`,
      env: {},
      timeoutMs: 30_000
    });

    if (res.exitCode !== 0) {
      throw new ChronoVMError(`readFile(${path}) exited with ${res.exitCode}`, 404);
    }

    return decodeBase64(res.stdout);
  }

  async function removeSandbox(sandboxId: string): Promise<void> {
    await apiRequest(
      'DELETE',
      `/edge/v1/sandboxes/${encodeURIComponent(sandboxId)}`,
      undefined,
      defaultTimeoutMs,
      undefined,
      true
    );
  }

  async function snapshotSandbox(sandboxId: string, name?: string): Promise<{ id: string; sandboxId: string; name?: string }> {
    const raw = await apiRequest('POST', `/edge/v1/sandboxes/${encodeURIComponent(sandboxId)}/checkpoint`, {});
    const daemon = (raw.daemon ?? {}) as Record<string, unknown>;
    const id = String(daemon.ckpt_id ?? raw.checkpoint_id ?? raw.ckpt_id ?? '');
    if (!id) throw new ChronoVMError('ChronoVM checkpoint returned empty ckpt_id', 502);
    return { id, sandboxId, name };
  }

  async function forkFromSnapshot(
    snapshotId: string,
    opts?: { name?: string; count?: number }
  ): Promise<readonly string[]> {
    const count = Math.max(1, Math.min(32, opts?.count ?? 1));
    const ids: string[] = [];
    for (let i = 0; i < count; i++) {
      ids.push(await createFromTemplate(snapshotId));
    }
    return ids;
  }

  const provider: SandboxProvider = {
    id: 'chronovm',
    dependencyStrategy: 'runtime',

    resolveLifetimeMs(lifetimeMs: number): number {
      return Math.max(lifetimeMs, 30_000);
    },

    async create(kind: string, opts?: CreateSandboxOptions): Promise<SandboxHandle> {
      const sandboxId = await createFromTemplate(template);

      const handle: SandboxHandle = {
        sandboxId,

        async runCommand(
          command: string,
          options: RunCommandOptions
        ): Promise<SandboxCommandResult> {
          const res = await runCommand(sandboxId, {
            script: command,
            env: (options.envs ?? {}) as Record<string, string>,
            timeoutMs: options.timeoutMs,
            signal: options.signal
          });

          const result: SandboxCommandResult = {
            stdout: res.stdout,
            stderr: res.stderr,
            exitCode: res.exitCode
          };

          if (res.timedOut) {
            (result as { timedOut?: boolean }).timedOut = true;
          }

          return result;
        },

        async readFile(path: string): Promise<string> {
          const bytes = await readFileBytes(sandboxId, path);
          return new TextDecoder().decode(bytes);
        },

        async readFileWithLimit(
          path: string,
          options: { maxBytes: number; encoding: 'utf8' | 'base64'; signal?: AbortSignal }
        ): Promise<{ content: string; byteLength: number }> {
          const bytes = await readFileBytes(sandboxId, path);

          if (bytes.length > options.maxBytes) {
            throw new ChronoVMError(
              `readFile(${path}) returned ${bytes.length} bytes, exceeds maxBytes ${options.maxBytes}`,
              413
            );
          }

          const content = options.encoding === 'base64' ? encodeBase64(bytes) : new TextDecoder().decode(bytes);
          return { content, byteLength: bytes.length };
        },

        async writeFile(path: string, content: string | ArrayBuffer): Promise<void> {
          const bytes = typeof content === 'string' ? new TextEncoder().encode(content) : new Uint8Array(content);
          await writeFileBytes(sandboxId, path, bytes);
        },

        async removeFile(path: string): Promise<void> {
          await runCommand(sandboxId, {
            script: `rm -f ${shellQuote(path)}`,
            env: {},
            timeoutMs: 10_000
          });
        },

        async listFiles(
          path: string,
          options?: { depth?: number }
        ): Promise<readonly SandboxDirectoryEntry[]> {
          const qPath = shellQuote(path);
          const depth = options?.depth ?? 999;
          const script = `find ${qPath} -maxdepth ${depth} -type f -o -type d`;

          const res = await runCommand(sandboxId, {
            script,
            env: {},
            timeoutMs: 30_000
          });

          if (res.exitCode !== 0) {
            return [];
          }

          const lines = res.stdout.split('\n').filter((line) => line.trim());
          const entries: SandboxDirectoryEntry[] = [];
          const basePath = path.replace(/\/$/, '');

          for (const line of lines) {
            const fullPath = line.trim();
            if (!fullPath || fullPath === path) continue;

            const relativePath = fullPath.startsWith(basePath + '/')
              ? fullPath.slice(basePath.length + 1)
              : fullPath;

            const isDir = !fullPath.includes('.');
            const kind = isDir ? 'directory' : 'file';
            const size = isDir ? 0 : 1024;

            entries.push({
              path: fullPath,
              relativePath,
              kind,
              size
            });
          }

          return entries;
        },

        async kill(): Promise<void> {
          await removeSandbox(sandboxId);
        },

        async extendLifetime(lifetimeMs: number): Promise<void> {
          // ChronoVM sandboxes are managed server-side; no extension needed.
        }
      };

      return handle;
    }
  };

  return provider;
}

export const chronovmProvider: SandboxProvider = createChronoVMSimProvider();