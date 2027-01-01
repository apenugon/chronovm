declare const process: { env: Record<string, string | undefined> };

export interface LlamaIndexChronoVMOptions {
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

export interface LlamaIndexToolMetadata {
  name: string;
  description: string;
  parameters: {
    type: 'object';
    properties: Record<string, unknown>;
    required?: string[];
    additionalProperties?: boolean;
  };
}

export interface LlamaIndexChronoVMTool<TInput = Record<string, unknown>> {
  metadata: LlamaIndexToolMetadata;
  call: (input: TInput) => Promise<string>;
}

const DEFAULT_BASE_URL = 'https://chronovm.com';

export function createLlamaIndexChronoVMTools(
  options: LlamaIndexChronoVMOptions = {},
): LlamaIndexChronoVMTool[] {
  const apiKey = options.apiKey ?? process.env.CHRONOVM_API_KEY ?? '';
  const baseUrl = (options.baseUrl ?? process.env.CHRONOVM_EDGE_URL ?? DEFAULT_BASE_URL).replace(/\/+$/, '');
  const defaultTemplate = options.defaultTemplate ?? 'base';
  const defaultCpus = options.defaultCpus ?? 2;
  const defaultMemMib = options.defaultMemMib ?? 2048;
  const defaultTimeoutSecs = options.defaultTimeoutSecs ?? 120;
  const fetchImpl = options.fetchImpl ?? fetch;

  async function req(
    method: string,
    path: string,
    body?: Record<string, unknown>,
  ): Promise<Record<string, unknown>> {
    if (!apiKey) {
      throw new Error(
        'ChronoVM API key required: pass apiKey or set CHRONOVM_API_KEY ' +
          '(free $5 key at https://chronovm.com/studio?tab=billing&mode=register&utm_source=npm_llamaindex_chronovm ' +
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

  async function execInVm(vmId: string, cmd: string, timeoutSecs: number): Promise<Record<string, unknown>> {
    const data = await req('POST', `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/exec`, {
      cmd,
      timeout_secs: timeoutSecs,
    });
    const daemon = (typeof data.daemon === 'object' && data.daemon !== null
      ? data.daemon
      : {}) as Record<string, unknown>;
    const stdout =
      typeof daemon.clean_stdout === 'string'
        ? daemon.clean_stdout
        : String(daemon.stdout ?? '');
    return {
      ok: Boolean(data.ok ?? true) && Boolean(daemon.ok ?? true),
      vm_id: vmId,
      exit_code: Number(daemon.exit_code ?? 0),
      stdout,
      stderr: String(daemon.stderr ?? ''),
      elapsed_ms: Number(daemon.elapsed_ms ?? 0),
    };
  }

  return [
    {
      metadata: {
        name: 'chronovm_run_code',
        description:
          'Execute a shell or Python command inside a fresh hardware-isolated ChronoVM bare-metal Linux 6.12 KVM microVM with automatic teardown.',
        parameters: {
          type: 'object',
          properties: {
            cmd: { type: 'string', description: 'Shell or Python command to execute.' },
            cpus: { type: 'integer', minimum: 1, maximum: 32 },
            mem_mib: { type: 'integer', minimum: 256, maximum: 65536 },
            template: { type: 'string' },
          },
          required: ['cmd'],
          additionalProperties: false,
        },
      },
      call: async (input) => {
        const created = await req('POST', '/edge/v1/sandboxes', {
          template: typeof input.template === 'string' ? input.template : defaultTemplate,
          vcpus: typeof input.cpus === 'number' ? input.cpus : defaultCpus,
          mem_mib: typeof input.mem_mib === 'number' ? input.mem_mib : defaultMemMib,
        });
        const vmId = String(created.vm_id ?? created.id ?? created.sandbox_id ?? '');
        if (!vmId) {
          throw new Error(`ChronoVM create_sandbox returned no vm_id: ${JSON.stringify(created)}`);
        }
        try {
          const out = await execInVm(vmId, String(input.cmd), defaultTimeoutSecs);
          return JSON.stringify(out);
        } finally {
          await req('DELETE', `/edge/v1/sandboxes/${encodeURIComponent(vmId)}`).catch(() => undefined);
        }
      },
    },
    {
      metadata: {
        name: 'chronovm_create_sandbox',
        description: 'Boot a persistent ChronoVM bare-metal Linux 6.12 KVM microVM and return its vm_id.',
        parameters: {
          type: 'object',
          properties: {
            template: { type: 'string' },
            cpus: { type: 'integer', minimum: 1, maximum: 32 },
            mem_mib: { type: 'integer', minimum: 256, maximum: 65536 },
          },
          additionalProperties: false,
        },
      },
      call: async (input) => {
        const template = typeof input.template === 'string' ? input.template : defaultTemplate;
        const cpus = typeof input.cpus === 'number' ? input.cpus : defaultCpus;
        const memMib = typeof input.mem_mib === 'number' ? input.mem_mib : defaultMemMib;
        const created = await req('POST', '/edge/v1/sandboxes', {
          template,
          vcpus: cpus,
          mem_mib: memMib,
        });
        const vmId = String(created.vm_id ?? created.id ?? created.sandbox_id ?? '');
        return JSON.stringify({ ok: Boolean(vmId), vm_id: vmId, template, cpus, mem_mib: memMib });
      },
    },
    {
      metadata: {
        name: 'chronovm_exec',
        description: 'Execute a shell command inside an existing ChronoVM sandbox vm_id.',
        parameters: {
          type: 'object',
          properties: {
            vm_id: { type: 'string' },
            cmd: { type: 'string' },
          },
          required: ['vm_id', 'cmd'],
          additionalProperties: false,
        },
      },
      call: async (input) =>
        JSON.stringify(await execInVm(String(input.vm_id), String(input.cmd), defaultTimeoutSecs)),
    },
    {
      metadata: {
        name: 'chronovm_scale',
        description: 'Live-scale vCPUs and RAM of a running ChronoVM microVM up to 32 vCPU / 64 GiB with zero reboot.',
        parameters: {
          type: 'object',
          properties: {
            vm_id: { type: 'string' },
            cpus: { type: 'integer', minimum: 1, maximum: 32 },
            mem_mib: { type: 'integer', minimum: 256, maximum: 65536 },
          },
          required: ['vm_id'],
          additionalProperties: false,
        },
      },
      call: async (input) => {
        const payload: Record<string, unknown> = {};
        if (typeof input.cpus === 'number') payload.vcpus = input.cpus;
        if (typeof input.mem_mib === 'number') payload.mem_mib = input.mem_mib;
        return JSON.stringify(
          await req('POST', `/edge/v1/sandboxes/${encodeURIComponent(String(input.vm_id))}/scale`, payload),
        );
      },
    },
    {
      metadata: {
        name: 'chronovm_sleep',
        description: 'Freeze a running ChronoVM microVM at $0.00/hr while preserving RAM and disk state.',
        parameters: {
          type: 'object',
          properties: { vm_id: { type: 'string' } },
          required: ['vm_id'],
          additionalProperties: false,
        },
      },
      call: async (input) =>
        JSON.stringify(await req('POST', `/edge/v1/sandboxes/${encodeURIComponent(String(input.vm_id))}/sleep`, {})),
    },
    {
      metadata: {
        name: 'chronovm_delete_sandbox',
        description: 'Destroy a ChronoVM microVM cleanly.',
        parameters: {
          type: 'object',
          properties: { vm_id: { type: 'string' } },
          required: ['vm_id'],
          additionalProperties: false,
        },
      },
      call: async (input) =>
        JSON.stringify(await req('DELETE', `/edge/v1/sandboxes/${encodeURIComponent(String(input.vm_id))}`)),
    },
  ];
}
