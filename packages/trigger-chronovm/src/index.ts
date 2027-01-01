declare const process: { env: Record<string, string | undefined> };
declare const Buffer: {
  from(input: string, encoding: string): { toString(encoding: string): string };
};

export interface ChronoVMTaskOptions {
  /** ChronoVM API key (defaults to CHRONOVM_API_KEY env var). */
  apiKey?: string;
  /** ChronoVM Edge API base URL (defaults to https://chronovm.com). */
  baseUrl?: string;
  /** MicroVM template name (default: 'base'). */
  template?: string;
  /** Initial vCPUs (1..32, default: 2). */
  cpus?: number;
  /** Initial RAM in MiB (256..65536, default: 2048). */
  memMib?: number;
  /** Default execution timeout in seconds (default: 120). */
  timeoutSecs?: number;
  /** Optional custom fetch implementation (useful for tests). */
  fetchImpl?: typeof fetch;
}

export interface TaskExecResult {
  ok: boolean;
  vmId: string;
  exitCode: number;
  stdout: string;
  stderr: string;
  elapsedMs: number;
}

const DEFAULT_BASE_URL = 'https://chronovm.com';

function shellQuote(value: string): string {
  return `'${value.replace(/'/g, "'\\''")}'`;
}

async function apiRequest(
  baseUrl: string,
  apiKey: string,
  fetchImpl: typeof fetch,
  method: string,
  path: string,
  body?: Record<string, unknown>,
): Promise<Record<string, unknown>> {
  if (!apiKey) {
    throw new Error(
      'ChronoVM API key required: pass apiKey or set CHRONOVM_API_KEY ' +
        '(free $5 key at https://chronovm.com/studio?tab=billing&mode=register&utm_source=npm_trigger_chronovm ' +
        'or POST https://chronovm.com/edge/v1/agent/trial).',
    );
  }
  const resp = await fetchImpl(`${baseUrl}${path}`, {
    method,
    headers: {
      Authorization: `Bearer ${apiKey}`,
      'Content-Type': 'application/json',
      Accept: 'application/json',
    },
    body: body !== undefined ? JSON.stringify(body) : undefined,
  });
  const text = await resp.text();
  let parsed: Record<string, unknown> = {};
  if (text) {
    try {
      parsed = JSON.parse(text) as Record<string, unknown>;
    } catch {
      parsed = { raw: text };
    }
  }
  if (!resp.ok) {
    throw new Error(`ChronoVM ${method} ${path} failed (${resp.status}): ${text.slice(0, 400)}`);
  }
  return parsed;
}

export class ChronoVMTaskSandbox {
  public readonly vmId: string;
  private readonly baseUrl: string;
  private readonly apiKey: string;
  private readonly timeoutSecs: number;
  private readonly fetchImpl: typeof fetch;
  private destroyed = false;

  constructor(
    vmId: string,
    opts: { baseUrl: string; apiKey: string; timeoutSecs: number; fetchImpl: typeof fetch },
  ) {
    this.vmId = vmId;
    this.baseUrl = opts.baseUrl;
    this.apiKey = opts.apiKey;
    this.timeoutSecs = opts.timeoutSecs;
    this.fetchImpl = opts.fetchImpl;
  }

  public static async create(options: ChronoVMTaskOptions = {}): Promise<ChronoVMTaskSandbox> {
    const apiKey = options.apiKey ?? process.env.CHRONOVM_API_KEY ?? '';
    const baseUrl = (options.baseUrl ?? process.env.CHRONOVM_EDGE_URL ?? DEFAULT_BASE_URL).replace(/\/+$/, '');
    const fetchImpl = options.fetchImpl ?? fetch;
    const timeoutSecs = options.timeoutSecs ?? 120;
    const data = await apiRequest(baseUrl, apiKey, fetchImpl, 'POST', '/edge/v1/sandboxes', {
      template: options.template ?? 'base',
      vcpus: options.cpus ?? 2,
      mem_mib: options.memMib ?? 2048,
    });
    const vmId = String(data.vm_id ?? data.id ?? data.sandbox_id ?? '');
    if (!vmId) {
      throw new Error(`ChronoVM create_sandbox returned no vm_id: ${JSON.stringify(data)}`);
    }
    return new ChronoVMTaskSandbox(vmId, { baseUrl, apiKey, timeoutSecs, fetchImpl });
  }

  public static attach(vmId: string, options: ChronoVMTaskOptions = {}): ChronoVMTaskSandbox {
    const apiKey = options.apiKey ?? process.env.CHRONOVM_API_KEY ?? '';
    const baseUrl = (options.baseUrl ?? process.env.CHRONOVM_EDGE_URL ?? DEFAULT_BASE_URL).replace(/\/+$/, '');
    return new ChronoVMTaskSandbox(vmId, {
      baseUrl,
      apiKey,
      timeoutSecs: options.timeoutSecs ?? 120,
      fetchImpl: options.fetchImpl ?? fetch,
    });
  }

  public async exec(cmd: string, timeoutSecs?: number): Promise<TaskExecResult> {
    const data = await apiRequest(
      this.baseUrl,
      this.apiKey,
      this.fetchImpl,
      'POST',
      `/edge/v1/sandboxes/${encodeURIComponent(this.vmId)}/exec`,
      { cmd, timeout_secs: timeoutSecs ?? this.timeoutSecs },
    );
    const daemon = (typeof data.daemon === 'object' && data.daemon !== null
      ? data.daemon
      : {}) as Record<string, unknown>;
    const stdout =
      typeof daemon.clean_stdout === 'string'
        ? daemon.clean_stdout
        : String(daemon.stdout ?? '');
    return {
      ok: Boolean(data.ok ?? true) && Boolean(daemon.ok ?? true),
      vmId: this.vmId,
      exitCode: Number(daemon.exit_code ?? 0),
      stdout,
      stderr: String(daemon.stderr ?? ''),
      elapsedMs: Number(daemon.elapsed_ms ?? 0),
    };
  }

  public async writeFile(filePath: string, content: string): Promise<void> {
    const b64 = Buffer.from(content, 'utf8').toString('base64');
    const res = await this.exec(
      `mkdir -p "$(dirname ${shellQuote(filePath)})" && printf %s ${shellQuote(b64)} | base64 -d > ${shellQuote(filePath)}`,
    );
    if (!res.ok || res.exitCode !== 0) {
      throw new Error(`writeFile(${filePath}) failed: ${res.stderr || res.stdout}`);
    }
  }

  public async readFile(filePath: string): Promise<string> {
    const res = await this.exec(`base64 -w 0 ${shellQuote(filePath)}`);
    if (!res.ok || res.exitCode !== 0) {
      throw new Error(`readFile(${filePath}) failed: ${res.stderr || res.stdout}`);
    }
    return Buffer.from(res.stdout.trim(), 'base64').toString('utf8');
  }

  public async scale(opts: { cpus?: number; memMib?: number }): Promise<Record<string, unknown>> {
    const payload: Record<string, unknown> = {};
    if (opts.cpus !== undefined) payload.vcpus = opts.cpus;
    if (opts.memMib !== undefined) payload.mem_mib = opts.memMib;
    return apiRequest(
      this.baseUrl,
      this.apiKey,
      this.fetchImpl,
      'POST',
      `/edge/v1/sandboxes/${encodeURIComponent(this.vmId)}/scale`,
      payload,
    );
  }

  public async sleep(): Promise<void> {
    await apiRequest(
      this.baseUrl,
      this.apiKey,
      this.fetchImpl,
      'POST',
      `/edge/v1/sandboxes/${encodeURIComponent(this.vmId)}/sleep`,
      {},
    );
  }

  public async wake(): Promise<void> {
    await apiRequest(
      this.baseUrl,
      this.apiKey,
      this.fetchImpl,
      'POST',
      `/edge/v1/sandboxes/${encodeURIComponent(this.vmId)}/wake`,
      {},
    );
  }

  public async destroy(): Promise<void> {
    if (this.destroyed) return;
    this.destroyed = true;
    await apiRequest(
      this.baseUrl,
      this.apiKey,
      this.fetchImpl,
      'DELETE',
      `/edge/v1/sandboxes/${encodeURIComponent(this.vmId)}`,
    );
  }
}

export async function runInChronoVM(
  cmd: string,
  options: ChronoVMTaskOptions = {},
): Promise<TaskExecResult> {
  const sb = await ChronoVMTaskSandbox.create(options);
  try {
    return await sb.exec(cmd, options.timeoutSecs);
  } finally {
    await sb.destroy().catch(() => undefined);
  }
}
