/**
 * ChronoVM Edge REST client for the agent-browser microVM sandbox adapter.
 *
 * Bare-metal AMD Zen 5 Linux 6.12 KVM microVMs, reached via the ChronoVM Edge
 * REST API using Node 22+ native `fetch`. Zero runtime dependencies: no
 * @types/node, no axios — Web standards only (fetch, AbortController,
 * TextEncoder/TextDecoder, btoa/atob).
 *
 * Wire contract (ChronoVM Edge v1, MUST FOLLOW EXACTLY):
 *   - Base URL default `https://chronovm.com` (paths include `/edge/v1`).
 *   - Auth: `Authorization: Bearer <apiKey>` (env: CHRONOVM_API_KEY).
 *   - Create VM:   POST /edge/v1/sandboxes          { template, vcpus, mem_mib }
 *                  -> public id from top-level `vm_id` -> `sandbox_id` -> `id`
 *                     (NEVER `daemon.vm_id`: it is internally tenant-prefixed!)
 *   - Exec:        POST /edge/v1/sandboxes/{id}/exec { command }   (field is `command`, NOT `cmd`)
 *                  Guest output carries `__AB_CVM_EXIT__:<rc>` (ours) and
 *                  `__CMD_DONE__:<rc>` (ChronoVM daemon) sentinels; both are
 *                  stripped from clean stdout, ours wins for the exit code.
 *                  Prefer `daemon.clean_stdout` -> `daemon.stdout` -> top-level `stdout`.
 *   - File IO:     guest stdout strips raw \t and non-ASCII bytes, so contents
 *                  round-trip via base64 (`mkdir -p "$(dirname ...)"` first).
 *   - Checkpoint:  POST /edge/v1/sandboxes/{id}/checkpoint (SINGULAR) {}
 *                  -> parse `daemon.ckpt_id` (fallback top-level `ckpt_id`/`checkpoint_id`/`id`).
 *   - Fork:        POST /edge/v1/sandboxes with `{ template: checkpointId, ... }`
 *                  (checkpoint id is passed as `template`, no separate field).
 *   - Sleep/Wake:  POST /edge/v1/sandboxes/{id}/sleep {} / POST .../wake {}
 *   - Destroy:     DELETE /edge/v1/sandboxes/{id} (404 = idempotent OK)
 */

export interface ChronoVmAgentBrowserOptions {
  /** ChronoVM API key. Defaults to CHRONOVM_API_KEY env var. */
  readonly apiKey?: string;
  /** ChronoVM base URL (no trailing slash needed). Defaults to 'https://chronovm.com'. */
  readonly baseUrl?: string;
  /** Sandbox template name. Defaults to 'desktop-agent' (Chromium pre-installed). */
  readonly template?: string;
  /** vCPUs. Defaults to 4. */
  readonly vcpus?: number;
  /** Memory in MiB. Defaults to 4096. */
  readonly memMib?: number;
  /** Default HTTP timeout in ms. Defaults to 60000. */
  readonly timeoutMs?: number;
  /** Injectable `fetch` for clean unit testing. */
  readonly fetchImpl?: typeof fetch;
}

export interface ExecResult {
  readonly stdout: string;
  readonly stderr: string;
  readonly exitCode: number;
}

export interface CreateVmResult {
  readonly vmId: string;
  readonly template: string;
}

export class ChronoVmAgentBrowserError extends Error {
  public readonly status: number;

  constructor(message: string, status: number) {
    super(message);
    this.name = 'ChronoVmAgentBrowserError';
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

/** Bytes -> base64 (Web standards only, zero @types/node). */
export function bytesToBase64(bytes: Uint8Array): string {
  let binary = '';
  for (let i = 0; i < bytes.length; i += 0x8000) {
    binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  }
  return btoa(binary);
}

/** UTF-8 string -> base64. */
export function utf8ToBase64(s: string): string {
  return bytesToBase64(new TextEncoder().encode(s));
}

/** Base64 -> bytes (tolerates whitespace/newlines from guest stdout). */
export function base64ToBytes(b64: string): Uint8Array {
  const binary = atob(b64.replace(/\s+/g, ''));
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    bytes[i] = binary.charCodeAt(i);
  }
  return bytes;
}

/** Base64 -> UTF-8 string (tolerates whitespace from guest stdout). */
export function base64ToUtf8(b64: string): string {
  return new TextDecoder().decode(base64ToBytes(b64));
}

/**
 * Low-level zero-dependency typed ChronoVM Edge REST client.
 * All ChronoVM traffic in this package flows through here.
 */
export class ChronoVmEdgeClient {
  private readonly apiKey: string;
  private readonly baseUrl: string;
  private readonly templateName: string;
  private readonly vcpus: number;
  private readonly memMib: number;
  private readonly defaultTimeoutMs: number;
  private readonly fetchFn: typeof fetch;

  constructor(options: ChronoVmAgentBrowserOptions = {}) {
    this.apiKey = (options.apiKey ?? readEnv('CHRONOVM_API_KEY') ?? '').trim();
    const base = (
      options.baseUrl ?? readEnv('CHRONOVM_BASE_URL') ?? 'https://chronovm.com'
    ).replace(/\/+$/, '');
    // Accept either the bare host or a full /edge/v1 prefix.
    this.baseUrl = /\/edge\/v1$/.test(base) ? base : `${base}/edge/v1`;
    this.templateName = options.template ?? 'desktop-agent';
    this.vcpus = options.vcpus ?? 4;
    this.memMib = options.memMib ?? 4096;
    this.defaultTimeoutMs = options.timeoutMs ?? 60_000;
    this.fetchFn = options.fetchImpl ?? globalThis.fetch;
  }

  /** Default sandbox template (desktop-agent ships Chromium pre-installed). */
  get defaultTemplate(): string {
    return this.templateName;
  }

  /** Effective vCPU count for created sandboxes. */
  get defaultVcpus(): number {
    return this.vcpus;
  }

  /** Effective memory (MiB) for created sandboxes. */
  get defaultMemMib(): number {
    return this.memMib;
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
    allow404 = false
  ): Promise<Record<string, unknown>> {
    if (!this.apiKey) {
      throw new ChronoVmAgentBrowserError(
        'CHRONOVM_API_KEY is required (free $5 starter key at https://chronovm.com/studio?tab=billing&mode=register)',
        401
      );
    }

    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), timeoutMs);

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
        throw new ChronoVmAgentBrowserError(
          `ChronoVM ${method} ${path} failed (${res.status}): ${text.slice(0, 400)}`,
          res.status
        );
      }

      if (!text.trim()) return { ok: true };
      const parsed: unknown = JSON.parse(text);
      if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) {
        throw new ChronoVmAgentBrowserError(`Unexpected non-object JSON from ${path}`, 502);
      }
      return parsed as Record<string, unknown>;
    } finally {
      clearTimeout(timer);
    }
  }

  /**
   * Public sandbox ID from a create response. Precedence: top-level
   * `vm_id` -> `sandbox_id` -> `id` FIRST (live Edge puts the public `sbx-...`
   * in top-level `vm_id`; `daemon.vm_id` is internally tenant-prefixed).
   */
  static extractSandboxId(raw: Record<string, unknown>): string {
    for (const key of ['vm_id', 'sandbox_id', 'id'] as const) {
      const v = raw[key];
      if (typeof v === 'string' && v.trim()) return v.trim();
    }
    return '';
  }

  /**
   * Create a microVM sandbox. FORK semantics: pass a snapshot/checkpoint id as
   * `templateOrSnapshotId` and it goes into the `template` field directly —
   * ChronoVM forks from that Merkle CoW snapshot.
   */
  async create(
    templateOrSnapshotId?: string,
    overrides?: { readonly vcpus?: number; readonly memMib?: number }
  ): Promise<CreateVmResult> {
    const template = templateOrSnapshotId ?? this.templateName;
    const payload: Record<string, unknown> = {
      template,
      vcpus: overrides?.vcpus ?? this.vcpus,
      mem_mib: overrides?.memMib ?? this.memMib
    };

    const raw = await this.apiRequest('POST', '/sandboxes', payload);
    const id = ChronoVmEdgeClient.extractSandboxId(raw);

    if (!id) throw new ChronoVmAgentBrowserError('ChronoVM create returned empty sandbox id', 502);
    return { vmId: id, template };
  }

  /**
   * Execute a shell command inside a microVM. The command is wrapped so the
   * real exit code survives transport despite ChronoVM's guest daemon appending
   * `__CMD_DONE__:0`:
   *   (command)
   *   __rc=$?; printf '\n__AB_CVM_EXIT__:%s\n' "$__rc"
   * Both `__AB_CVM_EXIT__:<code>` and `__CMD_DONE__:<code>` sentinels are
   * stripped from clean stdout. `__AB_CVM_EXIT__` wins for the exit code.
   */
  async exec(vmId: string, command: string): Promise<ExecResult> {
    const wrapped = `(${command})\n__rc=$?; printf '\\n__AB_CVM_EXIT__:%s\\n' "$__rc"`;

    const raw = await this.apiRequest(
      'POST',
      `/sandboxes/${encodeURIComponent(vmId)}/exec`,
      { command: wrapped },
      this.defaultTimeoutMs
    );

    const daemon =
      typeof raw.daemon === 'object' && raw.daemon !== null
        ? (raw.daemon as Record<string, unknown>)
        : {};
    const rawStdout = String(daemon.clean_stdout ?? daemon.stdout ?? raw.stdout ?? '');
    const stderr = String(daemon.stderr ?? raw.stderr ?? '');

    // Inner exit sentinel __AB_CVM_EXIT__:<code> anywhere in output.
    const abMatch = rawStdout.match(/(?:^|\r?\n)__AB_CVM_EXIT__:(-?\d+)(?:\r?\n|$)/);
    const abRaw = abMatch?.[1];
    const abCode = abRaw !== undefined ? Number.parseInt(abRaw, 10) : undefined;

    // ChronoVM daemon sentinel __CMD_DONE__:<code> at end of output.
    const doneMatch = rawStdout.match(/(?:^|\r?\n)__CMD_DONE__:(-?\d+)(?:\r?\n|\r)?$/);
    const doneRaw = doneMatch?.[1];
    const doneCode = doneRaw !== undefined ? Number.parseInt(doneRaw, 10) : undefined;
    let finalStdout = doneMatch && doneMatch.index !== undefined
      ? rawStdout.slice(0, doneMatch.index)
      : rawStdout;

    // Strip __AB_CVM_EXIT__ sentinel from the output too.
    if (abMatch) {
      finalStdout = finalStdout.replace(/(?:^|\r?\n)__AB_CVM_EXIT__:(-?\d+)(?:\r?\n|$)/, '');
    }

    // Priority: __AB_CVM_EXIT__ > __CMD_DONE__ > daemon.exit_code > raw.exit_code > 0
    const exitCode = Number(
      abCode ?? doneCode ?? daemon.exit_code ?? raw.exit_code ?? 0
    );

    return { stdout: finalStdout, stderr, exitCode };
  }

  /**
   * Write a file inside the microVM. Guest stdout strips raw `\t` and
   * non-ASCII UTF-8 bytes, so contents round-trip via base64, with
   * `mkdir -p "$(dirname ...)"` for the parent directory first.
   */
  async writeFile(vmId: string, path: string, bytes: Uint8Array): Promise<void> {
    const b64 = bytesToBase64(bytes);
    const script =
      `mkdir -p "$(dirname ${shellQuote(path)})" && ` +
      `printf '%s' ${shellQuote(b64)} | base64 -d > ${shellQuote(path)}`;
    const result = await this.exec(vmId, script);
    if (result.exitCode !== 0) {
      throw new ChronoVmAgentBrowserError(
        `writeFile(${path}) exited with ${result.exitCode}: ${result.stderr.trim()}`,
        500
      );
    }
  }

  /**
   * Read a file inside the microVM as bytes. Base64 round-trip preserves tabs
   * and non-ASCII UTF-8 that the guest stdout path would strip.
   */
  async readFileBytes(vmId: string, path: string): Promise<Uint8Array> {
    const q = shellQuote(path);
    const script =
      `test -f ${q} && printf '__FILE_B64__:' && ` +
      `(base64 -w0 ${q} 2>/dev/null || base64 ${q} | tr -d '\\n')`;
    const result = await this.exec(vmId, script);
    if (result.exitCode !== 0) {
      throw new ChronoVmAgentBrowserError(
        `readFile(${path}) exited with ${result.exitCode}: ${result.stderr.trim()}`,
        404
      );
    }
    const marker = '__FILE_B64__:';
    const idx = result.stdout.indexOf(marker);
    if (idx !== -1) {
      return base64ToBytes(result.stdout.slice(idx + marker.length));
    }
    throw new ChronoVmAgentBrowserError(`readFile(${path}) returned no base64 payload`, 502);
  }

  /** Checkpoint a microVM for later fork (warm Chromium, logged-in state). */
  async checkpoint(vmId: string): Promise<string> {
    const raw = await this.apiRequest(
      'POST',
      `/sandboxes/${encodeURIComponent(vmId)}/checkpoint`,
      {}
    );
    const daemon =
      typeof raw.daemon === 'object' && raw.daemon !== null
        ? (raw.daemon as Record<string, unknown>)
        : {};
    const id = String(
      daemon.ckpt_id ?? raw.ckpt_id ?? raw.checkpoint_id ?? raw.snapshot_id ?? raw.id ?? ''
    ).trim();

    if (!id) {
      throw new ChronoVmAgentBrowserError('ChronoVM checkpoint returned empty ckpt_id', 502);
    }
    return id;
  }

  /**
   * Fork a fresh microVM from a snapshot by passing the snapshot id as
   * `template` (NOT a separate field). Merkle CoW warm start.
   */
  async fork(
    snapshotId: string,
    overrides?: { readonly vcpus?: number; readonly memMib?: number }
  ): Promise<CreateVmResult> {
    return this.create(snapshotId, overrides);
  }

  /** Sleep a microVM ($0/hr idle billing). */
  async sleep(vmId: string): Promise<void> {
    await this.apiRequest('POST', `/sandboxes/${encodeURIComponent(vmId)}/sleep`, {});
  }

  /** Wake a slept microVM. */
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
      true // allow404
    );
  }
}