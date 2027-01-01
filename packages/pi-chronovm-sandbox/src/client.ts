/**
 * Zero-dependency ChronoVM Edge API client and Pi Coding Agent remote tool
 * operation factories (ReadOperations / WriteOperations / EditOperations / BashOperations).
 *
 * Uses only Web-standard fetch / Uint8Array / TextEncoder / TextDecoder so it runs
 * cleanly in Node 22+, Bun, and Pi's extension loader without external dependencies.
 */

export const DEFAULT_BASE_URL = "https://chronovm.com";

export interface ChronoVMConfig {
  apiKey?: string;
  baseUrl?: string;
  vcpus?: number;
  memoryMb?: number;
  template?: string;
  timeoutSecs?: number;
  fetchImpl?: typeof fetch;
}

export interface ExecResult {
  exitCode: number;
  stdout: string;
  stderr: string;
}

export interface SandboxHandle {
  vmId: string;
  remoteCwd: string;
  ephemeral: boolean;
}

export interface PiReadOperations {
  readFile: (path: string) => Promise<Uint8Array>;
  access: (path: string) => Promise<void>;
  detectImageMimeType?: (path: string) => Promise<string | null>;
}

export interface PiWriteOperations {
  writeFile: (path: string, content: string | Uint8Array) => Promise<void>;
  mkdir: (dir: string) => Promise<void>;
}

export interface PiEditOperations {
  readFile: (path: string) => Promise<Uint8Array>;
  access: (path: string) => Promise<void>;
  writeFile: (path: string, content: string | Uint8Array) => Promise<void>;
}

export interface PiBashExecOptions {
  onData?: (chunk: Uint8Array) => void;
  signal?: AbortSignal;
  timeout?: number;
}

export interface PiBashOperations {
  exec: (
    command: string,
    cwd: string,
    options: PiBashExecOptions,
  ) => Promise<{ exitCode: number | null }>;
}

const textEncoder = new TextEncoder();
const textDecoder = new TextDecoder();

export function shQuote(value: string): string {
  return `'${value.replace(/'/g, "'\"'\"'")}'`;
}

export function bytesToBase64(bytes: Uint8Array): string {
  let binary = "";
  const chunkSize = 0x8000;
  for (let i = 0; i < bytes.length; i += chunkSize) {
    const slice = bytes.subarray(i, i + chunkSize);
    binary += String.fromCharCode(...slice);
  }
  return btoa(binary);
}

export function base64ToBytes(b64: string): Uint8Array {
  const clean = b64.replace(/\s+/g, "");
  if (!clean) return new Uint8Array(0);
  const binary = atob(clean);
  const out = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    out[i] = binary.charCodeAt(i);
  }
  return out;
}

export function mapLocalPathToRemote(
  path: string,
  localCwd: string,
  remoteCwd: string,
): string {
  if (path === localCwd) return remoteCwd;
  const prefix = localCwd.endsWith("/") ? localCwd : `${localCwd}/`;
  if (path.startsWith(prefix)) {
    const rel = path.slice(prefix.length);
    return remoteCwd.endsWith("/") ? `${remoteCwd}${rel}` : `${remoteCwd}/${rel}`;
  }
  return path;
}

export function parseChronoVMFlag(raw: string): {
  vmId?: string;
  remoteCwd: string;
} {
  const trimmed = raw.trim();
  if (!trimmed || trimmed === "new" || trimmed === "auto") {
    return { remoteCwd: "/workspace" };
  }
  const colonIdx = trimmed.indexOf(":");
  if (colonIdx !== -1) {
    const left = trimmed.slice(0, colonIdx).trim();
    const right = trimmed.slice(colonIdx + 1).trim() || "/workspace";
    return {
      vmId: !left || left === "new" || left === "auto" ? undefined : left,
      remoteCwd: right,
    };
  }
  if (trimmed.startsWith("/")) {
    return { remoteCwd: trimmed };
  }
  return { vmId: trimmed, remoteCwd: "/workspace" };
}

function envVar(name: string): string | undefined {
  const g = globalThis as unknown as {
    process?: { env?: Record<string, string | undefined> };
  };
  return g.process?.env?.[name];
}

export class ChronoVMPiClient {
  readonly baseUrl: string;
  readonly apiKey: string;
  readonly vcpus: number;
  readonly memoryMb: number;
  readonly template?: string;
  readonly timeoutSecs: number;
  private readonly fetchImpl: typeof fetch;

  constructor(config: ChronoVMConfig = {}) {
    this.baseUrl = (
      config.baseUrl ??
      envVar("CHRONOVM_BASE_URL") ??
      DEFAULT_BASE_URL
    ).replace(/\/+$/, "");
    this.apiKey = config.apiKey ?? envVar("CHRONOVM_API_KEY") ?? "";
    if (!this.apiKey) {
      throw new Error(
        "CHRONOVM_API_KEY is required (get a free $5 credit key at https://chronovm.com/studio?tab=billing&mode=register&utm_source=pi)",
      );
    }
    this.vcpus = config.vcpus ?? 8;
    this.memoryMb = config.memoryMb ?? 2048;
    this.template = config.template;
    this.timeoutSecs = config.timeoutSecs ?? 300;
    this.fetchImpl = config.fetchImpl ?? fetch;
  }

  private async requestJson(
    method: string,
    path: string,
    body?: Record<string, unknown>,
    signal?: AbortSignal,
  ): Promise<Record<string, unknown>> {
    const res = await this.fetchImpl(`${this.baseUrl}${path}`, {
      method,
      headers: {
        Authorization: `Bearer ${this.apiKey}`,
        "Content-Type": "application/json",
        "User-Agent": "pi-chronovm-sandbox/0.1.0",
      },
      body: body !== undefined ? JSON.stringify(body) : undefined,
      signal,
    });
    const text = await res.text();
    if (!res.ok) {
      throw new Error(`ChronoVM ${method} ${path} HTTP ${res.status}: ${text.slice(0, 300)}`);
    }
    return text ? (JSON.parse(text) as Record<string, unknown>) : {};
  }

  async createSandbox(opts?: {
    vcpus?: number;
    memoryMb?: number;
    template?: string;
  }): Promise<string> {
    const payload: Record<string, unknown> = {
      vcpus: opts?.vcpus ?? this.vcpus,
      memory_mb: opts?.memoryMb ?? this.memoryMb,
    };
    const tpl = opts?.template ?? this.template;
    if (tpl) payload.template = tpl;
    const data = await this.requestJson("POST", "/edge/v1/sandboxes", payload);
    const id = (data.vm_id ?? data.sandbox_id ?? data.id) as string | undefined;
    if (!id) throw new Error("ChronoVM createSandbox response missing vm_id");
    return id;
  }

  async exec(
    vmId: string,
    command: string,
    opts?: { timeoutSecs?: number; signal?: AbortSignal },
  ): Promise<ExecResult> {
    const data = await this.requestJson(
      "POST",
      `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/exec`,
      {
        command,
        timeout_secs: opts?.timeoutSecs ?? this.timeoutSecs,
      },
      opts?.signal,
    );
    const daemon = (data.daemon ?? {}) as Record<string, unknown>;
    const exitCodeRaw = daemon.exit_code ?? data.exit_code;
    const exitCode = typeof exitCodeRaw === "number" ? exitCodeRaw : 0;
    const stdout = String(
      daemon.clean_stdout ?? daemon.stdout ?? data.clean_stdout ?? data.stdout ?? "",
    );
    const stderr = String(daemon.stderr ?? data.stderr ?? "");
    return { exitCode, stdout, stderr };
  }

  async checkpoint(vmId: string): Promise<string> {
    const data = await this.requestJson(
      "POST",
      `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/checkpoint`,
      {},
    );
    const daemon = (data.daemon ?? {}) as Record<string, unknown>;
    const ckpt = (daemon.ckpt_id ?? data.ckpt_id ?? data.checkpoint_id) as
      | string
      | undefined;
    if (!ckpt) throw new Error("ChronoVM checkpoint response missing ckpt_id");
    return ckpt;
  }

  async forkFromCheckpoint(ckptId: string): Promise<string> {
    return this.createSandbox({ template: ckptId });
  }

  async sleep(vmId: string): Promise<void> {
    await this.requestJson(
      "POST",
      `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/sleep`,
      {},
    );
  }

  async wake(vmId: string): Promise<void> {
    await this.requestJson(
      "POST",
      `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/wake`,
      {},
    );
  }

  async deleteSandbox(vmId: string): Promise<void> {
    await this.requestJson(
      "DELETE",
      `/edge/v1/sandboxes/${encodeURIComponent(vmId)}`,
    );
  }
}

export function createChronoVMReadOps(
  client: ChronoVMPiClient,
  vmId: string,
  remoteCwd: string,
  localCwd: string,
): PiReadOperations {
  const toRemote = (p: string) => mapLocalPathToRemote(p, localCwd, remoteCwd);
  return {
    readFile: async (p: string): Promise<Uint8Array> => {
      const rp = shQuote(toRemote(p));
      const res = await client.exec(vmId, `base64 < ${rp} | tr -d '\\r\\n'`);
      if (res.exitCode !== 0) {
        throw new Error(`ChronoVM readFile failed (${res.exitCode}): ${res.stderr || res.stdout}`);
      }
      return base64ToBytes(res.stdout);
    },
    access: async (p: string): Promise<void> => {
      const rp = shQuote(toRemote(p));
      const res = await client.exec(vmId, `test -r ${rp}`);
      if (res.exitCode !== 0) {
        throw new Error(`ChronoVM access denied or not found: ${toRemote(p)}`);
      }
    },
    detectImageMimeType: async (p: string): Promise<string | null> => {
      try {
        const rp = shQuote(toRemote(p));
        const res = await client.exec(vmId, `file --mime-type -b ${rp}`);
        if (res.exitCode !== 0) return null;
        const mime = res.stdout.trim();
        return ["image/jpeg", "image/png", "image/gif", "image/webp"].includes(mime)
          ? mime
          : null;
      } catch {
        return null;
      }
    },
  };
}

export function createChronoVMWriteOps(
  client: ChronoVMPiClient,
  vmId: string,
  remoteCwd: string,
  localCwd: string,
): PiWriteOperations {
  const toRemote = (p: string) => mapLocalPathToRemote(p, localCwd, remoteCwd);
  return {
    writeFile: async (p: string, content: string | Uint8Array): Promise<void> => {
      const bytes =
        typeof content === "string" ? textEncoder.encode(content) : content;
      const b64 = bytesToBase64(bytes);
      const rp = shQuote(toRemote(p));
      const res = await client.exec(
        vmId,
        `mkdir -p "$(dirname ${rp})" && printf '%s' ${shQuote(b64)} | base64 -d > ${rp}`,
      );
      if (res.exitCode !== 0) {
        throw new Error(`ChronoVM writeFile failed (${res.exitCode}): ${res.stderr || res.stdout}`);
      }
    },
    mkdir: async (dir: string): Promise<void> => {
      const rd = shQuote(toRemote(dir));
      const res = await client.exec(vmId, `mkdir -p ${rd}`);
      if (res.exitCode !== 0) {
        throw new Error(`ChronoVM mkdir failed (${res.exitCode}): ${res.stderr || res.stdout}`);
      }
    },
  };
}

export function createChronoVMEditOps(
  client: ChronoVMPiClient,
  vmId: string,
  remoteCwd: string,
  localCwd: string,
): PiEditOperations {
  const r = createChronoVMReadOps(client, vmId, remoteCwd, localCwd);
  const w = createChronoVMWriteOps(client, vmId, remoteCwd, localCwd);
  return { readFile: r.readFile, access: r.access, writeFile: w.writeFile };
}

export function createChronoVMBashOps(
  client: ChronoVMPiClient,
  vmId: string,
  remoteCwd: string,
  localCwd: string,
): PiBashOperations {
  const toRemote = (p: string) => mapLocalPathToRemote(p, localCwd, remoteCwd);
  return {
    exec: async (
      command: string,
      cwd: string,
      { onData, signal, timeout }: PiBashExecOptions,
    ): Promise<{ exitCode: number | null }> => {
      if (signal?.aborted) throw new Error("aborted");
      const targetCwd = shQuote(toRemote(cwd));
      const wrapped = `mkdir -p ${targetCwd} && cd ${targetCwd} && ${command}`;
      const res = await client.exec(vmId, wrapped, {
        timeoutSecs: timeout,
        signal,
      });
      if (res.stdout && onData) onData(textEncoder.encode(res.stdout));
      if (res.stderr && onData) onData(textEncoder.encode(res.stderr));
      return { exitCode: res.exitCode };
    },
  };
}

export function decodeUtf8(bytes: Uint8Array): string {
  return textDecoder.decode(bytes);
}
