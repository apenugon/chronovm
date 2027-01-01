/**
 * ChronoVM Edge REST client for the xmcp tool bundle.
 *
 * Bare-metal AMD Zen 5 Linux 6.12 KVM microVMs, reached via the ChronoVM Edge
 * REST API using Node 22+ native `fetch`. Zero runtime dependencies: no
 * @types/node, no axios — Web standards only.
 */

export interface ChronoVMClientOptions {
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
  /** Optional custom `fetch` implementation (tests). */
  readonly fetchImpl?: typeof fetch;
}

export interface ExecResult {
  readonly stdout: string;
  readonly stderr: string;
  readonly exitCode: number;
  readonly timedOut?: boolean;
}

export interface CreateSandboxResult {
  readonly vmId: string;
  readonly template: string;
}

export interface ExecCommandOptions {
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

/**
 * ChronoVM Edge REST client. All ChronoVM traffic flows through here so the
 * tool handlers stay thin.
 */
export class ChronoVMClient {
  private readonly apiKey: string;
  private readonly baseUrl: string;
  private readonly templateName: string;
  private readonly vcpus: number;
  private readonly memoryMb: number;
  private readonly defaultTimeoutMs: number;
  private readonly fetchFn: typeof fetch;

  constructor(options: ChronoVMClientOptions = {}) {
    this.apiKey = options.apiKey ?? readEnv('CHRONOVM_API_KEY') ?? '';
    this.baseUrl = (
      options.baseUrl ?? readEnv('CHRONOVM_BASE_URL') ?? 'https://chronovm.com'
    ).replace(/\/+$/, '');
    this.templateName = options.template ?? 'coding-agent';
    this.vcpus = options.vcpus ?? 1;
    this.memoryMb = options.memoryMb ?? 2048;
    this.defaultTimeoutMs = options.timeoutMs ?? 30_000;
    this.fetchFn = options.fetchImpl ?? globalThis.fetch;
  }

  /** Default template for new sandboxes. */
  get defaultTemplate(): string {
    return this.templateName;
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
   * Create a microVM sandbox. FORK semantics: when `templateOrCheckpointId`
   * looks like a checkpoint id the caller passes it as `template` — the Edge
   * API forks from that checkpoint.
   */
  async createSandbox(templateOrCheckpointId?: string): Promise<CreateSandboxResult> {
    const template = templateOrCheckpointId ?? this.templateName;
    const payload: Record<string, unknown> = {
      template,
      vcpus: this.vcpus,
      memory_mb: this.memoryMb
    };

    const raw = await this.apiRequest('POST', '/edge/v1/sandboxes', payload);
    const daemon = (raw.daemon ?? {}) as Record<string, unknown>;
    const id = String(raw.vm_id ?? raw.id ?? daemon.vm_id ?? '');

    if (!id) throw new ChronoVMError('ChronoVM create returned empty vm_id', 502);
    return { vmId: id, template };
  }

  /**
   * Execute a shell command inside a sandbox. The command is wrapped so the
   * real exit code survives transport:
   *   ({cmd})\n__rc=$?; printf '\n__XMCP_EXIT__:%s\n' "$__rc"
   * Both `__XMCP_EXIT__:<code>` and `__CMD_DONE__:<code>` sentinels are
   * stripped from stdout.
   */
  async execCommand(
    vmId: string,
    command: string,
    options: ExecCommandOptions = {}
  ): Promise<ExecResult> {
    const timeoutMs = options.timeoutMs ?? this.defaultTimeoutMs;
    const timeoutSec = Math.max(1, Math.min(600, Math.ceil(timeoutMs / 1000)));
    const wrapped = `(${command})\n__rc=$?; printf '\\n__XMCP_EXIT__:%s\\n' "$__rc"`;

    const raw = await this.apiRequest(
      'POST',
      `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/exec`,
      { command: wrapped },
      Math.max(this.defaultTimeoutMs, (timeoutSec + 5) * 1000),
      options.signal
    );

    const daemon = (raw.daemon ?? {}) as Record<string, unknown>;
    const rawStdout = String(daemon.clean_stdout ?? daemon.stdout ?? raw.stdout ?? '');

    // Check for the inner exit sentinel __XMCP_EXIT__:<code> anywhere in output.
    const xmcpExitMatch = rawStdout.match(/(?:^|\r?\n)__XMCP_EXIT__:(-?\d+)(?:\r?\n|$)/);
    const xmcpExitRaw = xmcpExitMatch?.[1];
    const xmcpExitCode = xmcpExitRaw !== undefined ? Number.parseInt(xmcpExitRaw, 10) : undefined;

    // Strip trailing __CMD_DONE__:<code> sentinel.
    const cmdDoneMatch = rawStdout.match(/(?:^|\r?\n)__CMD_DONE__:(-?\d+)\r?\n?$/);
    const cmdDoneRaw = cmdDoneMatch?.[1];
    const parsedExit = cmdDoneRaw !== undefined ? Number.parseInt(cmdDoneRaw, 10) : undefined;
    let finalStdout = cmdDoneMatch ? rawStdout.slice(0, cmdDoneMatch.index) : rawStdout;

    // If we found __XMCP_EXIT__, also strip it from the output.
    if (xmcpExitMatch) {
      finalStdout = finalStdout.replace(/(?:^|\r?\n)__XMCP_EXIT__:(-?\d+)(?:\r?\n|$)/, '');
    }

    // Priority: __XMCP_EXIT__ > daemon.exit_code > raw.exit_code > __CMD_DONE__ > 0
    const exitCode = Number(
      xmcpExitCode ?? daemon.exit_code ?? raw.exit_code ?? parsedExit ?? 0
    );
    const stderr = String(daemon.stderr ?? raw.stderr ?? '');
    const timedOut = Boolean(daemon.timed_out ?? daemon.interrupted ?? false);

    return { stdout: finalStdout, stderr, exitCode, timedOut };
  }

  /** Checkpoint a sandbox for later fork. Returns the checkpoint id. */
  async checkpointSandbox(vmId: string): Promise<string> {
    const raw = await this.apiRequest(
      'POST',
      `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/checkpoint`,
      {}
    );
    const daemon = (raw.daemon ?? {}) as Record<string, unknown>;
    const id = String(daemon.ckpt_id ?? raw.checkpoint_id ?? raw.ckpt_id ?? '');

    if (!id) throw new ChronoVMError('ChronoVM checkpoint returned empty ckpt_id', 502);
    return id;
  }

  /** Idempotent delete: 404 counts as success. */
  async deleteSandbox(vmId: string): Promise<void> {
    await this.apiRequest(
      'DELETE',
      `/edge/v1/sandboxes/${encodeURIComponent(vmId)}`,
      undefined,
      this.defaultTimeoutMs,
      undefined,
      true // allow404
    );
  }

  async sleepSandbox(vmId: string): Promise<void> {
    await this.apiRequest('POST', `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/sleep`, {});
  }

  async wakeSandbox(vmId: string): Promise<void> {
    await this.apiRequest('POST', `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/wake`, {});
  }
}
