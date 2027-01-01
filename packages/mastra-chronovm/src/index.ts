declare const process: { env: Record<string, string | undefined> };
declare const Buffer: {
  from(input: string, encoding: string): { toString(encoding: string): string };
};

export type SandboxStatus = 'stopped' | 'starting' | 'running' | 'sleeping' | 'error';

export interface ChronoVMSandboxOptions {
  /** Logical Mastra sandbox identifier. */
  id?: string;
  /** Human-readable name. */
  name?: string;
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

export interface ExecuteCommandOptions {
  cwd?: string;
  env?: Record<string, string>;
  timeoutSecs?: number;
}

export interface CommandResult {
  success: boolean;
  exitCode: number;
  stdout: string;
  stderr: string;
  executionTimeMs: number;
}

export interface ScaleOptions {
  cpus?: number;
  memMib?: number;
  netMbps?: number;
}

export interface SandboxInfo {
  id: string;
  name: string;
  provider: 'chronovm';
  status: SandboxStatus;
  vmId: string | null;
  template: string;
  cpus: number;
  memMib: number;
  baseUrl: string;
}

const DEFAULT_BASE_URL = 'https://chronovm.com';

function shellQuote(value: string): string {
  return `'${value.replace(/'/g, "'\\''")}'`;
}

export class ChronoVMSandbox {
  public readonly id: string;
  public readonly name: string;
  public readonly provider = 'chronovm' as const;
  public status: SandboxStatus = 'stopped';
  public vmId: string | null = null;

  private readonly apiKey: string;
  private readonly baseUrl: string;
  private readonly template: string;
  private cpus: number;
  private memMib: number;
  private readonly timeoutSecs: number;
  private readonly fetchImpl: typeof fetch;

  constructor(options: ChronoVMSandboxOptions = {}) {
    this.id = options.id ?? `chronovm-${Date.now()}`;
    this.name = options.name ?? 'ChronoVM KVM MicroVM Sandbox';
    this.apiKey = options.apiKey ?? process.env.CHRONOVM_API_KEY ?? '';
    this.baseUrl = (options.baseUrl ?? process.env.CHRONOVM_EDGE_URL ?? DEFAULT_BASE_URL).replace(/\/+$/, '');
    this.template = options.template ?? 'base';
    this.cpus = options.cpus ?? 2;
    this.memMib = options.memMib ?? 2048;
    this.timeoutSecs = options.timeoutSecs ?? 120;
    this.fetchImpl = options.fetchImpl ?? fetch;
  }

  private async request<T = Record<string, unknown>>(
    method: string,
    path: string,
    body?: Record<string, unknown>,
  ): Promise<T> {
    if (!this.apiKey) {
      throw new Error(
        'ChronoVM API key required: pass apiKey or set CHRONOVM_API_KEY ' +
          '(free $5 key at https://chronovm.com/studio?tab=billing&mode=register&utm_source=npm_mastra_chronovm ' +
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

  public async start(): Promise<void> {
    if (this.status === 'running' && this.vmId) {
      return;
    }
    this.status = 'starting';
    try {
      const data = await this.request<Record<string, unknown>>('POST', '/edge/v1/sandboxes', {
        template: this.template,
        vcpus: this.cpus,
        mem_mib: this.memMib,
      });
      const id = String(data.vm_id ?? data.id ?? data.sandbox_id ?? '');
      if (!id) {
        throw new Error(`ChronoVM create_sandbox returned no vm_id: ${JSON.stringify(data)}`);
      }
      this.vmId = id;
      this.status = 'running';
    } catch (err) {
      this.status = 'error';
      throw err;
    }
  }

  public async executeCommand(
    command: string,
    args: string[] = [],
    options: ExecuteCommandOptions = {},
  ): Promise<CommandResult> {
    if (!this.vmId || this.status === 'stopped') {
      await this.start();
    }
    if (this.status === 'sleeping') {
      await this.wake();
    }
    const parts: string[] = [];
    if (options.cwd) {
      parts.push(`cd ${shellQuote(options.cwd)}`);
    }
    if (options.env) {
      for (const [k, v] of Object.entries(options.env)) {
        if (/^[A-Za-z_][A-Za-z0-9_]*$/.test(k)) {
          parts.push(`export ${k}=${shellQuote(v)}`);
        }
      }
    }
    const fullCmd = args.length > 0 ? `${command} ${args.map(shellQuote).join(' ')}` : command;
    parts.push(fullCmd);
    const composed = parts.join(' && ');

    const data = await this.request<Record<string, unknown>>(
      'POST',
      `/edge/v1/sandboxes/${encodeURIComponent(this.vmId!)}/exec`,
      {
        cmd: composed,
        timeout_secs: options.timeoutSecs ?? this.timeoutSecs,
      },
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
    const executionTimeMs = Number(daemon.elapsed_ms ?? 0);
    const success = Boolean(data.ok ?? true) && Boolean(daemon.ok ?? true) && exitCode === 0;
    return { success, exitCode, stdout, stderr, executionTimeMs };
  }

  public async writeFile(filePath: string, content: string): Promise<void> {
    const b64 = Buffer.from(content, 'utf8').toString('base64');
    const res = await this.executeCommand(
      `mkdir -p "$(dirname ${shellQuote(filePath)})" && printf %s ${shellQuote(b64)} | base64 -d > ${shellQuote(filePath)}`,
    );
    if (!res.success) {
      throw new Error(`writeFile(${filePath}) failed: ${res.stderr || res.stdout}`);
    }
  }

  public async readFile(filePath: string): Promise<string> {
    const res = await this.executeCommand(`base64 -w 0 ${shellQuote(filePath)}`);
    if (!res.success) {
      throw new Error(`readFile(${filePath}) failed: ${res.stderr || res.stdout}`);
    }
    return Buffer.from(res.stdout.trim(), 'base64').toString('utf8');
  }

  public async scale(options: ScaleOptions): Promise<Record<string, unknown>> {
    if (!this.vmId) {
      throw new Error('Cannot scale ChronoVMSandbox before start()');
    }
    const payload: Record<string, unknown> = {};
    if (options.cpus !== undefined) {
      payload.vcpus = options.cpus;
      this.cpus = options.cpus;
    }
    if (options.memMib !== undefined) {
      payload.mem_mib = options.memMib;
      this.memMib = options.memMib;
    }
    if (options.netMbps !== undefined) {
      payload.net_mbps = options.netMbps;
    }
    return this.request<Record<string, unknown>>(
      'POST',
      `/edge/v1/sandboxes/${encodeURIComponent(this.vmId)}/scale`,
      payload,
    );
  }

  public async sleep(): Promise<void> {
    if (!this.vmId) return;
    await this.request('POST', `/edge/v1/sandboxes/${encodeURIComponent(this.vmId)}/sleep`, {});
    this.status = 'sleeping';
  }

  public async wake(): Promise<void> {
    if (!this.vmId) return;
    await this.request('POST', `/edge/v1/sandboxes/${encodeURIComponent(this.vmId)}/wake`, {});
    this.status = 'running';
  }

  public async stop(): Promise<void> {
    if (!this.vmId) {
      this.status = 'stopped';
      return;
    }
    const target = this.vmId;
    this.vmId = null;
    this.status = 'stopped';
    await this.request('DELETE', `/edge/v1/sandboxes/${encodeURIComponent(target)}`);
  }

  public async destroy(): Promise<void> {
    await this.stop();
  }

  public getInfo(): SandboxInfo {
    return {
      id: this.id,
      name: this.name,
      provider: this.provider,
      status: this.status,
      vmId: this.vmId,
      template: this.template,
      cpus: this.cpus,
      memMib: this.memMib,
      baseUrl: this.baseUrl,
    };
  }

  public getInstructions(): string {
    return (
      'ChronoVM hardware-isolated bare-metal Linux 6.12 KVM microVM sandbox. ' +
      'Run shell commands via executeCommand(), read/write files inside /workspace, ' +
      'and scale live up to 32 vCPU / 64 GiB with zero reboot.'
    );
  }
}

export function createChronoVMSandbox(options: ChronoVMSandboxOptions = {}): ChronoVMSandbox {
  return new ChronoVMSandbox(options);
}
