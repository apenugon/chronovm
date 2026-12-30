/**
 * @chronovm/sdk — zero-dependency agent-framework adapters.
 *
 * Bridges the ChronoVM Edge gateway (Tracks A/B/C) into popular agent
 * tool-calling frameworks. Every adapter is pure data-in/data-out:
 * it returns plain tool descriptors plus async execute functions, so it
 * can be registered with Vercel AI SDK, the OpenAI Agents SDK, or the
 * Anthropic Claude Agent SDK without importing any of those packages.
 */

import type { ChronoVMClient, Edge } from './index.js';

/** Minimal client shape accepted by the adapters (structural subset of {@link ChronoVMClient}). */
export interface ChronoVMClientLike {
  edge: Edge;
}

export interface AdapterOptions {
  /** Default org session/bearer token used by the client. */
  apiKey?: string;
  /** Prefix applied to every generated tool name. */
  toolPrefix?: string;
  /** Restrict the exported tool set to this allowlist (by suffix, e.g. `wasm_run`). */
  tools?: string[];
}

/** Generic tool descriptor: name + description + async JSON-Schema execute. */
export interface AgentTool {
  name: string;
  description: string;
  /** JSON-Schema parameter object. */
  parameters: Record<string, unknown>;
  execute: (args: Record<string, unknown>) => Promise<unknown>;
}

/** Framework registration bundles returned by each adapter. */
export interface AgentToolBundle {
  /** Tool name -> descriptor (Vercel AI SDK / Anthropic shape). */
  tools: Record<string, AgentTool>;
  /** OpenAI-style function-tool array (`{ type: 'function', function: {...} }`). */
  openaiTools: Array<{ type: 'function'; function: { name: string; description: string; parameters: Record<string, unknown> } }>;
  /** Anthropic-style tool array (`{ name, description, input_schema }`). */
  anthropicTools: Array<{ name: string; description: string; input_schema: Record<string, unknown> }>;
}

function buildBundle(tools: AgentTool[]): AgentToolBundle {
  const byName: Record<string, AgentTool> = {};
  for (const t of tools) byName[t.name] = t;
  return {
    tools: byName,
    openaiTools: tools.map((t) => ({
      type: 'function' as const,
      function: { name: t.name, description: t.description, parameters: t.parameters },
    })),
    anthropicTools: tools.map((t) => ({
      name: t.name,
      description: t.description,
      input_schema: t.parameters,
    })),
  };
}

/** Shared ChronoVM tool surface implemented identically by every adapter. */
function chronoTools(client: ChronoVMClientLike, opts: AdapterOptions): AgentTool[] {
  const edge = client.edge;
  const p = opts.toolPrefix ?? '';
  const allowed = opts.tools;
  const tools: AgentTool[] = [];

  const add = (suffix: string, description: string, parameters: Record<string, unknown>, execute: (args: Record<string, unknown>) => Promise<unknown>): void => {
    if (allowed !== undefined && !allowed.includes(suffix)) return;
    tools.push({ name: `${p}${suffix}`, description, parameters, execute });
  };

  add(
    'sandbox_exec',
    'Run a shell command inside a deterministic ChronoVM microVM sandbox with idempotent replay. Returns { ok, vmId, stdout }. The sandbox is created automatically when vmId is omitted.',
    {
      type: 'object',
      properties: {
        vmId: { type: 'string', description: 'Existing sandbox id. Omit to fork a fresh one from template.' },
        template: { type: 'string', description: 'Snapshot template used when creating (default coding-agent).' },
        cmd: { type: 'string', description: 'Shell command to execute.' },
        idempotencyKey: { type: 'string', description: 'Optional key; identical repeats are served from cache.' },
        timeoutSecs: { type: 'number', description: 'Per-exec timeout seconds (1..600).' },
      },
      required: ['cmd'],
    },
    async (a) => {
      const cmd = String(a['cmd'] ?? 'uname -sr');
      const idempotencyKey = typeof a['idempotencyKey'] === 'string' ? a['idempotencyKey'] : undefined;
      const timeoutSecs = typeof a['timeoutSecs'] === 'number' ? a['timeoutSecs'] : undefined;
      let vmId = typeof a['vmId'] === 'string' ? a['vmId'] : '';
      if (vmId === '') {
        const template = typeof a['template'] === 'string' ? a['template'] : 'coding-agent';
        const sbx = await edge.sandbox(undefined, { template });
        vmId = sbx.vmId;
      }
      const res = await edge.exec(vmId, { cmd, ...(idempotencyKey !== undefined ? { idempotencyKey } : {}), ...(timeoutSecs !== undefined ? { timeoutSecs } : {}) });
      return { ...res, vmId };
    },
  );

  add(
    'sandbox_scale',
    'Live-resize a running sandbox: vCPUs (1..8), RAM (256..16384 MiB), network (Mbps), disk IOPS. Zero downtime.',
    {
      type: 'object',
      properties: {
        vmId: { type: 'string', description: 'Sandbox id.' },
        vcpus: { type: 'number' },
        memMib: { type: 'number' },
        netMbps: { type: 'number' },
        diskIops: { type: 'number' },
      },
      required: ['vmId'],
    },
    async (a) => {
      const vmId = String(a['vmId']);
      return edge.scale(vmId, {
        ...(typeof a['vcpus'] === 'number' ? { vcpus: a['vcpus'] } : {}),
        ...(typeof a['memMib'] === 'number' ? { memMib: a['memMib'] } : {}),
        ...(typeof a['netMbps'] === 'number' ? { netMbps: a['netMbps'] } : {}),
        ...(typeof a['diskIops'] === 'number' ? { diskIops: a['diskIops'] } : {}),
      });
    },
  );

  add(
    'sandbox_sleep',
    'Merkle-checkpoint a sandbox and park it at $0.00/hr idle compute cost. Wake with sandbox_wake or automatically on the next appUrl hit.',
    { type: 'object', properties: { vmId: { type: 'string' } }, required: ['vmId'] },
    async (a) => edge.sleep(String(a['vmId'])),
  );

  add(
    'sandbox_wake',
    'Wake a sleeping sandbox from its Merkle sleep checkpoint (typically <50ms, $0 wake fee).',
    { type: 'object', properties: { vmId: { type: 'string' } }, required: ['vmId'] },
    async (a) => edge.wake(String(a['vmId'])),
  );

  add(
    'sandbox_app_url',
    'Fetch a sandbox-hosted preview URL (/edge/app/<port>-<vmId>/<subpath>). Sleeping sandboxes auto-wake in ~2ms.',
    {
      type: 'object',
      properties: {
        vmId: { type: 'string' },
        port: { type: 'number' },
        subpath: { type: 'string', description: 'Path under the app root (defaults to index.html server-side).' },
      },
      required: ['vmId', 'port'],
    },
    async (a) => edge.appUrl(String(a['vmId']), Number(a['port'] ?? 8080), typeof a['subpath'] === 'string' ? a['subpath'] : ''),
  );

  add(
    'wasm_run',
    'Run a Tier 0 ChronoWasm module inside the wasmi fuel/mem sandbox (microsecond cold start). Builtin modules: add, erp_order_total, material_shortage, json_echo_isolate, fuel_bomb_test.',
    {
      type: 'object',
      properties: {
        module: { type: 'string', description: 'Wasm module name.' },
        args: { type: 'array', items: {}, description: 'Positional integer args.' },
        input: { description: 'JSON input for json_echo_isolate-style modules.' },
        fuelLimit: { type: 'number', description: 'Instruction fuel budget (fuel-bomb containment).' },
      },
      required: ['module'],
    },
    async (a) =>
      edge.wasmRun({
        module: String(a['module']),
        ...(Array.isArray(a['args']) ? { args: a['args'] as unknown[] } : {}),
        ...(a['input'] !== undefined ? { input: a['input'] } : {}),
        ...(typeof a['fuelLimit'] === 'number' ? { fuelLimit: a['fuelLimit'] } : {}),
      }),
  );

  add(
    'execute',
    'Heterogeneous execute router: tier=auto routes wasm vs KVM by workload shape, evaluates post-conditions, and returns a signed verifiable receipt. Idempotent by key.',
    {
      type: 'object',
      properties: {
        tier: { type: 'string', enum: ['auto', 'wasm', 'kvm', 'gpu'] },
        module: { type: 'string', description: 'Wasm module (wasm tier).' },
        args: { type: 'array', items: {} },
        cmd: { type: 'string', description: 'Shell command (kvm tier).' },
        postConditions: { type: 'object', description: 'e.g. { return_value_max: 100 } or { must_contain: ["OK"] }.' },
        idempotencyKey: { type: 'string' },
      },
    },
    async (a) =>
      edge.execute({
        ...(typeof a['tier'] === 'string' ? { tier: a['tier'] } : {}),
        ...(typeof a['module'] === 'string' ? { module: a['module'] } : {}),
        ...(Array.isArray(a['args']) ? { args: a['args'] as unknown[] } : {}),
        ...(typeof a['cmd'] === 'string' ? { cmd: a['cmd'] } : {}),
        ...(typeof a['postConditions'] === 'object' && a['postConditions'] !== null ? { postConditions: a['postConditions'] as Record<string, unknown> } : {}),
        ...(typeof a['idempotencyKey'] === 'string' ? { idempotencyKey: a['idempotencyKey'] } : {}),
      }),
  );

  add(
    'swarm_run',
    'Fan out up to 16 heterogeneous tasks across wasm/KVM branches: mode=race (first correct wins), merge (3-way ChronoFS merge), or quorum.',
    {
      type: 'object',
      properties: {
        mode: { type: 'string', enum: ['race', 'merge', 'quorum', 'all'] },
        tasks: {
          type: 'array',
          items: {
            type: 'object',
            properties: {
              name: { type: 'string' },
              tier: { type: 'string', enum: ['wasm', 'kvm', 'gpu'] },
              module: { type: 'string' },
              args: { type: 'array', items: {} },
              cmd: { type: 'string' },
            },
            required: ['name', 'tier'],
          },
        },
      },
      required: ['mode', 'tasks'],
    },
    async (a) =>
      edge.swarmRun({
        mode: String(a['mode'] ?? 'race'),
        tasks: (Array.isArray(a['tasks']) ? a['tasks'] : []) as Array<{ name: string; tier: string; module?: string; args?: unknown[]; cmd?: string }>,
      }),
  );

  add(
    'gate_propose',
    'Propose a business action against a ChronoGate policy: ALLOW (commit), DENY, or REQUIRE_APPROVAL with a $0-idle Merkle HITL freeze of the VM.',
    {
      type: 'object',
      properties: {
        actionType: { type: 'string', description: 'e.g. erp.modify_order.' },
        resourceId: { type: 'string' },
        params: { type: 'object', description: 'Action parameters, e.g. { amount_cents: 250000 }.' },
        vmId: { type: 'string', description: 'VM to freeze at $0/hr while awaiting approval.' },
        idempotencyKey: { type: 'string' },
      },
      required: ['actionType'],
    },
    async (a) =>
      edge.gatePropose({
        actionType: String(a['actionType']),
        ...(typeof a['resourceId'] === 'string' ? { resourceId: a['resourceId'] } : {}),
        ...(typeof a['params'] === 'object' && a['params'] !== null ? { params: a['params'] as Record<string, unknown> } : {}),
        ...(typeof a['vmId'] === 'string' ? { vmId: a['vmId'] } : {}),
        ...(typeof a['idempotencyKey'] === 'string' ? { idempotencyKey: a['idempotencyKey'] } : {}),
      }),
  );

  add(
    'gate_approve',
    'Approve a pending ChronoGate HITL approval (resumes a Merkle-frozen VM from its $0-idle checkpoint).',
    { type: 'object', properties: { approvalId: { type: 'string' } }, required: ['approvalId'] },
    async (a) => edge.gateApprove(String(a['approvalId'])),
  );

  add(
    'outbox_dispatch',
    'Exactly-once transactional action dispatch: first call commits, repeats of the same idempotencyKey are deduplicated with zero duplicate side effects.',
    {
      type: 'object',
      properties: {
        idempotencyKey: { type: 'string' },
        actionType: { type: 'string' },
        resourceId: { type: 'string' },
        payload: { type: 'object', description: 'Extra fields (amount, etc.) merged into the action.' },
      },
      required: ['idempotencyKey', 'actionType'],
    },
    async (a) =>
      edge.outboxDispatch({
        idempotencyKey: String(a['idempotencyKey']),
        actionType: String(a['actionType']),
        ...(typeof a['resourceId'] === 'string' ? { resourceId: a['resourceId'] } : {}),
        ...(typeof a['payload'] === 'object' && a['payload'] !== null ? { payload: a['payload'] as Record<string, unknown> } : {}),
      }),
  );

  add(
    'verify_receipt',
    'Verify a signed ChronoVM execution receipt (Merkle bundle hash + signature integrity).',
    { type: 'object', properties: { receiptId: { type: 'string' } }, required: ['receiptId'] },
    async (a) => edge.verifyReceipt(String(a['receiptId'])),
  );

  add(
    'create_proxy_token',
    'Mint a revocable per-worker LLM proxy token with spend cap and model allowlist.',
    {
      type: 'object',
      properties: {
        label: { type: 'string' },
        spendCapMicros: { type: 'number' },
        allowedModels: { type: 'string', description: 'Comma-separated model ids.' },
      },
      required: ['label'],
    },
    async (a) =>
      edge.createProxyToken({
        label: String(a['label']),
        ...(typeof a['spendCapMicros'] === 'number' ? { spendCapMicros: a['spendCapMicros'] } : {}),
        ...(typeof a['allowedModels'] === 'string' ? { allowedModels: a['allowedModels'] } : {}),
      }),
  );

  return tools;
}

/**
 * Vercel AI SDK adapter — register with `tools: createVercelAiTools(client).tools`.
 *
 * ```ts
 * import { generateText } from 'ai';
 * import { ChronoVMClient } from '@chronovm/sdk';
 * import { createVercelAiTools } from '@chronovm/sdk/adapters';
 *
 * const client = new ChronoVMClient({ edgeBaseUrl: 'http://127.0.0.1:8825' });
 * const { tools } = createVercelAiTools(client, {});
 * await generateText({ /* model, prompt, tools *\/ });
 * ```
 */
export function createVercelAiTools(client: ChronoVMClientLike, opts: AdapterOptions = {}): AgentToolBundle {
  return buildBundle(chronoTools(client, opts));
}

/**
 * OpenAI Agents SDK adapter — the `openaiTools` array is directly
 * serializable as Chat Completions / Responses API function tools.
 */
export function createOpenAiAgentTools(client: ChronoVMClientLike, opts: AdapterOptions = {}): AgentToolBundle {
  return buildBundle(chronoTools(client, opts));
}

/**
 * Anthropic Claude Agent SDK adapter — `anthropicTools` matches the
 * `{ name, description, input_schema }` shape accepted by the Messages API.
 */
export function createClaudeAgentTools(client: ChronoVMClientLike, opts: AdapterOptions = {}): AgentToolBundle {
  return buildBundle(chronoTools(client, opts));
}

export interface ChronoVMSandboxOptions {
  /** Logical sandbox identifier (used as label/prefix). */
  id?: string;
  /** ChronoVM API key; defaults to `process.env.CHRONOVM_API_KEY`. */
  apiKey?: string;
  /** ChronoVM Edge base URL; defaults to `https://chronovm.com`. */
  baseUrl?: string;
  /** MicroVM template (e.g. `base`, `smp-4vcpu`, `smp-8vcpu`). */
  template?: string;
  /** vCPU count (1..32). */
  cpus?: number;
  /** Memory in MiB (e.g. 2048, 8192). */
  memMib?: number;
}

export interface MastraCommandResult {
  success: boolean;
  stdout: string;
  stderr: string;
  exitCode: number;
  executionTimeMs: number;
}

function shellQuote(arg: string): string {
  if (/^[A-Za-z0-9_./:=+-]+$/.test(arg)) return arg;
  return "'" + arg.replace(/'/g, "'\"'\"'") + "'";
}

/**
 * Mastra `WorkspaceSandbox` adapter backed by bare-metal Linux 6.12 KVM microVMs on ChronoVM.
 *
 * ```ts
 * import { Workspace } from '@mastra/core/workspace';
 * import { ChronoVMSandbox } from 'chronovm/adapters';
 *
 * const workspace = new Workspace({
 *   sandbox: new ChronoVMSandbox({ id: 'my-project', template: 'smp-4vcpu' }),
 * });
 * ```
 */
export class ChronoVMSandbox {
  public readonly id: string;
  public readonly name = 'ChronoVMSandbox';
  public readonly provider = 'chronovm';
  public status: 'stopped' | 'running' | 'error' = 'stopped';

  private readonly apiKey: string;
  private readonly baseUrl: string;
  private readonly template: string;
  private readonly cpus?: number;
  private readonly memMib?: number;
  private vmId: string | null = null;

  constructor(options: ChronoVMSandboxOptions = {}) {
    this.id = options.id ?? `chronovm-${Date.now().toString(36)}`;
    this.apiKey = options.apiKey ?? (typeof process !== 'undefined' ? (process.env['CHRONOVM_API_KEY'] ?? '') : '');
    const rawBase = (options.baseUrl ?? 'https://chronovm.com').replace(/\/+$/, '');
    const parsedUrl = new URL(rawBase);
    const isLocal = parsedUrl.hostname === 'localhost' || parsedUrl.hostname === '127.0.0.1' || parsedUrl.hostname === '::1';
    if (parsedUrl.protocol !== 'https:' && !isLocal) {
      throw new Error(`ChronoVMSandbox baseUrl must use https:// (got ${parsedUrl.protocol})`);
    }
    this.baseUrl = rawBase;
    this.template = options.template ?? 'base';
    if (options.cpus !== undefined) this.cpus = options.cpus;
    if (options.memMib !== undefined) this.memMib = options.memMib;
  }

  private async req<T>(path: string, body?: Record<string, unknown>): Promise<T> {
    if (!this.apiKey) {
      throw new Error('CHRONOVM_API_KEY is required (get a free $5 key at https://chronovm.com/edge/auth/github/start)');
    }
    const res = await fetch(`${this.baseUrl}${path}`, {
      method: 'POST',
      redirect: 'error',
      headers: {
        Authorization: `Bearer ${this.apiKey}`,
        'Content-Type': 'application/json',
        'User-Agent': 'chronovm-ts/0.4.2 (mastra-sandbox)',
      },
      body: JSON.stringify(body ?? {}),
    });
    const text = await res.text();
    let parsed: Record<string, unknown> = {};
    try {
      parsed = JSON.parse(text) as Record<string, unknown>;
    } catch {
      throw new Error(`ChronoVM HTTP ${res.status}: ${text.slice(0, 200)}`);
    }
    if (!res.ok || parsed['ok'] === false) {
      throw new Error(String(parsed['error'] ?? `ChronoVM HTTP ${res.status}`));
    }
    return parsed as T;
  }

  async start(): Promise<void> {
    if (this.vmId && this.status === 'running') return;
    const payload: Record<string, unknown> = { template: this.template };
    if (this.cpus !== undefined) payload['cpus'] = this.cpus;
    if (this.memMib !== undefined) payload['mem_mib'] = this.memMib;
    const out = await this.req<{ vm_id?: string; id?: string }>('/edge/v1/sandboxes', payload);
    this.vmId = out.vm_id ?? out.id ?? null;
    if (!this.vmId) throw new Error('ChronoVM did not return a vm_id');
    this.status = 'running';
  }

  async executeCommand(
    command: string,
    args: string[] = [],
    options?: { cwd?: string; env?: Record<string, string>; timeout?: number },
  ): Promise<MastraCommandResult> {
    if (!this.vmId || this.status !== 'running') {
      await this.start();
    }
    const envPrefix = options?.env
      ? Object.entries(options.env)
          .map(([k, v]) => `${k}=${shellQuote(v)}`)
          .join(' ') + ' '
      : '';
    const cwdPrefix = options?.cwd ? `cd ${shellQuote(options.cwd)} && ` : '';
    const cmdLine = `${cwdPrefix}${envPrefix}${[command, ...args.map(shellQuote)].join(' ')}`;
    const started = Date.now();
    const out = await this.req<{
      daemon?: { clean_stdout?: string; stdout?: string; stderr?: string; exit_code?: number; elapsed_ms?: number };
      stdout?: string;
      stderr?: string;
      exit_code?: number;
    }>(`/edge/v1/sandboxes/${this.vmId}/exec`, {
      cmd: cmdLine,
      ...(options?.timeout ? { timeout_ms: options.timeout } : {}),
    });
    const d = out.daemon;
    const exitCode = d?.exit_code ?? out.exit_code ?? 0;
    const stdout = d?.clean_stdout ?? d?.stdout ?? out.stdout ?? '';
    const stderr = d?.stderr ?? out.stderr ?? '';
    return {
      success: exitCode === 0,
      stdout,
      stderr,
      exitCode,
      executionTimeMs: d?.elapsed_ms ?? Date.now() - started,
    };
  }

  async stop(): Promise<void> {
    if (!this.vmId) return;
    try {
      await this.req(`/edge/v1/sandboxes/${this.vmId}/stop`, {});
    } finally {
      this.status = 'stopped';
    }
  }

  async destroy(): Promise<void> {
    await this.stop();
    this.vmId = null;
  }

  getInfo(): { id: string; name: string; provider: string; status: string; vmId: string | null } {
    return { id: this.id, name: this.name, provider: this.provider, status: this.status, vmId: this.vmId };
  }
}
