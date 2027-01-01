/**
 * Zero-dependency `HostedBackend` implementation for `future-agi/omega`
 * (`packages/sandbox-hosted-provider/src/backend.ts`) backed by ChronoVM
 * bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.
 *
 * Implements the full required surface (`create`, `run`, `writeFile`, `readFile`,
 * `remove`) plus optional stateful hooks (`getInfo`, `pause`, `hibernate`,
 * `resume`, `snapshot`, `restoreSnapshot`, `fork`) using standard Web `fetch`.
 */

export interface HostedRunRequest {
  readonly script: string;
  readonly env: Readonly<Record<string, string>>;
  readonly timeoutSec: number;
  readonly signal?: AbortSignal;
}

export interface HostedRunResult {
  readonly exitCode: number;
  readonly output: string;
  readonly serviceTimedOut?: boolean;
}

export interface HostedSandboxInfo {
  readonly id: string;
  readonly service: string;
  readonly state: string;
  readonly name?: string;
  readonly template?: string;
  readonly startedAt?: string;
  readonly isolationStatement?: string;
  readonly metadata?: Readonly<Record<string, string>>;
}

export interface HostedSnapshotInfo {
  readonly id: string;
  readonly sandboxId: string;
  readonly name?: string;
  readonly createdAt?: string;
  readonly sizeBytes?: number;
}

export interface HostedBackend {
  readonly service: string;
  readonly networkBlocked: boolean;
  create(): Promise<string>;
  run(sandboxId: string, request: HostedRunRequest): Promise<HostedRunResult>;
  writeFile(sandboxId: string, path: string, bytes: Uint8Array): Promise<void>;
  readFile(sandboxId: string, path: string): Promise<Uint8Array>;
  remove(sandboxId: string): Promise<void>;
  getInfo?(sandboxId: string): Promise<HostedSandboxInfo>;
  pause?(sandboxId: string): Promise<void>;
  hibernate?(sandboxId: string): Promise<void>;
  resume?(sandboxId: string): Promise<void>;
  snapshot?(sandboxId: string, options?: { readonly name?: string }): Promise<HostedSnapshotInfo>;
  restoreSnapshot?(sandboxId: string, snapshotId: string): Promise<string>;
  fork?(
    sandboxId: string,
    options?: { readonly snapshotId?: string; readonly name?: string; readonly count?: number },
  ): Promise<readonly string[]>;
}

export interface ChronoVMOmegaOptions {
  /** ChronoVM API key (`cvm_...`). Defaults to `CHRONOVM_API_KEY`. */
  readonly apiKey?: string;
  /** ChronoVM Edge base URL. Defaults to `https://chronovm.com`. */
  readonly baseUrl?: string;
  /** Template (`base`, `coding-agent`, `desktop-agent`, `smp-4vcpu`, `debian-glibc`). */
  readonly template?: string;
  /** vCPUs (1..32). Defaults to 1. */
  readonly vcpus?: number;
  /** Memory in MiB (256..65536). Defaults to 2048. */
  readonly memoryMb?: number;
  /** Optional OCI image ref (e.g. `python:3.12-slim`). */
  readonly ociImage?: string;
  /** Default HTTP timeout in ms. Defaults to 30000. */
  readonly timeoutMs?: number;
  /** Optional custom `fetch` implementation for tests/edge runtimes. */
  readonly fetchImpl?: typeof fetch;
}

export class ChronoVMOmegaError extends Error {
  public readonly status: number;

  constructor(message: string, status: number) {
    super(message);
    this.name = "ChronoVMOmegaError";
    this.status = status;
  }
}

function readEnv(name: string): string | undefined {
  const proc = (globalThis as { process?: { env?: Record<string, string | undefined> } }).process;
  return proc?.env?.[name];
}

function encodeBase64(bytes: Uint8Array): string {
  let bin = "";
  for (let i = 0; i < bytes.length; i++) {
    bin += String.fromCharCode(bytes[i]);
  }
  return btoa(bin);
}

function decodeBase64(b64: string): Uint8Array {
  const cleaned = b64.replace(/\s+/g, "");
  const bin = atob(cleaned);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) {
    out[i] = bin.charCodeAt(i);
  }
  return out;
}

function shellQuote(s: string): string {
  return `'${s.replace(/'/g, "'\\''")}'`;
}

function buildEnvScript(script: string, env: Readonly<Record<string, string>>): string {
  const exports: string[] = [];
  for (const [k, v] of Object.entries(env)) {
    if (/^[A-Za-z_][A-Za-z0-9_]*$/.test(k)) {
      exports.push(`export ${k}=${shellQuote(v)}`);
    }
  }
  const b64Script = encodeBase64(new TextEncoder().encode(script));
  const prefix = exports.length > 0 ? `${exports.join("; ")}; ` : "";
  return `${prefix}printf '%s' ${shellQuote(b64Script)} | base64 -d | sh`;
}

export function createChronoVMBackend(options: ChronoVMOmegaOptions = {}): HostedBackend {
  const apiKey = options.apiKey ?? readEnv("CHRONOVM_API_KEY") ?? "";
  const baseUrl = (options.baseUrl ?? readEnv("CHRONOVM_BASE_URL") ?? "https://chronovm.com").replace(/\/+$/, "");
  const template = options.template ?? "base";
  const vcpus = options.vcpus ?? 1;
  const memoryMb = options.memoryMb ?? 2048;
  const defaultTimeoutMs = options.timeoutMs ?? 30_000;
  const fetchFn = options.fetchImpl ?? globalThis.fetch;

  async function apiRequest(
    method: string,
    path: string,
    body?: Record<string, unknown>,
    timeoutMs: number = defaultTimeoutMs,
    externalSignal?: AbortSignal,
    allow404 = false,
  ): Promise<Record<string, unknown>> {
    if (!apiKey) {
      throw new ChronoVMOmegaError(
        "CHRONOVM_API_KEY is required (free $5 starter key at https://chronovm.com/studio?tab=billing&mode=register)",
        401,
      );
    }
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), timeoutMs);
    const onAbort = () => controller.abort();
    if (externalSignal) {
      if (externalSignal.aborted) controller.abort();
      else externalSignal.addEventListener("abort", onAbort, { once: true });
    }
    try {
      const headers: Record<string, string> = {
        Authorization: `Bearer ${apiKey}`,
        Accept: "application/json",
      };
      const init: RequestInit = { method, headers, signal: controller.signal };
      if (body !== undefined) {
        headers["Content-Type"] = "application/json";
        init.body = JSON.stringify(body);
      }
      const res = await fetchFn(`${baseUrl}${path}`, init);
      if (allow404 && res.status === 404) {
        return { ok: true, alreadyGone: true };
      }
      const text = await res.text();
      if (!res.ok) {
        // Never include request bodies or env secrets in error messages
        throw new ChronoVMOmegaError(`ChronoVM ${method} ${path} failed (${res.status})`, res.status);
      }
      if (!text.trim()) return { ok: true };
      return JSON.parse(text) as Record<string, unknown>;
    } finally {
      clearTimeout(timer);
      if (externalSignal) externalSignal.removeEventListener("abort", onAbort);
    }
  }

  async function createFromTemplate(tmpl: string): Promise<string> {
    const payload: Record<string, unknown> = {
      template: tmpl,
      vcpus,
      memory_mb: memoryMb,
    };
    if (options.ociImage && tmpl === template) {
      payload.oci_image = options.ociImage;
    }
    const raw = await apiRequest("POST", "/edge/v1/sandboxes", payload);
    const daemon = (raw.daemon ?? {}) as Record<string, unknown>;
    const id = String(raw.vm_id ?? raw.id ?? daemon.vm_id ?? "");
    if (!id) throw new ChronoVMOmegaError("ChronoVM create returned empty vm_id", 502);
    return id;
  }

  const backend: HostedBackend = {
    service: "chronovm",
    networkBlocked: false,

    async create(): Promise<string> {
      return createFromTemplate(template);
    },

    async run(sandboxId: string, request: HostedRunRequest): Promise<HostedRunResult> {
      const cmd = buildEnvScript(request.script, request.env ?? {});
      const timeoutSec = Math.max(1, Math.min(600, Math.ceil(request.timeoutSec || 30)));
      const raw = await apiRequest(
        "POST",
        `/edge/v1/sandboxes/${encodeURIComponent(sandboxId)}/exec`,
        { cmd, timeout_secs: timeoutSec },
        Math.max(defaultTimeoutMs, (timeoutSec + 5) * 1000),
        request.signal,
      );
      const daemon = (raw.daemon ?? {}) as Record<string, unknown>;
      const exitCode = Number(daemon.exit_code ?? raw.exit_code ?? 0);
      const stdout = String(daemon.clean_stdout ?? daemon.stdout ?? raw.stdout ?? "");
      const stderr = String(daemon.stderr ?? raw.stderr ?? "");
      const output = stderr ? `${stdout}${stderr}` : stdout;
      const serviceTimedOut = Boolean(daemon.timed_out ?? daemon.interrupted ?? false);
      return { exitCode, output, serviceTimedOut };
    },

    async writeFile(sandboxId: string, path: string, bytes: Uint8Array): Promise<void> {
      const b64 = encodeBase64(bytes);
      const qPath = shellQuote(path);
      const res = await backend.run(sandboxId, {
        script: `mkdir -p "$(dirname ${qPath})" && printf '%s' ${shellQuote(b64)} | base64 -d > ${qPath}`,
        env: {},
        timeoutSec: 30,
      });
      if (res.exitCode !== 0) {
        throw new ChronoVMOmegaError(`writeFile(${path}) exited with ${res.exitCode}`, 500);
      }
    },

    async readFile(sandboxId: string, path: string): Promise<Uint8Array> {
      const qPath = shellQuote(path);
      const res = await backend.run(sandboxId, {
        script: `base64 -w 0 ${qPath} 2>/dev/null || base64 ${qPath} | tr -d '\\n'`,
        env: {},
        timeoutSec: 30,
      });
      if (res.exitCode !== 0) {
        throw new ChronoVMOmegaError(`readFile(${path}) exited with ${res.exitCode}`, 404);
      }
      return decodeBase64(res.output);
    },

    async remove(sandboxId: string): Promise<void> {
      await apiRequest(
        "DELETE",
        `/edge/v1/sandboxes/${encodeURIComponent(sandboxId)}`,
        undefined,
        defaultTimeoutMs,
        undefined,
        true,
      );
    },

    async getInfo(sandboxId: string): Promise<HostedSandboxInfo> {
      return {
        id: sandboxId,
        service: "chronovm",
        state: "running",
        template,
        isolationStatement: "Hardware Linux 6.12 KVM microVM on bare-metal AMD Zen 5 + Seccomp:2",
      };
    },

    async pause(sandboxId: string): Promise<void> {
      await apiRequest("POST", `/edge/v1/sandboxes/${encodeURIComponent(sandboxId)}/sleep`, {});
    },

    async hibernate(sandboxId: string): Promise<void> {
      await apiRequest("POST", `/edge/v1/sandboxes/${encodeURIComponent(sandboxId)}/sleep`, {});
    },

    async resume(sandboxId: string): Promise<void> {
      await apiRequest("POST", `/edge/v1/sandboxes/${encodeURIComponent(sandboxId)}/wake`, {});
    },

    async snapshot(sandboxId: string, opts?: { readonly name?: string }): Promise<HostedSnapshotInfo> {
      const raw = await apiRequest("POST", `/edge/v1/sandboxes/${encodeURIComponent(sandboxId)}/checkpoint`, {});
      const daemon = (raw.daemon ?? {}) as Record<string, unknown>;
      const id = String(daemon.ckpt_id ?? raw.checkpoint_id ?? raw.ckpt_id ?? "");
      if (!id) throw new ChronoVMOmegaError("ChronoVM checkpoint returned empty ckpt_id", 502);
      return {
        id,
        sandboxId,
        name: opts?.name,
        createdAt: new Date().toISOString(),
      };
    },

    async restoreSnapshot(_sandboxId: string, snapshotId: string): Promise<string> {
      return createFromTemplate(snapshotId);
    },

    async fork(
      sandboxId: string,
      opts?: { readonly snapshotId?: string; readonly name?: string; readonly count?: number },
    ): Promise<readonly string[]> {
      const ckptId = opts?.snapshotId ?? (await backend.snapshot!(sandboxId, { name: opts?.name })).id;
      const count = Math.max(1, Math.min(32, opts?.count ?? 1));
      const ids: string[] = [];
      for (let i = 0; i < count; i++) {
        ids.push(await createFromTemplate(ckptId));
      }
      return ids;
    },
  };

  return backend;
}
