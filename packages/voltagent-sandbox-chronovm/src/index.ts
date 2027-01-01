/**
 * Zero-dependency VoltAgent `WorkspaceSandbox` provider powered by ChronoVM bare-metal
 * AMD Zen 5 Linux 6.12 KVM microVMs.
 *
 * Matches `@voltagent/core`'s `WorkspaceSandbox` contract (`@voltagent/sandbox-daytona` /
 * `@voltagent/sandbox-e2b` parity) plus Merkle CoW `checkpoint()` / `fork()` and `$0/hr`
 * `sleep()` / `wake()`.
 */

export interface WorkspaceSandboxExecuteOptions {
  command: string;
  args?: string[];
  cwd?: string;
  env?: Record<string, string | undefined>;
  timeoutMs?: number;
  maxOutputBytes?: number;
  signal?: AbortSignal;
}

export interface WorkspaceSandboxResult {
  stdout: string;
  stderr: string;
  exitCode: number | null;
  durationMs: number;
  timedOut: boolean;
  aborted: boolean;
  stdoutTruncated: boolean;
  stderrTruncated: boolean;
}

export interface WorkspaceSandbox {
  name: string;
  execute(options: WorkspaceSandboxExecuteOptions): Promise<WorkspaceSandboxResult>;
  destroy?(): Promise<void>;
}

export interface ChronoVMSandboxOptions {
  apiKey?: string;
  apiUrl?: string;
  image?: string;
  template?: string;
  vcpus?: number;
  memoryMb?: number;
  sandboxId?: string;
  env?: Record<string, string>;
  cwd?: string;
  defaultTimeoutMs?: number;
  maxOutputBytes?: number;
}

export class ChronoVMVoltAgentError extends Error {
  readonly status: number;
  constructor(status: number, message: string) {
    super(message);
    this.name = "ChronoVMVoltAgentError";
    this.status = status;
  }
}

const DEFAULT_TIMEOUT_MS = 60_000;
const DEFAULT_MAX_OUTPUT_BYTES = 5 * 1024 * 1024;
const SAFE_SHELL_ARG = /^[A-Za-z0-9_./:@+=-]+$/;
const utf8Encoder = new TextEncoder();
const utf8Decoder = new TextDecoder();

function escapeShellArg(value: string): string {
  if (value.length === 0) {
    return "''";
  }
  if (SAFE_SHELL_ARG.test(value)) {
    return value;
  }
  return `'${value.replace(/'/g, "'\\''")}'`;
}

function buildCommandLine(command: string, args?: string[]): string {
  if (!args || args.length === 0) {
    return command;
  }
  return [command, ...args].map(escapeShellArg).join(" ");
}

function normalizeEnv(env?: Record<string, string | undefined>): Record<string, string> {
  const result: Record<string, string> = {};
  if (!env) {
    return result;
  }
  for (const [k, v] of Object.entries(env)) {
    if (v !== undefined && v !== null) {
      result[k] = String(v);
    }
  }
  return result;
}

function truncateUtf8(value: string, maxBytes: number): { content: string; truncated: boolean } {
  if (!value) {
    return { content: "", truncated: false };
  }
  if (maxBytes <= 0) {
    return { content: "", truncated: true };
  }
  const encoded = utf8Encoder.encode(value);
  if (encoded.byteLength <= maxBytes) {
    return { content: value, truncated: false };
  }
  return {
    content: utf8Decoder.decode(encoded.subarray(0, maxBytes)),
    truncated: true,
  };
}

function resolveApiKey(explicit?: string): string {
  const procEnv = (globalThis as { process?: { env?: Record<string, string | undefined> } })
    .process?.env;
  const key = (explicit ?? procEnv?.CHRONOVM_API_KEY ?? "").trim();
  if (!key) {
    throw new ChronoVMVoltAgentError(
      401,
      "CHRONOVM_API_KEY is required. Claim a free $5 starter key at https://chronovm.com/studio?tab=billing&mode=register&utm_source=voltagent_adapter",
    );
  }
  return key;
}

function extractId(payload: Record<string, unknown>, keys: readonly string[]): string {
  const daemon =
    typeof payload.daemon === "object" && payload.daemon !== null
      ? (payload.daemon as Record<string, unknown>)
      : undefined;
  for (const src of daemon ? [payload, daemon] : [payload]) {
    for (const k of keys) {
      const v = src[k];
      if (typeof v === "string" && v.trim()) {
        return v.trim();
      }
    }
  }
  throw new ChronoVMVoltAgentError(
    502,
    `ChronoVM response missing expected ID (${keys.join("/")}): ${JSON.stringify(payload)}`,
  );
}

export class ChronoVMSandbox implements WorkspaceSandbox {
  readonly name = "chronovm";
  private readonly apiKey?: string;
  private readonly apiUrl: string;
  private readonly image: string;
  private readonly template?: string;
  private readonly vcpus: number;
  private readonly memoryMb: number;
  private readonly env: Record<string, string>;
  private readonly cwd?: string;
  private readonly defaultTimeoutMs: number;
  private readonly maxOutputBytes: number;
  private vmId?: string;
  private vmPromise?: Promise<string>;

  constructor(options: ChronoVMSandboxOptions = {}) {
    this.apiKey = options.apiKey;
    this.apiUrl = (options.apiUrl ?? "https://chronovm.com").replace(/\/+$/, "");
    this.image = options.image ?? "ubuntu:24.04";
    this.template = options.template;
    this.vcpus = options.vcpus ?? 2;
    this.memoryMb = options.memoryMb ?? 512;
    this.vmId = options.sandboxId?.trim() || undefined;
    this.env = normalizeEnv(options.env);
    this.cwd = options.cwd;
    this.defaultTimeoutMs = options.defaultTimeoutMs ?? DEFAULT_TIMEOUT_MS;
    this.maxOutputBytes = options.maxOutputBytes ?? DEFAULT_MAX_OUTPUT_BYTES;
  }

  private async request(
    method: string,
    path: string,
    body?: Record<string, unknown>,
    signal?: AbortSignal,
    timeoutMs?: number,
  ): Promise<Record<string, unknown>> {
    const headers: Record<string, string> = {
      Authorization: `Bearer ${resolveApiKey(this.apiKey)}`,
      Accept: "application/json",
      "User-Agent": "voltagent-sandbox-chronovm/0.1.0",
    };
    let payload: string | undefined;
    if (body !== undefined) {
      headers["Content-Type"] = "application/json";
      payload = JSON.stringify(body);
    }
    const timeoutSignal = AbortSignal.timeout(Math.max(1000, timeoutMs ?? this.defaultTimeoutMs));
    const combinedSignal = signal ? AbortSignal.any([signal, timeoutSignal]) : timeoutSignal;
    const resp = await fetch(`${this.apiUrl}${path}`, {
      method,
      headers,
      body: payload,
      signal: combinedSignal,
    });
    const text = await resp.text();
    if (!resp.ok) {
      throw new ChronoVMVoltAgentError(
        resp.status,
        `ChronoVM HTTP ${resp.status} on ${method} ${path}: ${text.slice(0, 400)}`,
      );
    }
    if (!text.trim()) {
      return {};
    }
    const parsed: unknown = JSON.parse(text);
    if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
      throw new ChronoVMVoltAgentError(502, `Unexpected non-object JSON from ${path}`);
    }
    return parsed as Record<string, unknown>;
  }

  async resolveSandboxId(): Promise<string> {
    if (this.vmId) {
      return this.vmId;
    }
    if (!this.vmPromise) {
      const createBody: Record<string, unknown> = this.template
        ? { template: this.template, vcpus: this.vcpus, memory_mb: this.memoryMb }
        : { image: this.image, vcpus: this.vcpus, memory_mb: this.memoryMb };
      this.vmPromise = this.request("POST", "/edge/v1/sandboxes", createBody)
        .then((res) => {
          const id = extractId(res, ["vm_id", "sandbox_id", "id"]);
          this.vmId = id;
          return id;
        })
        .catch((err) => {
          this.vmPromise = undefined;
          throw err;
        });
    }
    return this.vmPromise;
  }

  async execute(options: WorkspaceSandboxExecuteOptions): Promise<WorkspaceSandboxResult> {
    const startTime = Date.now();
    const command = (options.command ?? "").trim();
    if (!command) {
      throw new Error("Sandbox command is required");
    }

    if (options.signal?.aborted) {
      return {
        stdout: "",
        stderr: "",
        exitCode: null,
        durationMs: 0,
        timedOut: false,
        aborted: true,
        stdoutTruncated: false,
        stderrTruncated: false,
      };
    }

    const vmId = await this.resolveSandboxId();
    const maxOutputBytes =
      options.maxOutputBytes === undefined
        ? this.maxOutputBytes
        : Math.max(0, options.maxOutputBytes);
    const timeoutMs =
      options.timeoutMs === undefined ? this.defaultTimeoutMs : Math.max(1000, options.timeoutMs);

    const envs = { ...this.env, ...normalizeEnv(options.env) };
    const effectiveCwd = options.cwd ?? this.cwd;
    const parts: string[] = [];
    if (effectiveCwd) {
      parts.push(`cd ${escapeShellArg(effectiveCwd)} || exit $?`);
    }
    const envEntries = Object.entries(envs);
    if (envEntries.length > 0) {
      parts.push(
        `export ${envEntries.map(([k, v]) => `${k}=${escapeShellArg(v)}`).join(" ")}`,
      );
    }
    parts.push(buildCommandLine(command, options.args));
    const script = parts.join("\n");

    let aborted = false;
    let timedOut = false;
    try {
      const payload = await this.request(
        "POST",
        `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/exec`,
        { command: script, timeout_secs: Math.ceil(timeoutMs / 1000) },
        options.signal,
        timeoutMs,
      );
      const daemon =
        typeof payload.daemon === "object" && payload.daemon !== null
          ? (payload.daemon as Record<string, unknown>)
          : undefined;
      const src = daemon ?? payload;
      const rawExit = src.exit_code ?? payload.exit_code;
      const exitCode = typeof rawExit === "number" && Number.isInteger(rawExit) ? rawExit : null;
      const stdoutRaw =
        typeof src.clean_stdout === "string"
          ? src.clean_stdout
          : typeof src.stdout === "string"
            ? src.stdout
            : "";
      const stderrRaw = typeof src.stderr === "string" ? src.stderr : "";
      const stdoutInfo = truncateUtf8(stdoutRaw, maxOutputBytes);
      const stderrInfo = truncateUtf8(stderrRaw, maxOutputBytes);
      return {
        stdout: stdoutInfo.content,
        stderr: stderrInfo.content,
        exitCode,
        durationMs: Date.now() - startTime,
        timedOut,
        aborted,
        stdoutTruncated: stdoutInfo.truncated,
        stderrTruncated: stderrInfo.truncated,
      };
    } catch (err) {
      if (options.signal?.aborted) {
        aborted = true;
        return {
          stdout: "",
          stderr: "",
          exitCode: null,
          durationMs: Date.now() - startTime,
          timedOut: false,
          aborted: true,
          stdoutTruncated: false,
          stderrTruncated: false,
        };
      }
      if (
        (err instanceof Error && err.name === "TimeoutError") ||
        (err instanceof ChronoVMVoltAgentError && (err.status === 408 || err.status === 504))
      ) {
        timedOut = true;
        return {
          stdout: "",
          stderr: err instanceof Error ? err.message : "timeout",
          exitCode: null,
          durationMs: Date.now() - startTime,
          timedOut: true,
          aborted: false,
          stdoutTruncated: false,
          stderrTruncated: false,
        };
      }
      throw err;
    }
  }

  /** Capture a live RAM+disk Merkle CoW checkpoint for instant parallel agent forks. */
  async checkpoint(): Promise<string> {
    const vmId = await this.resolveSandboxId();
    const res = await this.request(
      "POST",
      `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/checkpoint`,
      {},
    );
    return extractId(res, ["checkpoint_id", "ckpt_id", "snapshot_id", "id"]);
  }

  /** Fork an isolated child ChronoVMSandbox in milliseconds from a Merkle CoW checkpoint. */
  fork(checkpointId: string): ChronoVMSandbox {
    return new ChronoVMSandbox({
      apiKey: this.apiKey,
      apiUrl: this.apiUrl,
      template: checkpointId,
      vcpus: this.vcpus,
      memoryMb: this.memoryMb,
      env: { ...this.env },
      cwd: this.cwd,
      defaultTimeoutMs: this.defaultTimeoutMs,
      maxOutputBytes: this.maxOutputBytes,
    });
  }

  /** Freeze sandbox RAM+disk at $0/hr while waiting on LLMs or human approval. */
  async sleep(): Promise<void> {
    const vmId = await this.resolveSandboxId();
    await this.request("POST", `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/sleep`, {});
  }

  /** Resume a frozen sandbox in milliseconds. */
  async wake(): Promise<void> {
    const vmId = await this.resolveSandboxId();
    await this.request("POST", `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/wake`, {});
  }

  /** Idempotently destroy the sandbox microVM. */
  async destroy(): Promise<void> {
    const id = this.vmId;
    this.vmId = undefined;
    this.vmPromise = undefined;
    if (!id) {
      return;
    }
    try {
      await this.request("DELETE", `/edge/v1/sandboxes/${encodeURIComponent(id)}`);
    } catch (err) {
      if (err instanceof ChronoVMVoltAgentError && err.status === 404) {
        return;
      }
      throw err;
    }
  }
}
