/**
 * ChronoVM Edge REST client for the browserless microVM backend adapter.
 *
 * Bare-metal AMD Zen 5 Linux 6.12 KVM microVMs, reached via the ChronoVM Edge
 * REST API using Node 22+ native `fetch`. Zero runtime dependencies: no
 * @types/node, no axios — Web standards only (fetch, AbortController,
 * TextEncoder/TextDecoder, btoa/atob).
 *
 * Wire contract (ChronoVM Edge v1, MUST FOLLOW EXACTLY):
 *   - Base URL default `https://chronovm.com/edge/v1` (env: CHRONOVM_BASE_URL).
 *   - Auth: `Authorization: Bearer <apiKey>` (env: CHRONOVM_API_KEY).
 *   - Create VM:   POST /sandboxes            { template, vcpus, mem_mib }
 *                  -> { vm_id } | { id }
 *   - Exec:        POST /sandboxes/{id}/exec  { command }   (field is `command`!)
 *                  Guest stdout carries `__BL_EXIT__:<rc>` (ours) and
 *                  `__CMD_DONE__:<rc>` (ChronoVM daemon) sentinels; both are
 *                  stripped from clean stdout, ours wins for the exit code.
 *   - File IO:     guest stdout strips raw \t and non-ASCII bytes, so file
 *                  contents round-trip via base64 with `mkdir -p` before write.
 *   - Checkpoint:  POST /sandboxes/{id}/checkpoint   {} -> { daemon: { ckpt_id } } | { checkpoint_id } | { id }
 *   - Fork:        POST /sandboxes            { template: checkpointId, ... }
 *                  (checkpoint id is passed as `template`, no separate field)
 *   - Sleep/Wake:  POST /sandboxes/{id}/sleep {} / POST /sandboxes/{id}/wake {}
 *   - Destroy:     DELETE /sandboxes/{id}
 */

export interface ChronoVMClientOptions {
  /** ChronoVM API key. Defaults to CHRONOVM_API_KEY env var. */
  readonly apiKey?: string;
  /** ChronoVM Edge base URL. Defaults to 'https://chronovm.com/edge/v1'. */
  readonly baseUrl?: string;
  /** Sandbox template name. Defaults to 'desktop-agent' (Chromium/Xvfb/Playwright). */
  readonly template?: string;
  /** vCPUs. Defaults to 4. */
  readonly vcpu?: number;
  /** Memory in MiB. Defaults to 4096. */
  readonly memoryMb?: number;
  /** Default HTTP timeout in ms. Defaults to 30000. */
  readonly timeoutMs?: number;
  /** Injectable `fetch` for clean unit testing. */
  readonly fetchImpl?: typeof fetch;
}

export interface ExecResult {
  readonly stdout: string;
  readonly stderr: string;
  readonly exitCode: number;
  readonly timedOut?: boolean;
}

export interface CreateVmResult {
  readonly vmId: string;
  readonly template: string;
}

export interface ExecOptions {
  readonly timeoutMs?: number;
  readonly signal?: AbortSignal;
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

/** Single-quote a string for POSIX shell interpolation. */
export function shellQuote(s: string): string {
  return `'${s.replace(/'/g, `'\\''`)}'`;
}

/** UTF-8 string -> base64 (Web standards only, zero @types/node). */
export function utf8ToBase64(s: string): string {
  const bytes = new TextEncoder().encode(s);
  let binary = '';
  for (let i = 0; i < bytes.length; i += 0x8000) {
    binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  }
  return btoa(binary);
}

/** Base64 -> UTF-8 string (tolerates whitespace from guest stdout). */
export function base64ToUtf8(b64: string): string {
  const binary = atob(b64.replace(/\s+/g, ''));
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    bytes[i] = binary.charCodeAt(i);
  }
  return new TextDecoder().decode(bytes);
}

/**
 * Low-level zero-dependency typed ChronoVM Edge REST client.
 * All ChronoVM traffic in this package flows through here.
 */
export class ChronoVMClient {
  private readonly apiKey: string;
  private readonly baseUrl: string;
  private readonly templateName: string;
  private readonly vcpu: number;
  private readonly memoryMb: number;
  private readonly defaultTimeoutMs: number;
  private readonly fetchFn: typeof fetch;

  constructor(options: ChronoVMClientOptions = {}) {
    this.apiKey = options.apiKey ?? readEnv('CHRONOVM_API_KEY') ?? '';
    this.baseUrl = (
      options.baseUrl ?? readEnv('CHRONOVM_BASE_URL') ?? 'https://chronovm.com/edge/v1'
    ).replace(/\/+$/, '');
    this.templateName = options.template ?? 'desktop-agent';
    this.vcpu = options.vcpu ?? 4;
    this.memoryMb = options.memoryMb ?? 4096;
    this.defaultTimeoutMs = options.timeoutMs ?? 30_000;
    this.fetchFn = options.fetchImpl ?? globalThis.fetch;
  }

  /** Default sandbox template (chromium/xvfb/playwright desktop). */
  get defaultTemplate(): string {
    return this.templateName;
  }

  /** Whether an API key has been resolved (env or explicit option). */
  get hasApiKey(): boolean {
    return this.apiKey.length > 0;
  }

  /** Low-level request: JSON in, JSON out. `allow404` makes DELETE idempotent. */
  async apiRequest(
    method: string,
    path: string,
    body?: Record<string, unknown>,
    timeoutMs: number = this.defaultTimeoutMs,
    externalSignal?: AbortSignal,
    allow404 = false
  ): Promise<Record<string, unknown>> {
    if (!this.apiKey) {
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
        Authorization: `Bearer ${this.apiKey}`,
        Accept: 'application/json'
      };
      const init: RequestInit = { method, headers, signal: controller.signal };

      if (body !== undefined) {
        headers['Content-Type'] = 'application/json';
        init.body = JSON.stringify(body);
      }

      const res = await this.fetchFn(`${this.baseUrl}${path}`, init);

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

  /**
   * Create a microVM sandbox. FORK semantics: pass a checkpoint id as
   * `templateOrCheckpointId` and it goes into the `template` field directly —
   * ChronoVM forks from that checkpoint (Merkle CoW, ~30ms warm starts).
   */
  async create(
    templateOrCheckpointId?: string,
    overrides?: { readonly vcpus?: number; readonly memMib?: number }
  ): Promise<CreateVmResult> {
    const template = templateOrCheckpointId ?? this.templateName;
    const payload: Record<string, unknown> = {
      template,
      vcpus: overrides?.vcpus ?? this.vcpu,
      mem_mib: overrides?.memMib ?? this.memoryMb
    };

    const raw = await this.apiRequest('POST', '/sandboxes', payload);
    const daemon = (raw.daemon ?? {}) as Record<string, unknown>;
    const id = String(raw.vm_id ?? raw.id ?? daemon.vm_id ?? '');

    if (!id) throw new ChronoVMError('ChronoVM create returned empty vm_id', 502);
    return { vmId: id, template };
  }

  /**
   * Execute a shell command inside a microVM. The command is wrapped so the
   * real exit code survives transport despite ChronoVM's guest daemon appending
   * `__CMD_DONE__:0`:
   *   ({command})
   *   __rc=$?; printf '\n__BL_EXIT__:%s\n' "$__rc"
   * Both `__BL_EXIT__:<code>` and `__CMD_DONE__:<code>` sentinels are stripped
   * from clean stdout. `__BL_EXIT__` wins for the exit code.
   */
  async exec(vmId: string, command: string, options: ExecOptions = {}): Promise<ExecResult> {
    const timeoutMs = options.timeoutMs ?? this.defaultTimeoutMs;
    const timeoutSec = Math.max(1, Math.min(600, Math.ceil(timeoutMs / 1000)));
    const wrapped = `(${command})\n__rc=$?; printf '\\n__BL_EXIT__:%s\\n' "$__rc"`;

    const raw = await this.apiRequest(
      'POST',
      `/sandboxes/${encodeURIComponent(vmId)}/exec`,
      { command: wrapped },
      Math.max(this.defaultTimeoutMs, (timeoutSec + 5) * 1000),
      options.signal
    );

    const daemon = (raw.daemon ?? {}) as Record<string, unknown>;
    const rawStdout = String(daemon.clean_stdout ?? daemon.stdout ?? raw.stdout ?? '');

    // Inner exit sentinel __BL_EXIT__:<code> anywhere in output.
    const blExitMatch = rawStdout.match(/(?:^|\r?\n)__BL_EXIT__:(-?\d+)(?:\r?\n|$)/);
    const blExitRaw = blExitMatch?.[1];
    const blExitCode = blExitRaw !== undefined ? Number.parseInt(blExitRaw, 10) : undefined;

    // ChronoVM daemon sentinel __CMD_DONE__:<code> at end of output.
    const cmdDoneMatch = rawStdout.match(/(?:^|\r?\n)__CMD_DONE__:(-?\d+)\r?\n?$/);
    const cmdDoneRaw = cmdDoneMatch?.[1];
    const cmdDoneCode = cmdDoneRaw !== undefined ? Number.parseInt(cmdDoneRaw, 10) : undefined;
    let finalStdout = cmdDoneMatch ? rawStdout.slice(0, cmdDoneMatch.index) : rawStdout;

    // Strip __BL_EXIT__ sentinel from the output too.
    if (blExitMatch) {
      finalStdout = finalStdout.replace(/(?:^|\r?\n)__BL_EXIT__:(-?\d+)(?:\r?\n|$)/, '');
    }

    // Priority: __BL_EXIT__ > __CMD_DONE__ > daemon.exit_code > raw.exit_code > 0
    const exitCode = Number(
      blExitCode ??
        cmdDoneCode ??
        daemon.exit_code ??
        raw.exit_code ??
        0
    );
    const stderr = String(daemon.stderr ?? raw.stderr ?? '');
    const timedOut = Boolean(daemon.timed_out ?? daemon.interrupted ?? false);

    return { stdout: finalStdout, stderr, exitCode, timedOut };
  }

  /**
   * Write a text file inside the microVM. Guest stdout strips raw `\t` and
   * non-ASCII UTF-8 bytes, so contents round-trip via base64, with `mkdir -p`
   * for the parent directory first.
   */
  async writeFile(vmId: string, path: string, content: string): Promise<void> {
    const b64 = utf8ToBase64(content);
    const script =
      `mkdir -p "$(dirname ${shellQuote(path)})" && ` +
      `printf '%s' ${shellQuote(b64)} | base64 -d > ${shellQuote(path)}`;
    const result = await this.exec(vmId, script);
    if (result.exitCode !== 0) {
      throw new ChronoVMError(`writeFile(${path}) exited with ${result.exitCode}`, 500);
    }
  }

  /**
   * Read a text file inside the microVM. Base64 round-trip preserves tabs and
   * non-ASCII UTF-8 that the guest stdout path would strip.
   */
  async readFile(vmId: string, path: string): Promise<string> {
    const q = shellQuote(path);
    const script =
      `test -f ${q} && printf '__FILE_B64__:' && ` +
      `(base64 -w0 ${q} 2>/dev/null || base64 ${q} | tr -d '\\n')`;
    const result = await this.exec(vmId, script);
    if (result.exitCode !== 0) {
      throw new ChronoVMError(`readFile(${path}) exited with ${result.exitCode}`, 404);
    }
    const marker = '__FILE_B64__:';
    const idx = result.stdout.indexOf(marker);
    if (idx !== -1) {
      return base64ToUtf8(result.stdout.slice(idx + marker.length));
    }
    return result.stdout;
  }

  /** Checkpoint a microVM for later fork (auth state, warmed browser). */
  async checkpoint(vmId: string): Promise<string> {
    const raw = await this.apiRequest(
      'POST',
      `/sandboxes/${encodeURIComponent(vmId)}/checkpoint`,
      {}
    );
    const daemon = (raw.daemon ?? {}) as Record<string, unknown>;
    const id = String(
      daemon.ckpt_id ?? raw.checkpoint_id ?? raw.ckpt_id ?? raw.id ?? daemon.checkpoint_id ?? daemon.id ?? ''
    );

    if (!id) throw new ChronoVMError('ChronoVM checkpoint returned empty checkpoint_id', 502);
    return id;
  }

  /**
   * Fork a fresh microVM from a checkpoint by passing the checkpoint id as
   * `template` (NOT a separate checkpoint_id field). Merkle CoW warm start.
   */
  async fork(
    checkpointId: string,
    overrides?: { readonly vcpus?: number; readonly memMib?: number }
  ): Promise<CreateVmResult> {
    return this.create(checkpointId, overrides);
  }

  /** Sleep a microVM ($0/hr idle billing). */
  async sleep(vmId: string): Promise<void> {
    await this.apiRequest('POST', `/sandboxes/${encodeURIComponent(vmId)}/sleep`, {});
  }

  /** Wake a slept microVM (~80ms). */
  async wake(vmId: string): Promise<void> {
    await this.apiRequest('POST', `/sandboxes/${encodeURIComponent(vmId)}/wake`, {});
  }

  /** Destroy a microVM. Idempotent: 404 counts as success. */
  async destroy(vmId: string): Promise<void> {
    await this.apiRequest(
      'DELETE',
      `/sandboxes/${encodeURIComponent(vmId)}`,
      undefined,
      this.defaultTimeoutMs,
      undefined,
      true // allow404
    );
  }
}