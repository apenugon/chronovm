declare const process: { env: Record<string, string | undefined> };

export interface ChronoVMToolsOptions {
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
  /** Default execution timeout in seconds (default: 120). */
  defaultTimeoutSecs?: number;
  /** Optional custom fetch implementation (useful for tests). */
  fetchImpl?: typeof fetch;
}

export interface JsonSchemaWrapper {
  readonly jsonSchema: Record<string, unknown>;
}

export interface ChronoVMAiTool<TArgs = Record<string, unknown>, TResult = Record<string, unknown>> {
  description: string;
  inputSchema: JsonSchemaWrapper;
  parameters: JsonSchemaWrapper;
  execute: (args: TArgs) => Promise<TResult>;
}

export interface ChronoVMExecOutput {
  ok: boolean;
  vm_id: string;
  exit_code: number;
  stdout: string;
  stderr: string;
  elapsed_ms: number;
}

export interface ChronoVMToolSet {
  chronovm_run_code: ChronoVMAiTool<
    { cmd: string; cpus?: number; mem_mib?: number; template?: string; timeout_secs?: number },
    ChronoVMExecOutput
  >;
  chronovm_create_sandbox: ChronoVMAiTool<
    { template?: string; cpus?: number; mem_mib?: number },
    { ok: boolean; vm_id: string; template: string; cpus: number; mem_mib: number }
  >;
  chronovm_exec: ChronoVMAiTool<
    { vm_id: string; cmd: string; timeout_secs?: number },
    ChronoVMExecOutput
  >;
  chronovm_scale: ChronoVMAiTool<
    { vm_id: string; cpus?: number; mem_mib?: number },
    Record<string, unknown>
  >;
  chronovm_sleep: ChronoVMAiTool<{ vm_id: string }, Record<string, unknown>>;
  chronovm_wake: ChronoVMAiTool<{ vm_id: string }, Record<string, unknown>>;
  chronovm_delete_sandbox: ChronoVMAiTool<{ vm_id: string }, Record<string, unknown>>;
}

const DEFAULT_BASE_URL = 'https://chronovm.com';

function schema(jsonSchema: Record<string, unknown>): JsonSchemaWrapper {
  return { jsonSchema };
}

export function createChronoVMTools(options: ChronoVMToolsOptions = {}): ChronoVMToolSet {
  const apiKey = options.apiKey ?? process.env.CHRONOVM_API_KEY ?? '';
  const baseUrl = (options.baseUrl ?? process.env.CHRONOVM_EDGE_URL ?? DEFAULT_BASE_URL).replace(/\/+$/, '');
  const defaultTemplate = options.defaultTemplate ?? 'base';
  const defaultCpus = options.defaultCpus ?? 2;
  const defaultMemMib = options.defaultMemMib ?? 2048;
  const defaultTimeoutSecs = options.defaultTimeoutSecs ?? 120;
  const fetchImpl = options.fetchImpl ?? fetch;

  async function req<T = Record<string, unknown>>(
    method: string,
    path: string,
    body?: Record<string, unknown>,
  ): Promise<T> {
    if (!apiKey) {
      throw new Error(
        'ChronoVM API key required: pass apiKey or set CHRONOVM_API_KEY ' +
          '(free $5 key at https://chronovm.com/studio?tab=billing&mode=register&utm_source=npm_ai_sdk_chronovm ' +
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

  async function execInVm(vmId: string, cmd: string, timeoutSecs: number): Promise<ChronoVMExecOutput> {
    const data = await req<Record<string, unknown>>(
      'POST',
      `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/exec`,
      { cmd, timeout_secs: timeoutSecs },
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
      vm_id: vmId,
      exit_code: Number(daemon.exit_code ?? 0),
      stdout,
      stderr: String(daemon.stderr ?? ''),
      elapsed_ms: Number(daemon.elapsed_ms ?? 0),
    };
  }

  const runCodeSchema = schema({
    type: 'object',
    properties: {
      cmd: { type: 'string', description: 'Shell or Python command to run inside the Linux 6.12 KVM microVM.' },
      cpus: { type: 'integer', minimum: 1, maximum: 32, description: 'vCPU count (1-32).' },
      mem_mib: { type: 'integer', minimum: 256, maximum: 65536, description: 'RAM in MiB (256-65536).' },
      template: { type: 'string', description: "Sandbox template (e.g. 'base', 'coding-agent')." },
      timeout_secs: { type: 'integer', minimum: 1, maximum: 600, description: 'Timeout in seconds.' },
    },
    required: ['cmd'],
    additionalProperties: false,
  });

  const createSchema = schema({
    type: 'object',
    properties: {
      template: { type: 'string', description: "Sandbox template (e.g. 'base', 'coding-agent')." },
      cpus: { type: 'integer', minimum: 1, maximum: 32, description: 'vCPU count (1-32).' },
      mem_mib: { type: 'integer', minimum: 256, maximum: 65536, description: 'RAM in MiB (256-65536).' },
    },
    additionalProperties: false,
  });

  const execSchema = schema({
    type: 'object',
    properties: {
      vm_id: { type: 'string', description: 'Target ChronoVM sandbox vm_id.' },
      cmd: { type: 'string', description: 'Shell command to execute.' },
      timeout_secs: { type: 'integer', minimum: 1, maximum: 600, description: 'Timeout in seconds.' },
    },
    required: ['vm_id', 'cmd'],
    additionalProperties: false,
  });

  const scaleSchema = schema({
    type: 'object',
    properties: {
      vm_id: { type: 'string', description: 'Target ChronoVM sandbox vm_id.' },
      cpus: { type: 'integer', minimum: 1, maximum: 32, description: 'New vCPU count.' },
      mem_mib: { type: 'integer', minimum: 256, maximum: 65536, description: 'New RAM limit in MiB.' },
    },
    required: ['vm_id'],
    additionalProperties: false,
  });

  const vmIdSchema = schema({
    type: 'object',
    properties: {
      vm_id: { type: 'string', description: 'Target ChronoVM sandbox vm_id.' },
    },
    required: ['vm_id'],
    additionalProperties: false,
  });

  return {
    chronovm_run_code: {
      description:
        'Execute a shell or Python command inside a fresh hardware-isolated ChronoVM bare-metal Linux 6.12 KVM microVM with automatic teardown.',
      inputSchema: runCodeSchema,
      parameters: runCodeSchema,
      execute: async ({ cmd, cpus, mem_mib, template, timeout_secs }) => {
        const created = await req<Record<string, unknown>>('POST', '/edge/v1/sandboxes', {
          template: template ?? defaultTemplate,
          vcpus: cpus ?? defaultCpus,
          mem_mib: mem_mib ?? defaultMemMib,
        });
        const vmId = String(created.vm_id ?? created.id ?? created.sandbox_id ?? '');
        if (!vmId) {
          throw new Error(`ChronoVM create_sandbox returned no vm_id: ${JSON.stringify(created)}`);
        }
        try {
          return await execInVm(vmId, cmd, timeout_secs ?? defaultTimeoutSecs);
        } finally {
          await req('DELETE', `/edge/v1/sandboxes/${encodeURIComponent(vmId)}`).catch(() => undefined);
        }
      },
    },
    chronovm_create_sandbox: {
      description: 'Boot a persistent ChronoVM bare-metal Linux 6.12 KVM microVM and return its vm_id.',
      inputSchema: createSchema,
      parameters: createSchema,
      execute: async ({ template, cpus, mem_mib }) => {
        const t = template ?? defaultTemplate;
        const c = cpus ?? defaultCpus;
        const m = mem_mib ?? defaultMemMib;
        const created = await req<Record<string, unknown>>('POST', '/edge/v1/sandboxes', {
          template: t,
          vcpus: c,
          mem_mib: m,
        });
        const vmId = String(created.vm_id ?? created.id ?? created.sandbox_id ?? '');
        return { ok: Boolean(vmId), vm_id: vmId, template: t, cpus: c, mem_mib: m };
      },
    },
    chronovm_exec: {
      description: 'Run a shell or Python command inside an existing ChronoVM sandbox vm_id.',
      inputSchema: execSchema,
      parameters: execSchema,
      execute: async ({ vm_id, cmd, timeout_secs }) =>
        execInVm(vm_id, cmd, timeout_secs ?? defaultTimeoutSecs),
    },
    chronovm_scale: {
      description: 'Live-scale vCPUs and RAM of a running ChronoVM microVM up to 32 vCPU / 64 GiB with zero reboot.',
      inputSchema: scaleSchema,
      parameters: scaleSchema,
      execute: async ({ vm_id, cpus, mem_mib }) => {
        const payload: Record<string, unknown> = {};
        if (cpus !== undefined) payload.vcpus = cpus;
        if (mem_mib !== undefined) payload.mem_mib = mem_mib;
        return req('POST', `/edge/v1/sandboxes/${encodeURIComponent(vm_id)}/scale`, payload);
      },
    },
    chronovm_sleep: {
      description: 'Freeze a running ChronoVM microVM at $0.00/hr while preserving full RAM + disk state.',
      inputSchema: vmIdSchema,
      parameters: vmIdSchema,
      execute: async ({ vm_id }) =>
        req('POST', `/edge/v1/sandboxes/${encodeURIComponent(vm_id)}/sleep`, {}),
    },
    chronovm_wake: {
      description: 'Wake a frozen ChronoVM microVM in ~7 ms.',
      inputSchema: vmIdSchema,
      parameters: vmIdSchema,
      execute: async ({ vm_id }) =>
        req('POST', `/edge/v1/sandboxes/${encodeURIComponent(vm_id)}/wake`, {}),
    },
    chronovm_delete_sandbox: {
      description: 'Destroy a ChronoVM microVM cleanly.',
      inputSchema: vmIdSchema,
      parameters: vmIdSchema,
      execute: async ({ vm_id }) =>
        req('DELETE', `/edge/v1/sandboxes/${encodeURIComponent(vm_id)}`),
    },
  };
}
