declare const process: { env: Record<string, string | undefined> };
declare const Buffer: {
  from(input: string, encoding: string): { toString(encoding: string): string };
};

export interface ChronoVMSandboxConfig {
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

export interface ExecuteResponse {
  output: string;
  stdout: string;
  stderr: string;
  exitCode: number;
  truncated: boolean;
  elapsedMs: number;
}

export interface LangChainChronoVMTool {
  name: string;
  description: string;
  schema: Record<string, unknown>;
  invoke: (input: Record<string, unknown>) => Promise<string>;
}

const DEFAULT_BASE_URL = 'https://chronovm.com';

function shellQuote(value: string): string {
  return `'${value.replace(/'/g, "'\\''")}'`;
}

async function apiRequest<T = Record<string, unknown>>(
  baseUrl: string,
  apiKey: string,
  fetchImpl: typeof fetch,
  method: string,
  path: string,
  body?: Record<string, unknown>,
): Promise<T> {
  if (!apiKey) {
    throw new Error(
      'ChronoVM API key required: pass apiKey or set CHRONOVM_API_KEY ' +
        '(free $5 key at https://chronovm.com/studio?tab=billing&mode=register&utm_source=npm_langchain_chronovm ' +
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
  let parsed: unknown = {};
  if (text) {
    try {
      parsed = JSON.parse(text);
    } catch {
      parsed = { raw: text };
    }
  }
  if (!resp.ok) {
    throw new Error(`ChronoVM ${method} ${path} failed (${resp.status}): ${text.slice(0, 400)}`);
  }
  return parsed as T;
}

export class ChronoVMSandbox {
  public readonly id: string;
  private readonly baseUrl: string;
  private readonly apiKey: string;
  private readonly timeoutSecs: number;
  private readonly fetchImpl: typeof fetch;
  private closed = false;

  constructor(
    vmId: string,
    opts: { baseUrl: string; apiKey: string; timeoutSecs: number; fetchImpl: typeof fetch },
  ) {
    this.id = vmId;
    this.baseUrl = opts.baseUrl;
    this.apiKey = opts.apiKey;
    this.timeoutSecs = opts.timeoutSecs;
    this.fetchImpl = opts.fetchImpl;
  }

  public static async create(config: ChronoVMSandboxConfig = {}): Promise<ChronoVMSandbox> {
    const apiKey = config.apiKey ?? process.env.CHRONOVM_API_KEY ?? '';
    const baseUrl = (config.baseUrl ?? process.env.CHRONOVM_EDGE_URL ?? DEFAULT_BASE_URL).replace(/\/+$/, '');
    const fetchImpl = config.fetchImpl ?? fetch;
    const timeoutSecs = config.timeoutSecs ?? 120;
    const data = await apiRequest<Record<string, unknown>>(
      baseUrl,
      apiKey,
      fetchImpl,
      'POST',
      '/edge/v1/sandboxes',
      {
        template: config.template ?? 'base',
        vcpus: config.cpus ?? 2,
        mem_mib: config.memMib ?? 2048,
      },
    );
    const vmId = String(data.vm_id ?? data.id ?? data.sandbox_id ?? '');
    if (!vmId) {
      throw new Error(`ChronoVM create_sandbox returned no vm_id: ${JSON.stringify(data)}`);
    }
    return new ChronoVMSandbox(vmId, { baseUrl, apiKey, timeoutSecs, fetchImpl });
  }

  public async execute(command: string, timeoutSecs?: number): Promise<ExecuteResponse> {
    const data = await apiRequest<Record<string, unknown>>(
      this.baseUrl,
      this.apiKey,
      this.fetchImpl,
      'POST',
      `/edge/v1/sandboxes/${encodeURIComponent(this.id)}/exec`,
      { cmd: command, timeout_secs: timeoutSecs ?? this.timeoutSecs },
    );
    const daemon = (typeof data.daemon === 'object' && data.daemon !== null
      ? data.daemon
      : {}) as Record<string, unknown>;
    const stdout =
      typeof daemon.clean_stdout === 'string'
        ? daemon.clean_stdout
        : String(daemon.stdout ?? '');
    const stderr = String(daemon.stderr ?? '');
    const exitCode = Number(daemon.exit_code ?? 0);
    const elapsedMs = Number(daemon.elapsed_ms ?? 0);
    const output = stderr ? (stdout ? `${stdout}\n${stderr}` : stderr) : stdout;
    return { output, stdout, stderr, exitCode, truncated: false, elapsedMs };
  }

  public async writeFile(filePath: string, content: string): Promise<void> {
    const b64 = Buffer.from(content, 'utf8').toString('base64');
    const res = await this.execute(
      `mkdir -p "$(dirname ${shellQuote(filePath)})" && printf %s ${shellQuote(b64)} | base64 -d > ${shellQuote(filePath)}`,
    );
    if (res.exitCode !== 0) {
      throw new Error(`writeFile(${filePath}) failed: ${res.output}`);
    }
  }

  public async readFile(filePath: string): Promise<string> {
    const res = await this.execute(`base64 -w 0 ${shellQuote(filePath)}`);
    if (res.exitCode !== 0) {
      throw new Error(`readFile(${filePath}) failed: ${res.output}`);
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
      `/edge/v1/sandboxes/${encodeURIComponent(this.id)}/scale`,
      payload,
    );
  }

  public async sleep(): Promise<void> {
    await apiRequest(
      this.baseUrl,
      this.apiKey,
      this.fetchImpl,
      'POST',
      `/edge/v1/sandboxes/${encodeURIComponent(this.id)}/sleep`,
      {},
    );
  }

  public async wake(): Promise<void> {
    await apiRequest(
      this.baseUrl,
      this.apiKey,
      this.fetchImpl,
      'POST',
      `/edge/v1/sandboxes/${encodeURIComponent(this.id)}/wake`,
      {},
    );
  }

  public async close(): Promise<void> {
    if (this.closed) return;
    this.closed = true;
    await apiRequest(
      this.baseUrl,
      this.apiKey,
      this.fetchImpl,
      'DELETE',
      `/edge/v1/sandboxes/${encodeURIComponent(this.id)}`,
    );
  }
}

export function createLangChainChronoVMTools(
  config: ChronoVMSandboxConfig & { defaultCpus?: number; defaultMemMib?: number } = {},
): LangChainChronoVMTool[] {
  const apiKey = config.apiKey ?? process.env.CHRONOVM_API_KEY ?? '';
  const baseUrl = (config.baseUrl ?? process.env.CHRONOVM_EDGE_URL ?? DEFAULT_BASE_URL).replace(/\/+$/, '');
  const fetchImpl = config.fetchImpl ?? fetch;
  const defaultCpus = config.defaultCpus ?? config.cpus ?? 2;
  const defaultMemMib = config.defaultMemMib ?? config.memMib ?? 2048;
  const defaultTemplate = config.template ?? 'base';
  const timeoutSecs = config.timeoutSecs ?? 120;

  return [
    {
      name: 'chronovm_run_code',
      description:
        'Execute a shell or Python command inside a fresh hardware-isolated ChronoVM bare-metal Linux 6.12 KVM microVM with automatic teardown.',
      schema: {
        type: 'object',
        properties: {
          cmd: { type: 'string', description: 'Shell or Python command to execute.' },
          cpus: { type: 'integer', minimum: 1, maximum: 32 },
          mem_mib: { type: 'integer', minimum: 256, maximum: 65536 },
        },
        required: ['cmd'],
        additionalProperties: false,
      },
      invoke: async (input) => {
        const sb = await ChronoVMSandbox.create({
          apiKey,
          baseUrl,
          fetchImpl,
          template: defaultTemplate,
          cpus: typeof input.cpus === 'number' ? input.cpus : defaultCpus,
          memMib: typeof input.mem_mib === 'number' ? input.mem_mib : defaultMemMib,
          timeoutSecs,
        });
        try {
          const res = await sb.execute(String(input.cmd));
          return JSON.stringify({ ok: res.exitCode === 0, vm_id: sb.id, ...res });
        } finally {
          await sb.close().catch(() => undefined);
        }
      },
    },
    {
      name: 'chronovm_create_sandbox',
      description: 'Boot a persistent ChronoVM Linux 6.12 KVM microVM and return its vm_id.',
      schema: {
        type: 'object',
        properties: {
          template: { type: 'string' },
          cpus: { type: 'integer', minimum: 1, maximum: 32 },
          mem_mib: { type: 'integer', minimum: 256, maximum: 65536 },
        },
        additionalProperties: false,
      },
      invoke: async (input) => {
        const sb = await ChronoVMSandbox.create({
          apiKey,
          baseUrl,
          fetchImpl,
          template: typeof input.template === 'string' ? input.template : defaultTemplate,
          cpus: typeof input.cpus === 'number' ? input.cpus : defaultCpus,
          memMib: typeof input.mem_mib === 'number' ? input.mem_mib : defaultMemMib,
          timeoutSecs,
        });
        return JSON.stringify({ ok: true, vm_id: sb.id });
      },
    },
    {
      name: 'chronovm_exec',
      description: 'Execute a shell command inside an existing ChronoVM sandbox vm_id.',
      schema: {
        type: 'object',
        properties: {
          vm_id: { type: 'string' },
          cmd: { type: 'string' },
        },
        required: ['vm_id', 'cmd'],
        additionalProperties: false,
      },
      invoke: async (input) => {
        const sb = new ChronoVMSandbox(String(input.vm_id), { baseUrl, apiKey, timeoutSecs, fetchImpl });
        const res = await sb.execute(String(input.cmd));
        return JSON.stringify({ ok: res.exitCode === 0, vm_id: sb.id, ...res });
      },
    },
    {
      name: 'chronovm_delete_sandbox',
      description: 'Destroy a ChronoVM microVM cleanly.',
      schema: {
        type: 'object',
        properties: { vm_id: { type: 'string' } },
        required: ['vm_id'],
        additionalProperties: false,
      },
      invoke: async (input) => {
        const sb = new ChronoVMSandbox(String(input.vm_id), { baseUrl, apiKey, timeoutSecs, fetchImpl });
        await sb.close();
        return JSON.stringify({ ok: true, vm_id: sb.id });
      },
    },
  ];
}
