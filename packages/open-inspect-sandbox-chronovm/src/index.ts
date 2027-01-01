/**
 * Zero-dependency Open-Inspect `SandboxProvider` implementation backed by
 * ChronoVM bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.
 *
 * Matches `packages/control-plane/src/sandbox/provider.ts`:
 *   - `createSandbox`: starts a warm Linux 6.12 KVM microVM (~12 ms TTI)
 *   - `takeSnapshot`: live non-disruptive Merkle CoW checkpoint (`snapshotRequiresShutdown: false`)
 *   - `restoreFromSnapshot`: forks a new microVM from a Merkle checkpoint
 *   - `stopSandbox`: `intent: "preserve"` -> `$0/hr` `/sleep`; `intent: "destroy"` -> `DELETE`
 *   - `resumeSandbox`: status-aware `GET` + `/wake` (returns `shouldSpawnFresh: true` if destroyed)
 *   - Circuit-breaker `SandboxProviderError` classification (`transient` vs `permanent`)
 */

export const DEFAULT_SANDBOX_TIMEOUT_SECONDS = 7200;

export interface SandboxProviderCapabilities {
  supportsSandboxTimeout: boolean;
  supportsSnapshots: boolean;
  supportsRestore: boolean;
  supportsPersistentResume?: boolean;
  supportsExplicitStop?: boolean;
  snapshotRequiresShutdown?: boolean;
}

export type SandboxLifetime =
  | {
      kind: "finite";
      expiresAtMs: number;
      observedAtMs: number;
      source: "provider" | "conservative_start_bound";
    }
  | { kind: "none"; observedAtMs: number }
  | { kind: "unknown"; observedAtMs: number; reason: string };

export interface SandboxSettings {
  tunnelPorts?: number[];
}

export interface CreateSandboxConfig {
  sessionId: string;
  sandboxId: string;
  repoOwner?: string | null;
  repoName?: string | null;
  controlPlaneUrl?: string;
  sandboxAuthToken?: string;
  harness?: string;
  provider?: string;
  model?: string;
  userEnvVars?: Record<string, string>;
  prebuiltImageId?: string | null;
  timeoutSeconds?: number;
  branch?: string | null;
  codeServerEnabled?: boolean;
  vncEnabled?: boolean;
  sandboxSettings?: SandboxSettings;
}

export interface CreateSandboxResult {
  sandboxId: string;
  providerObjectId?: string;
  createdAt: number;
  lifetime: SandboxLifetime;
  codeServerUrl?: string;
  ttydUrl?: string;
  tunnelUrls?: Record<string, string>;
}

export interface RestoreConfig {
  snapshotImageId: string;
  sessionId: string;
  sandboxId: string;
  sandboxAuthToken?: string;
  controlPlaneUrl?: string;
  repoOwner?: string | null;
  repoName?: string | null;
  harness?: string;
  provider?: string;
  model?: string;
  userEnvVars?: Record<string, string>;
  timeoutSeconds?: number;
  branch?: string | null;
  codeServerEnabled?: boolean;
  vncEnabled?: boolean;
  sandboxSettings?: SandboxSettings;
}

export type RestoreResult =
  | {
      success: true;
      sandboxId?: string;
      providerObjectId?: string;
      lifetime: SandboxLifetime;
      codeServerUrl?: string;
      tunnelUrls?: Record<string, string>;
    }
  | {
      success: false;
      error?: string;
      lifetime?: never;
    };

export interface SnapshotConfig {
  providerObjectId: string;
  sessionId: string;
  reason: string;
  signal?: AbortSignal;
  deadlineAtMs?: number;
}

export interface SnapshotResult {
  success: boolean;
  imageId?: string;
  error?: string;
  sourceStopped?: boolean;
  sourceObjectId?: string;
}

export interface ResumeConfig {
  providerObjectId: string;
  sessionId: string;
  sandboxId: string;
  timeoutSeconds?: number;
  codeServerEnabled?: boolean;
  vncEnabled?: boolean;
  sandboxSettings?: SandboxSettings;
}

export type ResumeResult =
  | {
      success: true;
      providerObjectId?: string;
      lifetime: SandboxLifetime;
      codeServerUrl?: string;
      tunnelUrls?: Record<string, string>;
    }
  | {
      success: false;
      error?: string;
      shouldSpawnFresh?: boolean;
      lifetime?: never;
    };

export interface StopConfig {
  providerObjectId: string;
  sessionId: string;
  reason: string;
  intent: "preserve" | "destroy";
  signal?: AbortSignal;
  deadlineAtMs?: number;
}

export interface StopResult {
  success: boolean;
  error?: string;
}

export type SandboxErrorType = "transient" | "permanent";

export class SandboxProviderError extends Error {
  constructor(
    message: string,
    public readonly errorType: SandboxErrorType,
    public readonly cause?: Error,
  ) {
    super(message);
    this.name = "SandboxProviderError";
  }

  static isTransientStatus(status: number): boolean {
    return status === 429 || status === 502 || status === 503 || status === 504;
  }

  static fromHttpStatus(message: string, status: number): SandboxProviderError {
    return new SandboxProviderError(
      message,
      SandboxProviderError.isTransientStatus(status) ? "transient" : "permanent",
    );
  }
}

export interface SandboxProvider {
  readonly name: string;
  readonly capabilities: SandboxProviderCapabilities;
  createSandbox(config: CreateSandboxConfig): Promise<CreateSandboxResult>;
  restoreFromSnapshot(config: RestoreConfig): Promise<RestoreResult>;
  resumeSandbox(config: ResumeConfig): Promise<ResumeResult>;
  takeSnapshot(config: SnapshotConfig): Promise<SnapshotResult>;
  stopSandbox(config: StopConfig): Promise<StopResult>;
}

export interface ChronoVMOpenInspectOptions {
  apiKey?: string;
  baseUrl?: string;
  defaultTemplate?: string;
  vcpus?: number;
  memMib?: number;
  fetchImpl?: typeof fetch;
}

interface EdgeResponse {
  ok?: boolean;
  vm_id?: string;
  sandbox_id?: string;
  id?: string;
  status?: string;
  checkpoint_id?: string;
  ckpt_id?: string;
  name?: string;
  error?: string;
  daemon?: {
    vm_id?: string;
    checkpoint_id?: string;
    ckpt_id?: string;
    ckpt?: string;
    clean_stdout?: string;
    exit_code?: number;
  };
}

function readEnv(name: string): string | undefined {
  const g = globalThis as { process?: { env?: Record<string, string | undefined> } };
  const val = g.process?.env?.[name];
  return val && val.trim().length > 0 ? val.trim() : undefined;
}

function buildLifetime(timeoutSeconds: number | undefined, nowMs: number): SandboxLifetime {
  const secs = Math.max(60, Math.min(86400, timeoutSeconds ?? DEFAULT_SANDBOX_TIMEOUT_SECONDS));
  return {
    kind: "finite",
    expiresAtMs: nowMs + secs * 1000,
    observedAtMs: nowMs,
    source: "provider",
  };
}

function combineSignal(deadlineAtMs: number | undefined, signal?: AbortSignal): AbortSignal | undefined {
  if (deadlineAtMs === undefined) return signal;
  const remaining = deadlineAtMs - Date.now();
  const timeoutSig =
    remaining <= 0
      ? AbortSignal.abort(new Error("Provider operation deadline exceeded"))
      : AbortSignal.timeout(remaining);
  return signal ? AbortSignal.any([signal, timeoutSig]) : timeoutSig;
}

function buildTunnelUrls(
  baseUrl: string,
  vmId: string,
  ports: number[] | undefined,
): Record<string, string> | undefined {
  if (!ports || ports.length === 0) return undefined;
  const out: Record<string, string> = {};
  for (const p of ports) {
    out[String(p)] = `${baseUrl}/edge/app/${p}-${vmId}/`;
  }
  return out;
}

export class ChronoVMSandboxProvider implements SandboxProvider {
  readonly name = "chronovm";
  readonly capabilities: SandboxProviderCapabilities = {
    supportsSandboxTimeout: true,
    supportsSnapshots: true,
    supportsRestore: true,
    supportsPersistentResume: true,
    supportsExplicitStop: true,
    snapshotRequiresShutdown: false,
  };

  private readonly apiKey: string;
  private readonly baseUrl: string;
  private readonly defaultTemplate: string;
  private readonly vcpus: number;
  private readonly memMib: number;
  private readonly fetchImpl: typeof fetch;

  constructor(options: ChronoVMOpenInspectOptions = {}) {
    const key = options.apiKey ?? readEnv("CHRONOVM_API_KEY");
    if (!key) {
      throw new SandboxProviderError(
        "CHRONOVM_API_KEY is required (free $5 starter credit at https://chronovm.com/studio?tab=billing&mode=register)",
        "permanent",
      );
    }
    this.apiKey = key;
    this.baseUrl = (options.baseUrl ?? readEnv("CHRONOVM_BASE_URL") ?? "https://chronovm.com").replace(/\/+$/, "");
    this.defaultTemplate = options.defaultTemplate ?? "base";
    this.vcpus = options.vcpus ?? 2;
    this.memMib = options.memMib ?? 2048;
    this.fetchImpl = options.fetchImpl ?? globalThis.fetch.bind(globalThis);
  }

  private async call(
    method: string,
    path: string,
    body?: unknown,
    signal?: AbortSignal,
  ): Promise<{ status: number; data: EdgeResponse; raw: string }> {
    const headers: Record<string, string> = {
      Authorization: `Bearer ${this.apiKey}`,
      Accept: "application/json",
    };
    let encoded: string | undefined;
    if (body !== undefined) {
      headers["Content-Type"] = "application/json";
      encoded = JSON.stringify(body);
    }
    let resp: Response;
    try {
      resp = await this.fetchImpl(`${this.baseUrl}${path}`, {
        method,
        headers,
        body: encoded,
        signal,
      });
    } catch (err) {
      throw new SandboxProviderError(
        `ChronoVM network error on ${method} ${path}: ${err instanceof Error ? err.message : String(err)}`,
        "transient",
        err instanceof Error ? err : undefined,
      );
    }
    const raw = await resp.text();
    let data: EdgeResponse = {};
    try {
      if (raw.trim()) data = JSON.parse(raw) as EdgeResponse;
    } catch {
      data = { error: raw };
    }
    return { status: resp.status, data, raw };
  }

  async createSandbox(config: CreateSandboxConfig): Promise<CreateSandboxResult> {
    const nowMs = Date.now();
    const timeoutSeconds = config.timeoutSeconds ?? DEFAULT_SANDBOX_TIMEOUT_SECONDS;
    const payload: Record<string, unknown> = {
      template: config.prebuiltImageId?.trim() || this.defaultTemplate,
      vcpus: this.vcpus,
      mem_mib: this.memMib,
      auto_sleep_secs: Math.max(60, Math.min(86400, timeoutSeconds)),
    };
    if (config.userEnvVars && Object.keys(config.userEnvVars).length > 0) {
      payload.env = config.userEnvVars;
    }
    const { status, data, raw } = await this.call("POST", "/edge/v1/sandboxes", payload);
    if (status < 200 || status >= 300) {
      throw SandboxProviderError.fromHttpStatus(
        `ChronoVM createSandbox failed (${status}): ${data.error ?? raw}`,
        status,
      );
    }
    const vmId = data.vm_id ?? data.sandbox_id ?? data.id;
    if (!vmId) {
      throw new SandboxProviderError(`ChronoVM createSandbox missing vm_id: ${raw}`, "permanent");
    }
    const tunnelUrls = buildTunnelUrls(this.baseUrl, vmId, config.sandboxSettings?.tunnelPorts);
    return {
      sandboxId: config.sandboxId,
      providerObjectId: vmId,
      createdAt: nowMs,
      lifetime: buildLifetime(timeoutSeconds, nowMs),
      ...(config.codeServerEnabled ? { codeServerUrl: `${this.baseUrl}/edge/app/8080-${vmId}/` } : {}),
      ...(tunnelUrls ? { tunnelUrls } : {}),
    };
  }

  async takeSnapshot(config: SnapshotConfig): Promise<SnapshotResult> {
    const sig = combineSignal(config.deadlineAtMs, config.signal);
    const ckptName = `oi-${config.sessionId}-${Date.now()}`.replace(/[^a-zA-Z0-9._-]/g, "-").slice(0, 64);
    const { status, data, raw } = await this.call(
      "POST",
      `/edge/v1/sandboxes/${encodeURIComponent(config.providerObjectId)}/checkpoint`,
      { name: ckptName, reason: config.reason },
      sig,
    );
    if (status < 200 || status >= 300) {
      return {
        success: false,
        error: `ChronoVM takeSnapshot failed (${status}): ${data.error ?? raw}`,
      };
    }
    const imageId =
      data.checkpoint_id ??
      data.ckpt_id ??
      data.daemon?.checkpoint_id ??
      data.daemon?.ckpt_id ??
      data.daemon?.ckpt ??
      data.name ??
      ckptName;
    return {
      success: true,
      imageId,
      sourceStopped: false,
      sourceObjectId: config.providerObjectId,
    };
  }

  async restoreFromSnapshot(config: RestoreConfig): Promise<RestoreResult> {
    const nowMs = Date.now();
    const timeoutSeconds = config.timeoutSeconds ?? DEFAULT_SANDBOX_TIMEOUT_SECONDS;
    const { status, data, raw } = await this.call("POST", "/edge/v1/sandboxes", {
      template: config.snapshotImageId,
      vcpus: this.vcpus,
      mem_mib: this.memMib,
      auto_sleep_secs: Math.max(60, Math.min(86400, timeoutSeconds)),
    });
    if (status < 200 || status >= 300) {
      return {
        success: false,
        error: `ChronoVM restoreFromSnapshot failed (${status}): ${data.error ?? raw}`,
      };
    }
    const vmId = data.vm_id ?? data.sandbox_id ?? data.id;
    if (!vmId) {
      return { success: false, error: `ChronoVM restoreFromSnapshot missing vm_id: ${raw}` };
    }
    const tunnelUrls = buildTunnelUrls(this.baseUrl, vmId, config.sandboxSettings?.tunnelPorts);
    return {
      success: true,
      sandboxId: config.sandboxId,
      providerObjectId: vmId,
      lifetime: buildLifetime(timeoutSeconds, nowMs),
      ...(config.codeServerEnabled ? { codeServerUrl: `${this.baseUrl}/edge/app/8080-${vmId}/` } : {}),
      ...(tunnelUrls ? { tunnelUrls } : {}),
    };
  }

  async resumeSandbox(config: ResumeConfig): Promise<ResumeResult> {
    const nowMs = Date.now();
    const id = encodeURIComponent(config.providerObjectId);
    const info = await this.call("GET", `/edge/v1/sandboxes/${id}`);
    if (info.status === 404) {
      return { success: false, shouldSpawnFresh: true, error: "Sandbox not found" };
    }
    if (info.status < 200 || info.status >= 300) {
      throw SandboxProviderError.fromHttpStatus(
        `ChronoVM resumeSandbox status lookup failed (${info.status}): ${info.data.error ?? info.raw}`,
        info.status,
      );
    }
    const st = (info.data.status ?? "").toLowerCase();
    if (st === "stopped" || st === "destroyed" || st === "deleted") {
      return { success: false, shouldSpawnFresh: true, error: `Sandbox is ${st}` };
    }
    // Only call /wake when actually sleeping/paused; calling /wake on a running VM returns 502.
    if (st === "sleeping" || st === "paused" || st === "suspended") {
      const wake = await this.call("POST", `/edge/v1/sandboxes/${id}/wake`, {});
      if (wake.status < 200 || wake.status >= 300) {
        return {
          success: false,
          shouldSpawnFresh: wake.status === 404 || wake.status === 502,
          error: `ChronoVM wake failed (${wake.status}): ${wake.data.error ?? wake.raw}`,
        };
      }
    }
    const tunnelUrls = buildTunnelUrls(
      this.baseUrl,
      config.providerObjectId,
      config.sandboxSettings?.tunnelPorts,
    );
    return {
      success: true,
      providerObjectId: config.providerObjectId,
      lifetime: buildLifetime(config.timeoutSeconds, nowMs),
      ...(config.codeServerEnabled
        ? { codeServerUrl: `${this.baseUrl}/edge/app/8080-${config.providerObjectId}/` }
        : {}),
      ...(tunnelUrls ? { tunnelUrls } : {}),
    };
  }

  async stopSandbox(config: StopConfig): Promise<StopResult> {
    const sig = combineSignal(config.deadlineAtMs, config.signal);
    const id = encodeURIComponent(config.providerObjectId);
    if (config.intent === "preserve") {
      const res = await this.call("POST", `/edge/v1/sandboxes/${id}/sleep`, {}, sig);
      if (res.status < 200 || res.status >= 300) {
        return { success: false, error: `ChronoVM sleep failed (${res.status}): ${res.data.error ?? res.raw}` };
      }
      return { success: true };
    }
    const res = await this.call("DELETE", `/edge/v1/sandboxes/${id}`, undefined, sig);
    if (res.status === 404 || (res.status >= 200 && res.status < 300)) {
      return { success: true };
    }
    return { success: false, error: `ChronoVM delete failed (${res.status}): ${res.data.error ?? res.raw}` };
  }
}
