/**
 * Zero-dependency Google Genkit (`genkit-ai/genkit`) plugin & 7-tool KVM microVM
 * sandbox toolkit for ChronoVM (https://chronovm.com).
 *
 * Works natively with `ai.defineTool(...)` in Genkit v1.x (structural typing —
 * no runtime peer dependency required) and exposes full Merkle CoW checkpoint/fork
 * and $0/hr idle sleep/wake over the ChronoVM Edge REST API.
 */

export interface ChronoVMGenkitConfig {
  /** ChronoVM API key (`cvm_...`). Defaults to `process.env.CHRONOVM_API_KEY`. */
  apiKey?: string;
  /** ChronoVM Edge base URL. Defaults to `https://chronovm.com`. */
  baseUrl?: string;
  /** Default template (`base`, `coding-agent`, `desktop-agent`, `smp-4vcpu`, `debian-glibc`). */
  defaultTemplate?: string;
  /** Default vCPUs (1..32). Defaults to 1. */
  defaultVcpus?: number;
  /** Default RAM in MiB (256..65536). Defaults to 2048. */
  defaultMemoryMb?: number;
  /** Request timeout in milliseconds. Defaults to 30000. */
  timeoutMs?: number;
  /** Optional custom `fetch` implementation (for tests or edge runtimes). */
  fetchImpl?: typeof fetch;
}

export interface CreateSandboxInput {
  template?: string;
  vcpus?: number;
  memoryMb?: number;
  vmId?: string;
  ociImage?: string;
}

export interface SandboxInfo {
  vmId: string;
  template: string;
  forkMs?: number;
  mode?: string;
  raw: Record<string, unknown>;
}

export interface ExecInput {
  vmId: string;
  cmd: string;
  timeoutSecs?: number;
}

export interface ExecResult {
  vmId: string;
  exitCode: number;
  stdout: string;
  stderr: string;
  elapsedMs?: number;
  raw: Record<string, unknown>;
}

export interface CheckpointResult {
  vmId: string;
  checkpointId: string;
  merkleRoot?: string;
  raw: Record<string, unknown>;
}

export interface ForkInput {
  checkpointId: string;
  vcpus?: number;
  memoryMb?: number;
  vmId?: string;
}

export interface WriteFileInput {
  vmId: string;
  path: string;
  content: string;
}

export interface ReadFileInput {
  vmId: string;
  path: string;
}

export interface GenkitToolDefinition<TInput = unknown, TOutput = unknown> {
  name: string;
  description: string;
  inputJsonSchema: Record<string, unknown>;
  handler: (input: TInput) => Promise<TOutput>;
}

/** Structural subset of Genkit's `Genkit` instance (`ai.defineTool`). */
export interface GenkitLike {
  defineTool: <TInput = unknown, TOutput = unknown>(
    config: {
      name: string;
      description: string;
      inputJsonSchema?: Record<string, unknown>;
    },
    fn: (input: TInput) => Promise<TOutput>,
  ) => unknown;
}

export class ChronoVMError extends Error {
  public readonly status: number;
  public readonly body: string;

  constructor(message: string, status: number, body: string) {
    super(message);
    this.name = "ChronoVMError";
    this.status = status;
    this.body = body;
  }
}

function readEnv(key: string): string | undefined {
  const proc = (globalThis as { process?: { env?: Record<string, string | undefined> } }).process;
  return proc?.env?.[key];
}

function encodeBase64Utf8(text: string): string {
  const bytes = new TextEncoder().encode(text);
  let bin = "";
  for (let i = 0; i < bytes.length; i++) {
    bin += String.fromCharCode(bytes[i]);
  }
  return btoa(bin);
}

function decodeBase64Utf8(b64: string): string {
  const bin = atob(b64);
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) {
    bytes[i] = bin.charCodeAt(i);
  }
  return new TextDecoder().decode(bytes);
}

export class ChronoVMGenkitClient {
  private readonly apiKey: string;
  private readonly baseUrl: string;
  private readonly defaultTemplate: string;
  private readonly defaultVcpus: number;
  private readonly defaultMemoryMb: number;
  private readonly timeoutMs: number;
  private readonly fetchFn: typeof fetch;

  constructor(config: ChronoVMGenkitConfig = {}) {
    this.apiKey = config.apiKey ?? readEnv("CHRONOVM_API_KEY") ?? "";
    this.baseUrl = (config.baseUrl ?? readEnv("CHRONOVM_BASE_URL") ?? "https://chronovm.com").replace(/\/+$/, "");
    this.defaultTemplate = config.defaultTemplate ?? "base";
    this.defaultVcpus = config.defaultVcpus ?? 1;
    this.defaultMemoryMb = config.defaultMemoryMb ?? 2048;
    this.timeoutMs = config.timeoutMs ?? 30_000;
    this.fetchFn = config.fetchImpl ?? globalThis.fetch;
  }

  private async request(
    method: string,
    path: string,
    body?: Record<string, unknown>,
  ): Promise<Record<string, unknown>> {
    if (!this.apiKey) {
      throw new ChronoVMError(
        "CHRONOVM_API_KEY is required (claim a free $5 starter key at https://chronovm.com/studio?tab=billing&mode=register)",
        401,
        "",
      );
    }
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), this.timeoutMs);
    try {
      const headers: Record<string, string> = {
        Authorization: `Bearer ${this.apiKey}`,
        Accept: "application/json",
      };
      const init: RequestInit = {
        method,
        headers,
        signal: controller.signal,
      };
      if (body !== undefined) {
        headers["Content-Type"] = "application/json";
        init.body = JSON.stringify(body);
      }
      const res = await this.fetchFn(`${this.baseUrl}${path}`, init);
      const text = await res.text();
      if (!res.ok) {
        throw new ChronoVMError(`ChronoVM ${method} ${path} failed (${res.status}): ${text}`, res.status, text);
      }
      if (!text.trim()) {
        return { ok: true };
      }
      return JSON.parse(text) as Record<string, unknown>;
    } finally {
      clearTimeout(timer);
    }
  }

  async createSandbox(input: CreateSandboxInput = {}): Promise<SandboxInfo> {
    const template = input.template ?? this.defaultTemplate;
    const payload: Record<string, unknown> = {
      template,
      vcpus: input.vcpus ?? this.defaultVcpus,
      memory_mb: input.memoryMb ?? this.defaultMemoryMb,
    };
    if (input.vmId) payload.vm_id = input.vmId;
    if (input.ociImage) payload.oci_image = input.ociImage;
    const raw = await this.request("POST", "/edge/v1/sandboxes", payload);
    const daemon = (raw.daemon ?? {}) as Record<string, unknown>;
    const vmId = String(raw.vm_id ?? raw.id ?? daemon.vm_id ?? "");
    return {
      vmId,
      template,
      forkMs: typeof daemon.fork_ms === "number" ? daemon.fork_ms : undefined,
      mode: typeof daemon.mode === "string" ? daemon.mode : undefined,
      raw,
    };
  }

  async exec(input: ExecInput): Promise<ExecResult> {
    const payload: Record<string, unknown> = { cmd: input.cmd };
    if (input.timeoutSecs !== undefined) payload.timeout_secs = input.timeoutSecs;
    const raw = await this.request("POST", `/edge/v1/sandboxes/${encodeURIComponent(input.vmId)}/exec`, payload);
    const daemon = (raw.daemon ?? {}) as Record<string, unknown>;
    const exitCode = Number(daemon.exit_code ?? raw.exit_code ?? 0);
    const stdout = String(daemon.clean_stdout ?? daemon.stdout ?? raw.stdout ?? "");
    const stderr = String(daemon.stderr ?? raw.stderr ?? "");
    const elapsedMs = typeof daemon.elapsed_ms === "number" ? daemon.elapsed_ms : undefined;
    return { vmId: input.vmId, exitCode, stdout, stderr, elapsedMs, raw };
  }

  async writeFile(input: WriteFileInput): Promise<{ ok: boolean; vmId: string; path: string }> {
    const b64 = encodeBase64Utf8(input.content);
    const safePath = input.path.replace(/'/g, "'\\''");
    const res = await this.exec({
      vmId: input.vmId,
      cmd: `mkdir -p "$(dirname '${safePath}')" && printf '%s' '${b64}' | base64 -d > '${safePath}'`,
    });
    if (res.exitCode !== 0) {
      throw new ChronoVMError(`writeFile(${input.path}) failed: exit=${res.exitCode} ${res.stderr}`, 500, res.stderr);
    }
    return { ok: true, vmId: input.vmId, path: input.path };
  }

  async readFile(input: ReadFileInput): Promise<{ vmId: string; path: string; content: string }> {
    const safePath = input.path.replace(/'/g, "'\\''");
    const res = await this.exec({
      vmId: input.vmId,
      cmd: `base64 -w 0 '${safePath}' 2>/dev/null || base64 '${safePath}' | tr -d '\\n'`,
    });
    if (res.exitCode !== 0) {
      throw new ChronoVMError(`readFile(${input.path}) failed: exit=${res.exitCode} ${res.stderr}`, 404, res.stderr);
    }
    const content = decodeBase64Utf8(res.stdout.trim());
    return { vmId: input.vmId, path: input.path, content };
  }

  async checkpoint(vmId: string): Promise<CheckpointResult> {
    const raw = await this.request("POST", `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/checkpoint`, {});
    const daemon = (raw.daemon ?? {}) as Record<string, unknown>;
    const checkpointId = String(daemon.ckpt_id ?? raw.checkpoint_id ?? raw.ckpt_id ?? "");
    const merkleRoot = typeof daemon.merkle_root === "string" ? daemon.merkle_root : undefined;
    return { vmId, checkpointId, merkleRoot, raw };
  }

  async fork(input: ForkInput): Promise<SandboxInfo> {
    return this.createSandbox({
      template: input.checkpointId,
      vcpus: input.vcpus,
      memoryMb: input.memoryMb,
      vmId: input.vmId,
    });
  }

  async sleep(vmId: string): Promise<Record<string, unknown>> {
    return this.request("POST", `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/sleep`, {});
  }

  async deleteSandbox(vmId: string): Promise<{ ok: boolean; vmId: string }> {
    await this.request("DELETE", `/edge/v1/sandboxes/${encodeURIComponent(vmId)}`);
    return { ok: true, vmId };
  }
}

/**
 * Build the 7 standard ChronoVM tool definitions with JSON Schema 7 inputs.
 */
export function buildChronoVMToolDefinitions(
  clientOrConfig: ChronoVMGenkitClient | ChronoVMGenkitConfig = {},
): GenkitToolDefinition[] {
  const client =
    clientOrConfig instanceof ChronoVMGenkitClient
      ? clientOrConfig
      : new ChronoVMGenkitClient(clientOrConfig);

  return [
    {
      name: "chronovm/createSandbox",
      description:
        "Boot or fork an isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVM (templates: base, coding-agent, desktop-agent, smp-4vcpu, debian-glibc).",
      inputJsonSchema: {
        type: "object",
        properties: {
          template: { type: "string", description: "Base template or checkpoint ID (default: base)" },
          vcpus: { type: "integer", minimum: 1, maximum: 32 },
          memoryMb: { type: "integer", minimum: 256, maximum: 65536 },
          ociImage: { type: "string", description: "Optional OCI image ref (e.g. python:3.12-slim)" },
        },
      },
      handler: (input) => client.createSandbox((input ?? {}) as CreateSandboxInput),
    },
    {
      name: "chronovm/exec",
      description: "Execute a shell command inside a running ChronoVM microVM and return exitCode, stdout, and stderr.",
      inputJsonSchema: {
        type: "object",
        required: ["vmId", "cmd"],
        properties: {
          vmId: { type: "string" },
          cmd: { type: "string" },
          timeoutSecs: { type: "integer", minimum: 1, maximum: 600 },
        },
      },
      handler: (input) => client.exec(input as ExecInput),
    },
    {
      name: "chronovm/writeFile",
      description: "Write UTF-8 file contents cleanly into a ChronoVM microVM (creates parent directories).",
      inputJsonSchema: {
        type: "object",
        required: ["vmId", "path", "content"],
        properties: {
          vmId: { type: "string" },
          path: { type: "string" },
          content: { type: "string" },
        },
      },
      handler: (input) => client.writeFile(input as WriteFileInput),
    },
    {
      name: "chronovm/readFile",
      description: "Read UTF-8 file contents from a ChronoVM microVM.",
      inputJsonSchema: {
        type: "object",
        required: ["vmId", "path"],
        properties: {
          vmId: { type: "string" },
          path: { type: "string" },
        },
      },
      handler: (input) => client.readFile(input as ReadFileInput),
    },
    {
      name: "chronovm/checkpoint",
      description: "Capture a live Merkle CoW full-RAM + disk checkpoint of a running ChronoVM microVM.",
      inputJsonSchema: {
        type: "object",
        required: ["vmId"],
        properties: {
          vmId: { type: "string" },
        },
      },
      handler: (input) => client.checkpoint((input as { vmId: string }).vmId),
    },
    {
      name: "chronovm/fork",
      description: "Fork a new isolated microVM from an existing Merkle CoW checkpoint in milliseconds.",
      inputJsonSchema: {
        type: "object",
        required: ["checkpointId"],
        properties: {
          checkpointId: { type: "string" },
          vcpus: { type: "integer", minimum: 1, maximum: 32 },
          memoryMb: { type: "integer", minimum: 256, maximum: 65536 },
        },
      },
      handler: (input) => client.fork(input as ForkInput),
    },
    {
      name: "chronovm/deleteSandbox",
      description: "Destroy a ChronoVM microVM and immediately reclaim compute quota.",
      inputJsonSchema: {
        type: "object",
        required: ["vmId"],
        properties: {
          vmId: { type: "string" },
        },
      },
      handler: (input) => client.deleteSandbox((input as { vmId: string }).vmId),
    },
  ];
}

/**
 * Register all 7 ChronoVM KVM microVM tools directly on a Google Genkit `ai` instance.
 *
 * ```ts
 * import { genkit } from 'genkit';
 * import { registerChronoVMTools } from 'genkit-chronovm';
 *
 * const ai = genkit({ plugins: [...] });
 * const chronovmTools = registerChronoVMTools(ai, { apiKey: process.env.CHRONOVM_API_KEY });
 * ```
 */
export function registerChronoVMTools(
  ai: GenkitLike,
  config: ChronoVMGenkitConfig = {},
): unknown[] {
  const defs = buildChronoVMToolDefinitions(config);
  return defs.map((def) =>
    ai.defineTool(
      {
        name: def.name,
        description: def.description,
        inputJsonSchema: def.inputJsonSchema,
      },
      def.handler,
    ),
  );
}

/**
 * Genkit `genkitPlugin`-style descriptor (`genkitx-chronovm`) compatible with
 * Genkit v1.x plugin arrays or direct tool registration.
 */
export function chronovmPlugin(config: ChronoVMGenkitConfig = {}): {
  name: string;
  tools: GenkitToolDefinition[];
  register: (ai: GenkitLike) => unknown[];
} {
  const tools = buildChronoVMToolDefinitions(config);
  return {
    name: "chronovm",
    tools,
    register: (ai: GenkitLike) => registerChronoVMTools(ai, config),
  };
}
