/**
 * Zero-dependency Rakazo `RemoteDesktopSdk` & `RemoteDesktop` adapter for ChronoVM
 * bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.
 *
 * Implements the exact boundary used by Rakazo's `RemoteDesktopSandboxProvider`
 * (`packages/adapters/src/computers/sandbox/remote-desktop-sandbox.ts`):
 *   - `create` / status-aware `connect` / `isRunning` / `$0/hr` Merkle `pause` / `kill`
 *   - `commands.run` with `cwd`, `envs`, `timeoutMs`, and `AbortSignal`
 *   - BusyBox- & POSIX-portable `files.{makeDir, list, getInfo, read, write}` (binary-safe)
 *   - `getHost(port)` & `tunnel.url(port)` + live `scale()` helper
 */

export type ComputerSize = "small" | "medium" | "large" | (string & {});

export interface CommandResult {
  exitCode: number;
  stdout: string;
  stderr: string;
  error?: string;
}

export interface CommandStartOpts {
  cwd?: string;
  envs?: Record<string, string>;
  timeoutMs?: number;
  signal?: AbortSignal;
}

export interface EntryInfo {
  name: string;
  type?: string;
  size: number;
  mode: number;
}

export interface RemoteDesktop {
  readonly sandboxId: string;
  readonly trafficAccessToken?: string;
  readSize?(): Promise<ComputerSize | undefined>;
  setTimeout(timeoutMs: number): Promise<void>;
  getHost(port: number): string;
  tunnel?: { url(port: number): string; headers: Record<string, string> };
  commands: {
    run(
      command: string,
      options?: CommandStartOpts & { background?: false },
    ): Promise<CommandResult>;
  };
  files: {
    makeDir(path: string): Promise<boolean>;
    list(path: string, options?: { signal?: AbortSignal }): Promise<EntryInfo[]>;
    getInfo(path: string, options?: { signal?: AbortSignal }): Promise<EntryInfo>;
    read(
      path: string,
      options?: { format?: "bytes"; signal?: AbortSignal },
    ): Promise<Uint8Array>;
    write(
      files: Array<{ path: string; data: ArrayBuffer | Uint8Array }>,
      options?: { signal?: AbortSignal },
    ): Promise<void>;
  };
}

export interface RemoteDesktopCreateOptions {
  apiKey?: string;
  timeoutMs?: number;
  requestTimeoutMs?: number;
  metadata?: Record<string, string>;
  envs?: Record<string, string>;
}

export interface RemoteDesktopSdk {
  create(
    template: string,
    options?: RemoteDesktopCreateOptions,
    size?: ComputerSize,
  ): Promise<RemoteDesktop>;
  connect(
    id: string,
    options?: RemoteDesktopCreateOptions,
    size?: ComputerSize,
  ): Promise<RemoteDesktop>;
  isRunning(id: string, options?: RemoteDesktopCreateOptions): Promise<boolean>;
  pause(id: string, options?: RemoteDesktopCreateOptions): Promise<void>;
  kill(id: string, options?: RemoteDesktopCreateOptions): Promise<void>;
}

export interface ChronoVMRakazoConfig {
  apiKey?: string;
  baseUrl?: string;
  defaultTemplate?: string;
  defaultVcpus?: number;
  defaultMemMib?: number;
  fetchImpl?: typeof fetch;
}

interface ChronoVMSandboxRecord {
  vm_id?: string;
  sandbox_id?: string;
  id?: string;
  status?: string;
  vcpus?: number;
  mem_mib?: number;
  daemon?: {
    vm_id?: string;
    vcpus?: number;
    mem_mib?: number;
    clean_stdout?: string;
    stdout?: string;
    stderr?: string;
    exit_code?: number;
  };
  clean_stdout?: string;
  stdout?: string;
  stderr?: string;
  exit_code?: number;
  error?: string;
}

function readEnv(name: string): string | undefined {
  const g = globalThis as { process?: { env?: Record<string, string | undefined> } };
  const v = g.process?.env?.[name];
  return v && v.trim().length > 0 ? v.trim() : undefined;
}

export function shellQuote(s: string): string {
  return `'${s.replace(/'/g, `'\\''`)}'`;
}

function toBase64(bytes: Uint8Array): string {
  let bin = "";
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    const slice = bytes.subarray(i, Math.min(i + chunk, bytes.length));
    for (let j = 0; j < slice.length; j++) {
      bin += String.fromCharCode(slice[j]!);
    }
  }
  return btoa(bin);
}

function fromBase64(b64: string): Uint8Array {
  const clean = b64.replace(/\s+/g, "");
  if (!clean) return new Uint8Array(0);
  const bin = atob(clean);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) {
    out[i] = bin.charCodeAt(i);
  }
  return out;
}

function sizeToResources(
  size: ComputerSize | undefined,
  defaultVcpus: number,
  defaultMemMib: number,
): { vcpus: number; mem_mib: number } {
  switch (size) {
    case "small":
      return { vcpus: 2, mem_mib: 2048 };
    case "medium":
      return { vcpus: 4, mem_mib: 4096 };
    case "large":
      return { vcpus: 8, mem_mib: 8192 };
    default:
      return { vcpus: defaultVcpus, mem_mib: defaultMemMib };
  }
}

function resourcesToSize(vcpus: number | undefined): ComputerSize | undefined {
  if (typeof vcpus !== "number") return undefined;
  if (vcpus <= 2) return "small";
  if (vcpus <= 4) return "medium";
  return "large";
}

export class ChronoVMRateLimitError extends Error {
  override readonly name = "RateLimitError";
  readonly status = 429;
  constructor(message: string) {
    super(message);
  }
}

class ChronoVMTransport {
  readonly baseUrl: string;
  readonly apiKey: string;
  readonly fetchImpl: typeof fetch;

  constructor(baseUrl: string, apiKey: string, fetchImpl: typeof fetch) {
    this.baseUrl = baseUrl.replace(/\/+$/, "");
    this.apiKey = apiKey;
    this.fetchImpl = fetchImpl;
  }

  async request<T>(
    method: string,
    path: string,
    body?: unknown,
    signal?: AbortSignal,
  ): Promise<T> {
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
    if (resp.status === 429) {
      throw new ChronoVMRateLimitError(text || "ChronoVM rate limit exceeded");
    }
    if (!resp.ok) {
      throw new Error(`ChronoVM HTTP ${resp.status} on ${method} ${path}: ${text}`);
    }
    if (!text.trim()) return {} as T;
    return JSON.parse(text) as T;
  }
}

export class ChronoVMRemoteDesktop implements RemoteDesktop {
  readonly sandboxId: string;
  readonly tunnel: { url(port: number): string; headers: Record<string, string> };
  private readonly transport: ChronoVMTransport;
  private cachedVcpus?: number;

  constructor(sandboxId: string, transport: ChronoVMTransport, vcpus?: number) {
    this.sandboxId = sandboxId;
    this.transport = transport;
    this.cachedVcpus = vcpus;
    this.tunnel = {
      url: (port: number) => `${this.transport.baseUrl}/edge/app/${port}-${this.sandboxId}/`,
      headers: { Authorization: `Bearer ${this.transport.apiKey}` },
    };
  }

  async readSize(): Promise<ComputerSize | undefined> {
    try {
      const info = await this.transport.request<ChronoVMSandboxRecord>(
        "GET",
        `/edge/v1/sandboxes/${encodeURIComponent(this.sandboxId)}`,
      );
      const vcpus = info.vcpus ?? info.daemon?.vcpus ?? this.cachedVcpus;
      this.cachedVcpus = vcpus;
      return resourcesToSize(vcpus);
    } catch {
      return resourcesToSize(this.cachedVcpus);
    }
  }

  async setTimeout(timeoutMs: number): Promise<void> {
    const secs = Math.max(10, Math.min(86400, Math.ceil(timeoutMs / 1000)));
    await this.transport.request(
      "POST",
      `/edge/v1/sandboxes/${encodeURIComponent(this.sandboxId)}/scale`,
      { auto_sleep_secs: secs },
    ).catch(() => undefined);
  }

  getHost(port: number): string {
    const host = this.transport.baseUrl.replace(/^https?:\/\//, "");
    return `${host}/edge/app/${port}-${this.sandboxId}`;
  }

  readonly commands = {
    run: async (
      command: string,
      options?: CommandStartOpts & { background?: false },
    ): Promise<CommandResult> => {
      const parts: string[] = [];
      if (options?.envs) {
        for (const [k, v] of Object.entries(options.envs)) {
          if (/^[A-Za-z_][A-Za-z0-9_]*$/.test(k)) {
            parts.push(`export ${k}=${shellQuote(v)}`);
          }
        }
      }
      if (options?.cwd) {
        parts.push(`cd ${shellQuote(options.cwd)}`);
      }
      parts.push(command);
      const fullCmd = parts.join(" && ");
      const timeoutSecs =
        options?.timeoutMs !== undefined
          ? Math.max(1, Math.min(600, Math.ceil(options.timeoutMs / 1000)))
          : 60;

      const res = await this.transport.request<ChronoVMSandboxRecord>(
        "POST",
        `/edge/v1/sandboxes/${encodeURIComponent(this.sandboxId)}/exec`,
        { command: fullCmd, timeout_secs: timeoutSecs },
        options?.signal,
      );
      const stdout = res.daemon?.clean_stdout ?? res.clean_stdout ?? res.daemon?.stdout ?? res.stdout ?? "";
      const stderr = res.daemon?.stderr ?? res.stderr ?? "";
      const exitCode = res.daemon?.exit_code ?? res.exit_code ?? 0;
      return {
        exitCode,
        stdout,
        stderr,
        ...(res.error ? { error: res.error } : {}),
      };
    },
  };

  readonly files = {
    makeDir: async (dirPath: string): Promise<boolean> => {
      const r = await this.commands.run(`mkdir -p -- ${shellQuote(dirPath)}`);
      if (r.exitCode !== 0) {
        throw new Error(r.stderr.trim() || `mkdir failed for ${dirPath}`);
      }
      return true;
    },

    list: async (
      dirPath: string,
      options?: { signal?: AbortSignal },
    ): Promise<EntryInfo[]> => {
      // POSIX/BusyBox-portable listing (Alpine BusyBox find lacks -printf)
      const r = await this.commands.run(
        `ls -1Ap -- ${shellQuote(dirPath)}`,
        { signal: options?.signal },
      );
      if (r.exitCode !== 0) {
        throw new Error(r.stderr.trim() || `cannot list ${dirPath}`);
      }
      const names = r.stdout
        .split(/\r?\n/)
        .map((line) => line.trim())
        .filter((line) => line.length > 0 && line !== "." && line !== "..");
      const entries: EntryInfo[] = [];
      for (const rawName of names) {
        const isDir = rawName.endsWith("/");
        const name = isDir ? rawName.slice(0, -1) : rawName;
        entries.push({
          name,
          type: isDir ? "dir" : "file",
          size: 0,
          mode: isDir ? 0o755 : 0o644,
        });
      }
      return entries;
    },

    getInfo: async (
      filePath: string,
      options?: { signal?: AbortSignal },
    ): Promise<EntryInfo> => {
      const r = await this.commands.run(
        `if [ -d ${shellQuote(filePath)} ]; then T=dir; else T=file; fi; stat -L -c "%s %a $T" -- ${shellQuote(filePath)}`,
        { signal: options?.signal },
      );
      if (r.exitCode !== 0) {
        throw new Error(r.stderr.trim() || `no such file: ${filePath}`);
      }
      const tokens = r.stdout.trim().split(/\s+/);
      const size = Number(tokens[0] ?? "0");
      const mode = Number.parseInt(tokens[1] ?? "644", 8);
      const type = tokens[2] === "dir" ? "dir" : "file";
      const name = filePath.split("/").filter(Boolean).at(-1) ?? filePath;
      return { name, type, size, mode };
    },

    read: async (
      filePath: string,
      options?: { format?: "bytes"; signal?: AbortSignal },
    ): Promise<Uint8Array> => {
      const r = await this.commands.run(
        `base64 ${shellQuote(filePath)}`,
        { signal: options?.signal },
      );
      if (r.exitCode !== 0) {
        throw new Error(r.stderr.trim() || `cannot read ${filePath}`);
      }
      return fromBase64(r.stdout);
    },

    write: async (
      entries: Array<{ path: string; data: ArrayBuffer | Uint8Array }>,
      options?: { signal?: AbortSignal },
    ): Promise<void> => {
      for (const item of entries) {
        const bytes =
          item.data instanceof Uint8Array
            ? item.data
            : new Uint8Array(item.data);
        const b64 = toBase64(bytes);
        const parent = item.path.includes("/")
          ? item.path.slice(0, item.path.lastIndexOf("/")) || "/"
          : ".";
        const r = await this.commands.run(
          `mkdir -p -- ${shellQuote(parent)} && printf '%s' ${shellQuote(b64)} | base64 -d > ${shellQuote(item.path)}`,
          { signal: options?.signal },
        );
        if (r.exitCode !== 0) {
          throw new Error(r.stderr.trim() || `cannot write ${item.path}`);
        }
      }
    },
  };
}

/**
 * Create a Rakazo-compatible `RemoteDesktopSdk` backed by ChronoVM bare-metal
 * Linux 6.12 KVM microVMs.
 */
export function createChronoVMRakazoSdk(
  config: ChronoVMRakazoConfig = {},
): RemoteDesktopSdk {
  const baseUrl = config.baseUrl ?? readEnv("CHRONOVM_BASE_URL") ?? "https://chronovm.com";
  const defaultTemplate = config.defaultTemplate ?? "base";
  const defaultVcpus = config.defaultVcpus ?? 2;
  const defaultMemMib = config.defaultMemMib ?? 2048;
  const fetchImpl = config.fetchImpl ?? globalThis.fetch.bind(globalThis);

  function transportFor(options?: RemoteDesktopCreateOptions): ChronoVMTransport {
    const key = options?.apiKey ?? config.apiKey ?? readEnv("CHRONOVM_API_KEY");
    if (!key) {
      throw new Error(
        "CHRONOVM_API_KEY is required (get a $5 free starter key at https://chronovm.com/studio?tab=billing&mode=register)",
      );
    }
    return new ChronoVMTransport(baseUrl, key, fetchImpl);
  }

  return {
    async create(
      template: string,
      options?: RemoteDesktopCreateOptions,
      size?: ComputerSize,
    ): Promise<RemoteDesktop> {
      const transport = transportFor(options);
      const res = sizeToResources(size, defaultVcpus, defaultMemMib);
      const body: Record<string, unknown> = {
        template: template && template.trim() ? template : defaultTemplate,
        vcpus: res.vcpus,
        mem_mib: res.mem_mib,
      };
      if (options?.timeoutMs !== undefined) {
        body.auto_sleep_secs = Math.max(10, Math.min(86400, Math.ceil(options.timeoutMs / 1000)));
      }
      const created = await transport.request<ChronoVMSandboxRecord>(
        "POST",
        "/edge/v1/sandboxes",
        body,
      );
      const id = created.vm_id ?? created.sandbox_id ?? created.id;
      if (!id) {
        throw new Error(`ChronoVM create response missing vm_id: ${JSON.stringify(created)}`);
      }
      return new ChronoVMRemoteDesktop(id, transport, res.vcpus);
    },

    async connect(
      id: string,
      options?: RemoteDesktopCreateOptions,
      size?: ComputerSize,
    ): Promise<RemoteDesktop> {
      const transport = transportFor(options);
      const info = await transport.request<ChronoVMSandboxRecord>(
        "GET",
        `/edge/v1/sandboxes/${encodeURIComponent(id)}`,
      );
      const status = (info.status ?? "").toLowerCase();
      // Only invoke /wake when actually sleeping/paused; calling /wake on a running VM returns 502.
      if (status === "sleeping" || status === "paused" || status === "suspended") {
        await transport.request(
          "POST",
          `/edge/v1/sandboxes/${encodeURIComponent(id)}/wake`,
          {},
        );
      }
      if (size) {
        const res = sizeToResources(size, defaultVcpus, defaultMemMib);
        await transport
          .request("POST", `/edge/v1/sandboxes/${encodeURIComponent(id)}/scale`, res)
          .catch(() => undefined);
      }
      return new ChronoVMRemoteDesktop(id, transport, info.vcpus ?? info.daemon?.vcpus);
    },

    async isRunning(
      id: string,
      options?: RemoteDesktopCreateOptions,
    ): Promise<boolean> {
      const transport = transportFor(options);
      try {
        const info = await transport.request<ChronoVMSandboxRecord>(
          "GET",
          `/edge/v1/sandboxes/${encodeURIComponent(id)}`,
        );
        return (info.status ?? "").toLowerCase() === "running";
      } catch {
        return false;
      }
    },

    async pause(
      id: string,
      options?: RemoteDesktopCreateOptions,
    ): Promise<void> {
      const transport = transportFor(options);
      await transport.request(
        "POST",
        `/edge/v1/sandboxes/${encodeURIComponent(id)}/sleep`,
        {},
      );
    },

    async kill(
      id: string,
      options?: RemoteDesktopCreateOptions,
    ): Promise<void> {
      const transport = transportFor(options);
      await transport.request(
        "DELETE",
        `/edge/v1/sandboxes/${encodeURIComponent(id)}`,
      );
    },
  };
}
