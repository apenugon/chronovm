/**
 * activepieces-piece-chronovm
 *
 * Standalone, zero-dependency, strict-TypeScript Activepieces community piece
 * adapter for ChronoVM — bare-metal AMD Zen 5 Linux 6.12 KVM microVMs with
 * live Merkle CoW forks and $0/hr sleep.
 *
 * The Activepieces framework shapes (`createPiece`, `createAction`, `Property`,
 * `PieceAuth`) are re-declared here as structural interfaces so this package
 * compiles with ZERO external npm installs, yet remains structurally
 * compatible with the real `@activepieces/pieces-framework` and
 * `@activepieces/pieces-common` types used in
 * `packages/pieces/community/*` of activepieces/activepieces.
 *
 * Upstream reference for the real import layout:
 *   packages/pieces/community/bird/src/index.ts        (createPiece / PieceAuth)
 *   packages/pieces/community/bird/src/lib/actions/*   (createAction / Property)
 */

// ---------------------------------------------------------------------------
// Structural Activepieces framework interfaces (subset, upstream-compatible)
// ---------------------------------------------------------------------------

export interface PieceAuthValue {
  type: string;
  secret_text?: string;
}

export interface PieceAuthProperty<T extends PieceAuthValue> {
  displayName: string;
  description: string;
  required: boolean;
  validate?: (args: { auth: T }) => Promise<{ valid: boolean; error?: string }>;
}

export interface PieceAuth<Auth extends PieceAuthValue> {
  readonly __pieceAuthType: 'SECRET_TEXT';
  authProperty: PieceAuthProperty<Auth>;
}

export interface PropertyType<T = unknown> {
  readonly __propertyType: string;
  readonly displayName: string;
  readonly description: string;
  readonly required: boolean;
  readonly defaultValue?: T;
}

export interface PieceActionContext {
  props: Record<string, unknown>;
}

export interface PieceAction<T = unknown> {
  readonly __action: true;
  name: string;
  displayName: string;
  description: string;
  props: Record<string, PropertyType<string>>;
  run: (context: PieceActionContext) => Promise<T>;
}

export interface Piece<Auth extends PieceAuthValue = PieceAuthValue> {
  auth?: PieceAuth<Auth>;
  displayName: string;
  description: string;
  logoUrl?: string;
  actions: PieceAction<unknown>[];
  version: string;
}

/** Property factory mirroring `Property.*` from @activepieces/pieces-framework. */
export const Property = {
  ShortText<T = string>(props: {
    displayName: string;
    description?: string;
    required: boolean;
    defaultValue?: T;
  }): PropertyType<T> {
    return {
      __propertyType: 'SHORT_TEXT',
      displayName: props.displayName,
      description: props.description ?? '',
      required: props.required,
      ...(props.defaultValue === undefined ? {} : { defaultValue: props.defaultValue }),
    };
  },
  LongText<T = string>(props: {
    displayName: string;
    description?: string;
    required: boolean;
    defaultValue?: T;
  }): PropertyType<T> {
    return {
      __propertyType: 'LONG_TEXT',
      displayName: props.displayName,
      description: props.description ?? '',
      required: props.required,
      ...(props.defaultValue === undefined ? {} : { defaultValue: props.defaultValue }),
    };
  },
  Dropdown<T = string>(props: {
    displayName: string;
    description?: string;
    required: boolean;
    options: { options: Array<{ label: string; value: T }> };
    defaultValue?: T;
  }): PropertyType<T> {
    return {
      __propertyType: 'DROPDOWN',
      displayName: props.displayName,
      description: props.description ?? '',
      required: props.required,
      ...(props.defaultValue === undefined ? {} : { defaultValue: props.defaultValue }),
    };
  },
} as const;

export interface SecretTextOptions<Auth extends PieceAuthValue> {
  displayName: string;
  description: string;
  required: boolean;
  validate?: (args: { auth: string }) => Promise<{ valid: boolean; error?: string }>;
}

/** Mirrors `PieceAuth.SecretText` — the standard API-key auth shape. */
export function secretText<Auth extends PieceAuthValue>(
  options: SecretTextOptions<Auth>,
): PieceAuth<Auth> {
  const secretTextAuth: PieceAuth<Auth> = {
    __pieceAuthType: 'SECRET_TEXT',
    authProperty: {
      displayName: options.displayName,
      description: options.description,
      required: options.required,
      ...(options.validate === undefined
        ? {}
        : {
            validate: async ({ auth }: { auth: Auth }): Promise<{ valid: boolean; error?: string }> => {
              const result = await options.validate?.({ auth: auth.secret_text ?? '' });
              return result ?? { valid: false, error: 'Validation returned no result.' };
            },
          }),
    },
  };
  return secretTextAuth;
}

export interface CreatePieceArgs<Auth extends PieceAuthValue> {
  auth?: PieceAuth<Auth>;
  displayName: string;
  description: string;
  logoUrl?: string;
  version?: string;
  actions: Array<PieceAction<unknown>>;
}

export function createPiece<Auth extends PieceAuthValue>(args: CreatePieceArgs<Auth>): Piece<Auth> {
  return {
    ...(args.auth === undefined ? {} : { auth: args.auth }),
    displayName: args.displayName,
    description: args.description,
    ...(args.logoUrl === undefined ? {} : { logoUrl: args.logoUrl }),
    actions: args.actions,
    version: args.version ?? '0.1.0',
  };
}

export interface CreateActionArgs<T = unknown> {
  name: string;
  displayName: string;
  description: string;
  props: Record<string, PropertyType<string>>;
  run: (context: PieceActionContext) => Promise<T>;
}

export function createAction<T>(args: CreateActionArgs<T>): PieceAction<T> {
  return {
    __action: true as const,
    name: args.name,
    displayName: args.displayName,
    description: args.description,
    props: args.props,
    run: args.run,
  };
}

// ---------------------------------------------------------------------------
// ChronoVM Edge REST client — bare-metal AMD Zen 5 KVM microVMs
// ---------------------------------------------------------------------------

export const CHRONOVM_DEFAULT_BASE_URL = 'https://chronovm.com';
const CMD_DONE_MARKER = '__CMD_DONE__:';
const DEFAULT_TIMEOUT_SECS = 120;

export interface ChronoVMClientOptions {
  /** Edge control-plane base URL. Defaults to 'https://chronovm.com'. */
  baseUrl?: string;
  /** API key sent as `Authorization: Bearer <key>`. Never logged or persisted. */
  apiKey: string;
  /** Injectable for tests; defaults to globalThis.fetch. */
  fetchFn?: typeof fetch;
  /** Per-request timeout in seconds (server clamps 1..600). */
  timeoutSecs?: number;
}

export interface EdgeExecResult {
  ok: boolean;
  vmId: string;
  /** Guest stdout with the trailing `__CMD_DONE__:<rc>` sentinel stripped. */
  stdout: string;
  exitCode: number | null;
  ckptId: string | null;
}

export interface EdgeSandbox {
  vmId: string;
  template: string;
  merkleRoot: string | null;
  forkMs: number | null;
}

export interface EdgeCheckpoint {
  vmId: string;
  ckptId: string;
}

type Json = Record<string, unknown>;

function asString(value: unknown): string | null {
  return typeof value === 'string' && value.length > 0 ? value : null;
}

function asNumber(value: unknown): number | null {
  return typeof value === 'number' && Number.isFinite(value) ? value : null;
}

function asObject(value: unknown): Json {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
    ? (value as Json)
    : {};
}

/**
 * Strip ChronoVM's trailing `__CMD_DONE__:<rc>` sentinel from guest stdout and
 * return the clean output plus the parsed exit code.
 */
export function stripCmdDone(stdout: string): { clean: string; exitCode: number | null } {
  const match = /(?:^|\r?\n)__CMD_DONE__:(-?\d+)\r?\n?$/.exec(stdout);
  if (match === null) {
    return { clean: stdout, exitCode: null };
  }
  const rc = Number.parseInt(match[1] ?? '', 10);
  return { clean: stdout.slice(0, match.index), exitCode: Number.isFinite(rc) ? rc : null };
}

export class ChronoVMClient {
  readonly baseUrl: string;
  private readonly apiKey: string;
  private readonly fetchFn: typeof fetch;
  private readonly timeoutSecs: number;

  constructor(options: ChronoVMClientOptions) {
    this.baseUrl = options.baseUrl ?? CHRONOVM_DEFAULT_BASE_URL;
    this.apiKey = options.apiKey;
    this.fetchFn = options.fetchFn ?? globalThis.fetch.bind(globalThis);
    this.timeoutSecs = options.timeoutSecs ?? DEFAULT_TIMEOUT_SECS;
  }

  private async request<T>(method: string, path: string, body: Json | null = null): Promise<T> {
    const url = `${this.baseUrl}${path}`;
    const headers: Record<string, string> = {
      Accept: 'application/json',
      Authorization: `Bearer ${this.apiKey}`,
    };
    if (body !== null) {
      headers['Content-Type'] = 'application/json';
    }
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), this.timeoutSecs * 1000);
    let response: Response;
    try {
      response = await this.fetchFn(url, {
        method,
        headers,
        ...(body === null ? {} : { body: JSON.stringify(body) }),
        signal: controller.signal,
      });
    } finally {
      clearTimeout(timer);
    }
    const text = await response.text();
    const data: Json = text.length > 0 ? (JSON.parse(text) as unknown as Json) : {};
    if (!response.ok) {
      const message =
        asString(asObject(data)['error']) ??
        asString(asObject(asObject(data)['data'])['error']) ??
        `ChronoVM request failed with HTTP ${String(response.status)}`;
      throw new Error(message);
    }
    return asObject(data)['data'] !== undefined ? (asObject(data)['data'] as T) : (data as T);
  }

  /**
   * POST /edge/v1/sandboxes — fork a microVM from a template. When `template`
   * names a checkpoint id (ckpt_*) it forks from that checkpoint instead of a
   * stock template.
   */
  async createSandbox(opts: {
    template?: string;
    vmId?: string;
    vcpus?: number;
    memMib?: number;
  } = {}): Promise<EdgeSandbox> {
    const body: Json = { template: opts.template ?? 'coding-agent' };
    if (opts.vmId !== undefined) body['vm_id'] = opts.vmId;
    if (opts.vcpus !== undefined) body['vcpus'] = opts.vcpus;
    if (opts.memMib !== undefined) body['mem_mib'] = opts.memMib;
    const data = await this.request<Json>('POST', '/edge/v1/sandboxes', body);
    const daemon = asObject(data['daemon']);
    const vmId = asString(data['vm_id']) ?? asString(data['id']) ?? opts.vmId ?? '';
    if (vmId === '') {
      throw new Error('ChronoVM create-sandbox response contained neither vm_id nor id.');
    }
    return {
      vmId,
      template: opts.template ?? 'coding-agent',
      merkleRoot: asString(daemon['merkle_root']),
      forkMs: asNumber(data['tenant_daemon_boot_ms']),
    };
  }

  /** POST /edge/v1/sandboxes/<id>/exec — idempotent checkpointed exec. */
  async exec(vmId: string, opts: { cmd: string; idempotencyKey?: string } = { cmd: '' }): Promise<EdgeExecResult> {
    const body: Json = { cmd: opts.cmd, timeout_secs: this.timeoutSecs };
    if (opts.idempotencyKey !== undefined) body['idempotency_key'] = opts.idempotencyKey;
    const data = await this.request<Json>('POST', `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/exec`, body);
    const daemon = asObject(data['daemon']);
    const rawStdout = asString(daemon['stdout']) ?? '';
    const { clean, exitCode } = stripCmdDone(rawStdout);
    return {
      ok: data['ok'] === true,
      vmId: asString(data['vm_id']) ?? vmId,
      stdout: clean,
      exitCode,
      ckptId: asString(daemon['ckpt_id']) ?? asString(data['ckpt_id']),
    };
  }

  /**
   * POST /edge/v1/sandboxes/<id>/sleep — Merkle-checkpoint and park at $0/hr.
   * Returns the sleep checkpoint id usable as a fork template.
   */
  async sleep(vmId: string): Promise<EdgeCheckpoint> {
    const data = await this.request<Json>('POST', `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/sleep`, {});
    return {
      vmId: asString(data['vm_id']) ?? vmId,
      ckptId: asString(data['sleep_ckpt_id']) ?? asString(data['ckpt_id']) ?? '',
    };
  }

  /** POST /edge/v1/sandboxes/<id>/wake — restore from the Merkle sleep checkpoint. */
  async wake(vmId: string): Promise<{ vmId: string; status: string }> {
    const data = await this.request<Json>('POST', `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/wake`, {});
    return {
      vmId: asString(data['vm_id']) ?? vmId,
      status: asString(data['status']) ?? 'unknown',
    };
  }

  /**
   * DELETE /edge/v1/sandboxes/<id> — stop and destroy. Idempotent: a 404
   * ("already gone") is treated as success.
   */
  async deleteSandbox(vmId: string): Promise<boolean> {
    try {
      await this.request<Json>('DELETE', `/edge/v1/sandboxes/${encodeURIComponent(vmId)}`);
      return true;
    } catch (error) {
      if (error instanceof Error && /HTTP 404|not found/i.test(error.message)) {
        return true; // idempotent delete
      }
      throw error;
    }
  }
}

// ---------------------------------------------------------------------------
// Prop helpers
// ---------------------------------------------------------------------------

const baseText = (displayName: string, description: string, required: boolean) => ({
  displayName,
  description,
  required,
});

const chronovmProps = {
  vmId: (required: boolean) =>
    Property.ShortText({
      ...baseText(
        'Sandbox ID',
        'ChronoVM sandbox (microVM) id, e.g. the vm_id returned by Create Sandbox.',
        required,
      ),
    }),
  command: () =>
    Property.LongText({
      ...baseText(
        'Command',
        'Bash command executed inside the microVM. Output is returned after stripping the __CMD_DONE__ sentinel.',
        true,
      ),
    }),
  template: (required: boolean) =>
    Property.ShortText({
      ...baseText(
        'Template / Checkpoint ID',
        'Snapshot template to fork (e.g. "coding-agent", "dev-box") or a checkpoint id (ckpt_*) to fork from a checkpoint.',
        required,
      ),
    }),
  idempotencyKey: () =>
    Property.ShortText({
      ...baseText(
        'Idempotency Key',
        'Optional. Repeating the same key returns the cached exec result instead of re-running.',
        false,
      ),
    }),
} as const;

// ---------------------------------------------------------------------------
// Actions
// ---------------------------------------------------------------------------

function requireText(props: Record<string, unknown>, key: string, label: string): string {
  const value = props[key];
  if (typeof value !== 'string' || value.trim() === '') {
    throw new Error(`${label} is required.`);
  }
  return value.trim();
}

function clientFor(props: Record<string, unknown>): ChronoVMClient {
  const apiKey = props['__chronovm_api_key'];
  if (typeof apiKey !== 'string' || apiKey === '') {
    throw new Error('ChronoVM API key is missing. Reconnect the ChronoVM account.');
  }
  const baseUrl = typeof props['__chronovm_base_url'] === 'string' ? props['__chronovm_base_url'] : undefined;
  const fetchFn = typeof props['__chronovm_fetch'] === 'function'
    ? (props['__chronovm_fetch'] as typeof fetch)
    : undefined;
  return new ChronoVMClient({ apiKey, ...(baseUrl === undefined ? {} : { baseUrl }), ...(fetchFn === undefined ? {} : { fetchFn }) });
}

/**
 * run_code — create -> exec -> delete (delete always runs in finally).
 */
export const runCodeAction = createAction<{
  stdout: string;
  exitCode: number | null;
  vmId: string;
}>({
  name: 'run_code',
  displayName: 'Run Code (Ephemeral MicroVM)',
  description:
    'Fork a fresh ChronoVM microVM, execute bash code in it, and delete the VM in a finally block so nothing is left running.',
  props: {
    code: Property.LongText({
      ...baseText(
        'Code',
        'Bash code to run in an ephemeral bare-metal Zen 5 KVM microVM.',
        true,
      ),
    }),
    template: Property.ShortText({
      ...baseText('Template', 'Fork template (default "coding-agent").', false),
    }),
    timeoutSecs: Property.ShortText({
      ...baseText('Timeout (seconds)', 'RPC timeout, server clamps 1..600.', false),
    }),
  },
  run: async ({ props }) => {
    const chronovm = clientFor(props);
    const code = requireText(props, 'code', 'Code');
    const template = typeof props['template'] === 'string' && props['template'].trim() !== ''
      ? props['template'].trim()
      : undefined;
    const sandbox = await chronovm.createSandbox(
      template === undefined ? {} : { template },
    );
    try {
      const result = await chronovm.exec(sandbox.vmId, { cmd: code });
      return { stdout: result.stdout, exitCode: result.exitCode, vmId: result.vmId };
    } finally {
      await chronovm.deleteSandbox(sandbox.vmId);
    }
  },
});

/** create_sandbox — fork a persistent microVM from a template or checkpoint. */
export const createSandboxAction = createAction<EdgeSandbox & { forkMs: number | null }>({
  name: 'create_sandbox',
  displayName: 'Create Sandbox',
  description:
    'Fork a persistent ChronoVM microVM from a snapshot template or a checkpoint id (live Merkle CoW fork).',
  props: {
    template: chronovmProps.template(false),
    vmId: Property.ShortText({
      ...baseText('Sandbox ID', 'Optional client-chosen sandbox id (2..48 chars).', false),
    }),
    vcpus: Property.ShortText({
      ...baseText('vCPUs', 'Initial vCPU count (up to 32 burst).', false),
    }),
    memMib: Property.ShortText({
      ...baseText('Memory (MiB)', 'Initial memory in MiB.', false),
    }),
  },
  run: async ({ props }) => {
    const chronovm = clientFor(props);
    const template = typeof props['template'] === 'string' && props['template'].trim() !== ''
      ? props['template'].trim()
      : undefined;
    const numOr = (key: string): number | undefined => {
      const raw = props[key];
      if (typeof raw === 'number' && Number.isFinite(raw)) return raw;
      if (typeof raw === 'string' && raw.trim() !== '' && Number.isFinite(Number(raw))) {
        return Number(raw);
      }
      return undefined;
    };
    return await chronovm.createSandbox({
      ...(template === undefined ? {} : { template }),
      ...(typeof props['vmId'] === 'string' && props['vmId'].trim() !== '' ? { vmId: props['vmId'].trim() } : {}),
      ...(numOr('vcpus') === undefined ? {} : { vcpus: numOr('vcpus') }),
      ...(numOr('memMib') === undefined ? {} : { memMib: numOr('memMib') }),
    });
  },
});

/** exec_command — run bash in an existing sandbox; returns clean stdout. */
export const execCommandAction = createAction<EdgeExecResult>({
  name: 'exec_command',
  displayName: 'Exec Command',
  description:
    'Execute a bash command in an existing ChronoVM sandbox. Auto-resumes sleeping VMs; __CMD_DONE__ sentinel is stripped from stdout.',
  props: {
    vmId: chronovmProps.vmId(true),
    command: chronovmProps.command(),
    idempotencyKey: chronovmProps.idempotencyKey(),
  },
  run: async ({ props }) => {
    const chronovm = clientFor(props);
    const vmId = requireText(props, 'vmId', 'Sandbox ID');
    const cmd = requireText(props, 'command', 'Command');
    const idempotencyKey =
      typeof props['idempotencyKey'] === 'string' && props['idempotencyKey'].trim() !== ''
        ? props['idempotencyKey'].trim()
        : undefined;
    return await chronovm.exec(vmId, { cmd, ...(idempotencyKey === undefined ? {} : { idempotencyKey }) });
  },
});

/**
 * checkpoint_and_fork — sleep the sandbox to obtain a ckpt_id, then fork a new
 * sandbox from that checkpoint via POST /edge/v1/sandboxes with template=ckpt_id.
 */
export const checkpointAndForkAction = createAction<{
  parentVmId: string;
  ckptId: string;
  childVmId: string;
}>({
  name: 'checkpoint_and_fork',
  displayName: 'Checkpoint And Fork',
  description:
    'Merkle-checkpoint an existing sandbox (daemon.ckpt_id via sleep), then fork a brand-new microVM from that checkpoint id.',
  props: {
    vmId: chronovmProps.vmId(true),
    childVmId: Property.ShortText({
      ...baseText('Child Sandbox ID', 'Optional client-chosen id for the forked microVM.', false),
    }),
    deleteParent: Property.Dropdown({
      ...baseText('Delete Parent After Fork', 'Destroy the source sandbox once the fork succeeds.', false),
      options: {
        options: [
          { label: 'No', value: 'no' },
          { label: 'Yes', value: 'yes' },
        ],
      },
    }),
  },
  run: async ({ props }) => {
    const chronovm = clientFor(props);
    const vmId = requireText(props, 'vmId', 'Sandbox ID');
    const checkpoint = await chronovm.sleep(vmId);
    if (checkpoint.ckptId === '') {
      throw new Error('Sleep response did not include a checkpoint id (daemon ckpt_id).');
    }
    const child = await chronovm.createSandbox({
      template: checkpoint.ckptId, // fork from the checkpoint
      ...(typeof props['childVmId'] === 'string' && props['childVmId'].trim() !== ''
        ? { vmId: props['childVmId'].trim() }
        : {}),
    });
    if (props['deleteParent'] === 'yes') {
      await chronovm.deleteSandbox(vmId);
    }
    return { parentVmId: vmId, ckptId: checkpoint.ckptId, childVmId: child.vmId };
  },
});

/** manage_sandbox — sleep / wake / delete an existing sandbox. */
export const manageSandboxAction = createAction<{
  operation: string;
  vmId: string;
  detail: string;
}>({
  name: 'manage_sandbox',
  displayName: 'Manage Sandbox (Sleep / Wake / Delete)',
  description:
    'Park a sandbox at $0/hr (sleep), restore it from its Merkle checkpoint (~ms wake), or destroy it (idempotent delete).',
  props: {
    vmId: chronovmProps.vmId(true),
    operation: Property.Dropdown({
      ...baseText('Operation', 'What to do with the sandbox.', true),
      options: {
        options: [
          { label: 'Sleep ($0/hr)', value: 'sleep' },
          { label: 'Wake', value: 'wake' },
          { label: 'Delete', value: 'delete' },
        ],
      },
    }),
  },
  run: async ({ props }) => {
    const chronovm = clientFor(props);
    const vmId = requireText(props, 'vmId', 'Sandbox ID');
    const operation = requireText(props, 'operation', 'Operation');
    switch (operation) {
      case 'sleep': {
        const result = await chronovm.sleep(vmId);
        return { operation, vmId, detail: `Slept at $0/hr; sleep checkpoint: ${result.ckptId}` };
      }
      case 'wake': {
        const result = await chronovm.wake(vmId);
        return { operation, vmId, detail: `Woken; status: ${result.status}` };
      }
      case 'delete': {
        const deleted = await chronovm.deleteSandbox(vmId);
        return { operation, vmId, detail: deleted ? 'Deleted (idempotent).' : 'Delete reported no confirmation.' };
      }
      default:
        throw new Error(`Unsupported operation "${operation}". Expected sleep, wake, or delete.`);
    }
  },
});

// ---------------------------------------------------------------------------
// Auth + piece definition
// ---------------------------------------------------------------------------

export interface ChronoVMAuthValue extends PieceAuthValue {
  type: 'secret_text';
}

export const chronovmAuth = secretText<ChronoVMAuthValue>({
  displayName: 'API Key',
  description: `To get your ChronoVM API key:
1. Sign in to [ChronoVM Studio](https://chronovm.com/studio) with GitHub OAuth (free **$5.00** starter credit, no credit card).
2. Go to **Billing > API keys** and copy your \`cvm_...\` key (or mint a 24h agent trial key with \$0.25 credit).
3. Paste it here — it is sent only as an \`Authorization: Bearer\` header to the ChronoVM Edge API.`,
  required: true,
  validate: async ({ auth }) => {
    if (auth.trim() === '') {
      return { valid: false, error: 'The ChronoVM API key is empty.' };
    }
    return { valid: true };
  },
});

/**
 * The ChronoVM piece. When vendored into activepieces/activepieces, replace the
 * local `createPiece`/`createAction`/`Property` imports with:
 *
 *   import { createPiece, PieceCategory } from '@activepieces/pieces-framework';
 *   import { createAction, Property } from '@activepieces/pieces-framework';
 *
 * The object shapes below are structurally identical.
 */
export const chronovm = createPiece<ChronoVMAuthValue>({
  auth: chronovmAuth,
  displayName: 'ChronoVM',
  description:
    'Bare-metal AMD Zen 5 Linux 6.12 KVM microVMs: 12 ms cold TTI, 11 ms live Merkle CoW forks, $0/hr sleep with instant wake, and 32-vCPU bursts for parallel agent swarms.',
  logoUrl: 'https://chronovm.com/logo.svg',
  version: '0.1.0',
  actions: [runCodeAction, createSandboxAction, execCommandAction, checkpointAndForkAction, manageSandboxAction],
});

export { chronovmProps };