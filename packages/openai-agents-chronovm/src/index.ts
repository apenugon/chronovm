declare const process: { env: Record<string, string | undefined> };
declare const Buffer: {
  from(input: string, encoding: string): { toString(encoding: string): string };
};

export interface ChronoVMClientOptions {
  /** ChronoVM API key (defaults to CHRONOVM_API_KEY env var). */
  apiKey?: string;
  /** ChronoVM Edge API base URL (defaults to https://chronovm.com). */
  baseUrl?: string;
  /** Default template name (default: 'base'). */
  defaultTemplate?: string;
  /** Default vCPU count (1..32, default: 2). */
  defaultCpus?: number;
  /** Default RAM in MiB (256..65536, default: 2048). */
  defaultMemMib?: number;
  /** Default command timeout in seconds (default: 120). */
  defaultTimeoutSecs?: number;
  /** Optional custom fetch implementation (useful for tests). */
  fetchImpl?: typeof fetch;
}

export interface CreateSandboxResult {
  ok: boolean;
  vmId: string;
  template: string;
  cpus: number;
  memMib: number;
}

export interface ExecResult {
  ok: boolean;
  vmId: string;
  exitCode: number;
  stdout: string;
  stderr: string;
  elapsedMs: number;
}

export interface OpenAIAgentsFunctionTool {
  type: 'function';
  name: string;
  description: string;
  parameters: Record<string, unknown>;
  strict: boolean;
  needsApproval: () => Promise<boolean>;
  isEnabled: () => Promise<boolean>;
  invoke: (runContext: unknown, input: string) => Promise<string>;
}

const DEFAULT_BASE_URL = 'https://chronovm.com';

function shellQuote(value: string): string {
  return `'${value.replace(/'/g, "'\\''")}'`;
}

export class ChronoVMSandboxClient {
  private readonly apiKey: string;
  private readonly baseUrl: string;
  public readonly defaultTemplate: string;
  public readonly defaultCpus: number;
  public readonly defaultMemMib: number;
  public readonly defaultTimeoutSecs: number;
  private readonly fetchImpl: typeof fetch;

  constructor(options: ChronoVMClientOptions = {}) {
    this.apiKey = options.apiKey ?? process.env.CHRONOVM_API_KEY ?? '';
    this.baseUrl = (options.baseUrl ?? process.env.CHRONOVM_EDGE_URL ?? DEFAULT_BASE_URL).replace(/\/+$/, '');
    this.defaultTemplate = options.defaultTemplate ?? 'base';
    this.defaultCpus = options.defaultCpus ?? 2;
    this.defaultMemMib = options.defaultMemMib ?? 2048;
    this.defaultTimeoutSecs = options.defaultTimeoutSecs ?? 120;
    this.fetchImpl = options.fetchImpl ?? fetch;
  }

  private async req<T = Record<string, unknown>>(
    method: string,
    path: string,
    body?: Record<string, unknown>,
  ): Promise<T> {
    if (!this.apiKey) {
      throw new Error(
        'ChronoVM API key required: pass apiKey or set CHRONOVM_API_KEY ' +
          '(free $5 key at https://chronovm.com/studio?tab=billing&mode=register&utm_source=npm_openai_agents_chronovm ' +
          'or POST https://chronovm.com/edge/v1/agent/trial).',
      );
    }
    const resp = await this.fetchImpl(`${this.baseUrl}${path}`, {
      method,
      headers: {
        Authorization: `Bearer ${this.apiKey}`,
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

  public async create(opts: { template?: string; cpus?: number; memMib?: number } = {}): Promise<CreateSandboxResult> {
    const template = opts.template ?? this.defaultTemplate;
    const cpus = opts.cpus ?? this.defaultCpus;
    const memMib = opts.memMib ?? this.defaultMemMib;
    const data = await this.req<Record<string, unknown>>('POST', '/edge/v1/sandboxes', {
      template,
      vcpus: cpus,
      mem_mib: memMib,
    });
    const vmId = String(data.vm_id ?? data.id ?? data.sandbox_id ?? '');
    if (!vmId) {
      throw new Error(`ChronoVM create_sandbox returned no vm_id: ${JSON.stringify(data)}`);
    }
    return { ok: true, vmId, template, cpus, memMib };
  }

  public async exec(vmId: string, cmd: string, timeoutSecs?: number): Promise<ExecResult> {
    const data = await this.req<Record<string, unknown>>(
      'POST',
      `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/exec`,
      { cmd, timeout_secs: timeoutSecs ?? this.defaultTimeoutSecs },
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
      vmId,
      exitCode: Number(daemon.exit_code ?? 0),
      stdout,
      stderr: String(daemon.stderr ?? ''),
      elapsedMs: Number(daemon.elapsed_ms ?? 0),
    };
  }

  public async runOneShot(
    cmd: string,
    opts: { template?: string; cpus?: number; memMib?: number; timeoutSecs?: number } = {},
  ): Promise<ExecResult> {
    const created = await this.create(opts);
    try {
      return await this.exec(created.vmId, cmd, opts.timeoutSecs);
    } finally {
      await this.delete(created.vmId).catch(() => undefined);
    }
  }

  public async writeFile(vmId: string, filePath: string, content: string): Promise<void> {
    const b64 = Buffer.from(content, 'utf8').toString('base64');
    const res = await this.exec(
      vmId,
      `mkdir -p "$(dirname ${shellQuote(filePath)})" && printf %s ${shellQuote(b64)} | base64 -d > ${shellQuote(filePath)}`,
    );
    if (!res.ok || res.exitCode !== 0) {
      throw new Error(`writeFile(${filePath}) failed: ${res.stderr || res.stdout}`);
    }
  }

  public async readFile(vmId: string, filePath: string): Promise<string> {
    const res = await this.exec(vmId, `base64 -w 0 ${shellQuote(filePath)}`);
    if (!res.ok || res.exitCode !== 0) {
      throw new Error(`readFile(${filePath}) failed: ${res.stderr || res.stdout}`);
    }
    return Buffer.from(res.stdout.trim(), 'base64').toString('utf8');
  }

  public async scale(vmId: string, opts: { cpus?: number; memMib?: number }): Promise<Record<string, unknown>> {
    const payload: Record<string, unknown> = {};
    if (opts.cpus !== undefined) payload.vcpus = opts.cpus;
    if (opts.memMib !== undefined) payload.mem_mib = opts.memMib;
    return this.req('POST', `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/scale`, payload);
  }

  public async sleep(vmId: string): Promise<Record<string, unknown>> {
    return this.req('POST', `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/sleep`, {});
  }

  public async wake(vmId: string): Promise<Record<string, unknown>> {
    return this.req('POST', `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/wake`, {});
  }

  public async delete(vmId: string): Promise<Record<string, unknown>> {
    return this.req('DELETE', `/edge/v1/sandboxes/${encodeURIComponent(vmId)}`);
  }
}

function makeTool(
  name: string,
  description: string,
  parameters: Record<string, unknown>,
  handler: (args: Record<string, unknown>) => Promise<unknown>,
): OpenAIAgentsFunctionTool {
  return {
    type: 'function',
    name,
    description,
    parameters,
    strict: true,
    needsApproval: async () => false,
    isEnabled: async () => true,
    invoke: async (_runContext: unknown, input: string) => {
      const parsed = input ? (JSON.parse(input) as Record<string, unknown>) : {};
      const out = await handler(parsed);
      return typeof out === 'string' ? out : JSON.stringify(out);
    },
  };
}

export function createOpenAIAgentsTools(options: ChronoVMClientOptions = {}): OpenAIAgentsFunctionTool[] {
  const client = new ChronoVMSandboxClient(options);

  return [
    makeTool(
      'chronovm_run_code',
      'Run a shell or Python command inside a fresh hardware-isolated ChronoVM bare-metal Linux 6.12 KVM microVM with automatic teardown.',
      {
        type: 'object',
        properties: {
          cmd: { type: 'string', description: 'Shell or Python command to run.' },
          cpus: { type: ['integer', 'null'], description: 'vCPU count (1-32) or null for default.' },
          mem_mib: { type: ['integer', 'null'], description: 'RAM in MiB (256-65536) or null for default.' },
        },
        required: ['cmd', 'cpus', 'mem_mib'],
        additionalProperties: false,
      },
      async (args) =>
        client.runOneShot(String(args.cmd), {
          cpus: typeof args.cpus === 'number' ? args.cpus : undefined,
          memMib: typeof args.mem_mib === 'number' ? args.mem_mib : undefined,
        }),
    ),
    makeTool(
      'chronovm_create_sandbox',
      'Boot a persistent ChronoVM Linux 6.12 KVM microVM and return its vmId.',
      {
        type: 'object',
        properties: {
          template: { type: ['string', 'null'], description: "Template name (e.g. 'base') or null for default." },
          cpus: { type: ['integer', 'null'], description: 'vCPU count (1-32) or null for default.' },
          mem_mib: { type: ['integer', 'null'], description: 'RAM in MiB (256-65536) or null for default.' },
        },
        required: ['template', 'cpus', 'mem_mib'],
        additionalProperties: false,
      },
      async (args) =>
        client.create({
          template: typeof args.template === 'string' ? args.template : undefined,
          cpus: typeof args.cpus === 'number' ? args.cpus : undefined,
          memMib: typeof args.mem_mib === 'number' ? args.mem_mib : undefined,
        }),
    ),
    makeTool(
      'chronovm_exec',
      'Execute a shell command inside an existing ChronoVM microVM.',
      {
        type: 'object',
        properties: {
          vm_id: { type: 'string', description: 'Target sandbox vmId.' },
          cmd: { type: 'string', description: 'Shell command to execute.' },
        },
        required: ['vm_id', 'cmd'],
        additionalProperties: false,
      },
      async (args) => client.exec(String(args.vm_id), String(args.cmd)),
    ),
    makeTool(
      'chronovm_scale',
      'Live-scale vCPUs and RAM of a running ChronoVM microVM up to 32 vCPU / 64 GiB with zero reboot.',
      {
        type: 'object',
        properties: {
          vm_id: { type: 'string', description: 'Target sandbox vmId.' },
          cpus: { type: ['integer', 'null'], description: 'New vCPU count (1-32) or null.' },
          mem_mib: { type: ['integer', 'null'], description: 'New RAM in MiB (256-65536) or null.' },
        },
        required: ['vm_id', 'cpus', 'mem_mib'],
        additionalProperties: false,
      },
      async (args) =>
        client.scale(String(args.vm_id), {
          cpus: typeof args.cpus === 'number' ? args.cpus : undefined,
          memMib: typeof args.mem_mib === 'number' ? args.mem_mib : undefined,
        }),
    ),
    makeTool(
      'chronovm_sleep',
      'Freeze a running ChronoVM microVM at $0.00/hr while preserving RAM and disk state.',
      {
        type: 'object',
        properties: { vm_id: { type: 'string', description: 'Target sandbox vmId.' } },
        required: ['vm_id'],
        additionalProperties: false,
      },
      async (args) => client.sleep(String(args.vm_id)),
    ),
    makeTool(
      'chronovm_wake',
      'Wake a frozen ChronoVM microVM in ~7 ms.',
      {
        type: 'object',
        properties: { vm_id: { type: 'string', description: 'Target sandbox vmId.' } },
        required: ['vm_id'],
        additionalProperties: false,
      },
      async (args) => client.wake(String(args.vm_id)),
    ),
    makeTool(
      'chronovm_delete_sandbox',
      'Destroy a ChronoVM microVM cleanly.',
      {
        type: 'object',
        properties: { vm_id: { type: 'string', description: 'Target sandbox vmId.' } },
        required: ['vm_id'],
        additionalProperties: false,
      },
      async (args) => client.delete(String(args.vm_id)),
    ),
  ];
}
