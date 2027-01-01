/**
 * Zero-dependency RooCode Roomote `@roomote/compute-providers` adapter backed by
 * ChronoVM bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.
 *
 * Matches `packages/compute-providers/src/types.ts`:
 *   - `createInstance`, `resumeInstance` (from Merkle CoW snapshot), `destroyInstance`
 *   - `enterStandby` (`$0/hr` `/sleep`) & status-aware `resumeFromStandby` (`/wake`)
 *   - `createSnapshot` (live Merkle CoW `/checkpoint`), `getInstanceStatus`, `runCommand`
 */

export type ComputeInstanceStatus =
  | "pending"
  | "running"
  | "stopping"
  | "stopped"
  | "failed"
  | "snapshotting"
  | "unknown";

export interface CreateInstanceInput {
  idempotencyKey?: string;
  ports?: number[];
  metadata?: Record<string, string>;
  tags?: Record<string, string>;
  signal?: AbortSignal;
}

export interface ResumeInstanceInput extends CreateInstanceInput {
  sourceSnapshotId: string;
}

export interface EnterStandbyInput {
  instanceId: string;
  commandId?: string;
  signal?: AbortSignal;
}

export interface EnterStandbyResult {
  resumeHandle: string;
}

export interface ResumeFromStandbyInput extends CreateInstanceInput {
  resumeHandle: string;
}

export interface CreatedInstance {
  instanceId: string;
  status?: ComputeInstanceStatus;
  sourceSnapshotId?: string;
  domains?: Record<string, string>;
}

export interface DestroyInstanceInput {
  instanceId: string;
  signal?: AbortSignal;
}

export interface DestroyInstanceResult {
  usageObservation?: {
    activeCpuDurationMs?: number;
  };
}

export interface RunCommandResult {
  exitCode: number;
  stdout: string;
  stderr: string;
}

export interface ChronoVMRoomoteOptions {
  apiKey?: string;
  baseUrl?: string;
  template?: string;
  vcpus?: number;
  memMib?: number;
  fetchImpl?: typeof fetch;
}

interface EdgePayload {
  ok?: boolean;
  vm_id?: string;
  sandbox_id?: string;
  id?: string;
  status?: string;
  checkpoint_id?: string;
  ckpt_id?: string;
  error?: string;
  daemon?: {
    checkpoint_id?: string;
    ckpt_id?: string;
    ckpt?: string;
    clean_stdout?: string;
    stdout?: string;
    stderr?: string;
    exit_code?: number;
  };
  clean_stdout?: string;
  stdout?: string;
  stderr?: string;
  exit_code?: number;
}

function readEnv(name: string): string | undefined {
  const g = globalThis as { process?: { env?: Record<string, string | undefined> } };
  const val = g.process?.env?.[name];
  return val && val.trim().length > 0 ? val.trim() : undefined;
}

function mapStatus(raw: string | undefined): ComputeInstanceStatus {
  switch ((raw ?? "").toLowerCase()) {
    case "running":
      return "running";
    case "sleeping":
    case "paused":
    case "suspended":
    case "stopped":
    case "destroyed":
      return "stopped";
    case "stopping":
      return "stopping";
    case "creating":
    case "pending":
      return "pending";
    case "error":
    case "failed":
      return "failed";
    default:
      return "unknown";
  }
}

function buildDomains(
  baseUrl: string,
  vmId: string,
  ports: number[] | undefined,
): Record<string, string> | undefined {
  if (!ports || ports.length === 0) return undefined;
  const host = baseUrl.replace(/^https?:\/\//, "");
  const out: Record<string, string> = {};
  for (const p of ports) {
    out[String(p)] = `${host}/edge/app/${p}-${vmId}`;
  }
  return out;
}

export class ChronoVMRoomoteAdapter {
  readonly provider = "chronovm" as const;
  private readonly apiKey: string;
  private readonly baseUrl: string;
  private readonly template: string;
  private readonly vcpus: number;
  private readonly memMib: number;
  private readonly fetchImpl: typeof fetch;

  constructor(options: ChronoVMRoomoteOptions = {}) {
    const key = options.apiKey ?? readEnv("CHRONOVM_API_KEY");
    if (!key) {
      throw new Error(
        "CHRONOVM_API_KEY is required (free $5 starter credit at https://chronovm.com/studio?tab=billing&mode=register)",
      );
    }
    this.apiKey = key;
    this.baseUrl = (options.baseUrl ?? readEnv("CHRONOVM_BASE_URL") ?? "https://chronovm.com").replace(/\/+$/, "");
    this.template = options.template ?? "base";
    this.vcpus = options.vcpus ?? 2;
    this.memMib = options.memMib ?? 2048;
    this.fetchImpl = options.fetchImpl ?? globalThis.fetch.bind(globalThis);
  }

  private async call(
    method: string,
    path: string,
    body?: unknown,
    signal?: AbortSignal,
  ): Promise<EdgePayload> {
    const headers: Record<string, string> = {
      Authorization: `Bearer ${this.apiKey}`,
      Accept: "application/json",
    };
    let encoded: string | undefined;
    if (body !== undefined) {
      headers["Content-Type"] = "application/json";
      encoded = JSON.stringify(body);
    }
    const resp = await this.fetchImpl(`${this.baseUrl}${path}`, {
      method,
      headers,
      body: encoded,
      signal,
    });
    const text = await resp.text();
    if (!resp.ok) {
      throw new Error(`ChronoVM HTTP ${resp.status} on ${method} ${path}: ${text}`);
    }
    if (!text.trim()) return { ok: true };
    return JSON.parse(text) as EdgePayload;
  }

  async createInstance(input: CreateInstanceInput = {}): Promise<CreatedInstance> {
    const res = await this.call(
      "POST",
      "/edge/v1/sandboxes",
      { template: this.template, vcpus: this.vcpus, mem_mib: this.memMib },
      input.signal,
    );
    const id = res.vm_id ?? res.sandbox_id ?? res.id;
    if (!id) throw new Error(`ChronoVM createInstance missing vm_id: ${JSON.stringify(res)}`);
    const domains = buildDomains(this.baseUrl, id, input.ports);
    return {
      instanceId: id,
      status: "running",
      ...(domains ? { domains } : {}),
    };
  }

  async createSnapshot(instanceId: string, name?: string, signal?: AbortSignal): Promise<string> {
    const res = await this.call(
      "POST",
      `/edge/v1/sandboxes/${encodeURIComponent(instanceId)}/checkpoint`,
      { name: name ?? `roomote-${Date.now()}` },
      signal,
    );
    const ckpt =
      res.checkpoint_id ??
      res.ckpt_id ??
      res.daemon?.checkpoint_id ??
      res.daemon?.ckpt_id ??
      res.daemon?.ckpt;
    if (!ckpt) throw new Error(`ChronoVM createSnapshot missing checkpoint id: ${JSON.stringify(res)}`);
    return ckpt;
  }

  async resumeInstance(input: ResumeInstanceInput): Promise<CreatedInstance> {
    const res = await this.call(
      "POST",
      "/edge/v1/sandboxes",
      { template: input.sourceSnapshotId, vcpus: this.vcpus, mem_mib: this.memMib },
      input.signal,
    );
    const id = res.vm_id ?? res.sandbox_id ?? res.id;
    if (!id) throw new Error(`ChronoVM resumeInstance missing vm_id: ${JSON.stringify(res)}`);
    const domains = buildDomains(this.baseUrl, id, input.ports);
    return {
      instanceId: id,
      status: "running",
      sourceSnapshotId: input.sourceSnapshotId,
      ...(domains ? { domains } : {}),
    };
  }

  async enterStandby(input: EnterStandbyInput): Promise<EnterStandbyResult> {
    await this.call(
      "POST",
      `/edge/v1/sandboxes/${encodeURIComponent(input.instanceId)}/sleep`,
      {},
      input.signal,
    );
    return { resumeHandle: input.instanceId };
  }

  async resumeFromStandby(input: ResumeFromStandbyInput): Promise<CreatedInstance> {
    const id = input.resumeHandle;
    const info = await this.call(
      "GET",
      `/edge/v1/sandboxes/${encodeURIComponent(id)}`,
      undefined,
      input.signal,
    );
    const st = (info.status ?? "").toLowerCase();
    // Only invoke /wake when sleeping/paused; calling /wake on an already-running VM returns 502.
    if (st === "sleeping" || st === "paused" || st === "suspended") {
      await this.call(
        "POST",
        `/edge/v1/sandboxes/${encodeURIComponent(id)}/wake`,
        {},
        input.signal,
      );
    }
    const domains = buildDomains(this.baseUrl, id, input.ports);
    return {
      instanceId: id,
      status: "running",
      ...(domains ? { domains } : {}),
    };
  }

  async getInstanceStatus(instanceId: string, signal?: AbortSignal): Promise<ComputeInstanceStatus> {
    const info = await this.call(
      "GET",
      `/edge/v1/sandboxes/${encodeURIComponent(instanceId)}`,
      undefined,
      signal,
    );
    return mapStatus(info.status);
  }

  async runCommand(
    instanceId: string,
    command: string,
    timeoutSecs = 120,
    signal?: AbortSignal,
  ): Promise<RunCommandResult> {
    const res = await this.call(
      "POST",
      `/edge/v1/sandboxes/${encodeURIComponent(instanceId)}/exec`,
      { command, timeout_secs: Math.max(1, Math.min(600, timeoutSecs)) },
      signal,
    );
    return {
      exitCode: res.daemon?.exit_code ?? res.exit_code ?? 0,
      stdout: res.daemon?.clean_stdout ?? res.clean_stdout ?? res.daemon?.stdout ?? res.stdout ?? "",
      stderr: res.daemon?.stderr ?? res.stderr ?? "",
    };
  }

  async destroyInstance(input: DestroyInstanceInput): Promise<DestroyInstanceResult> {
    await this.call(
      "DELETE",
      `/edge/v1/sandboxes/${encodeURIComponent(input.instanceId)}`,
      undefined,
      input.signal,
    );
    return {};
  }
}
