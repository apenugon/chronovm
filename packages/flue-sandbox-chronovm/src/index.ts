/**
 * Zero-dependency `withastro/flue` `SandboxDriver` adapter backed by
 * ChronoVM bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.
 *
 * Matches `@flue/runtime`'s `SandboxDriver` (`readFile`, `writeFile`, `stat`,
 * `readdir`, `exec`) plus ChronoVM-native `checkpoint()`, `sleep()` ($0/hr idle),
 * `wake()`, and `destroy()`.
 */

export interface FileStat {
  isFile: boolean;
  isDirectory: boolean;
  size: number;
  mtime: Date;
}

export interface ExecOptions {
  cwd?: string;
  env?: Record<string, string>;
  timeoutMs?: number;
}

export interface ExecResult {
  stdout: string;
  stderr: string;
  exitCode: number;
}

export interface SandboxDriver {
  readFile(path: string): Promise<Uint8Array>;
  writeFile(path: string, content: string | Uint8Array): Promise<void>;
  stat(path: string): Promise<FileStat>;
  readdir(path: string): Promise<string[]>;
  exec(command: string, options?: ExecOptions): Promise<ExecResult>;
}

export interface ChronoVMFlueOptions {
  apiKey?: string;
  baseUrl?: string;
  vmId?: string;
  image?: string;
  template?: string;
  vcpus?: number;
  memMib?: number;
  fetchImpl?: typeof fetch;
}

interface EdgeResponse {
  ok?: boolean;
  vm_id?: string;
  sandbox_id?: string;
  id?: string;
  checkpoint_id?: string;
  ckpt_id?: string;
  name?: string;
  stdout?: string;
  stderr?: string;
  exit_code?: number;
  error?: string;
  daemon?: {
    clean_stdout?: string;
    stderr?: string;
    exit_code?: number;
    checkpoint_id?: string;
    ckpt_id?: string;
    ckpt?: string;
  };
}

function shQuote(value: string): string {
  return `'${value.replace(/'/g, "'\\''")}'`;
}

function parentDir(path: string): string {
  const idx = path.lastIndexOf("/");
  if (idx < 0) return ".";
  if (idx === 0) return "/";
  return path.slice(0, idx);
}

function readEnv(name: string): string | undefined {
  const g = globalThis as { process?: { env?: Record<string, string | undefined> } };
  return g.process?.env?.[name];
}

function bytesToBase64(bytes: Uint8Array): string {
  let binary = "";
  for (let i = 0; i < bytes.length; i += 1) {
    binary += String.fromCharCode(bytes[i] ?? 0);
  }
  return btoa(binary);
}

function base64ToBytes(b64: string): Uint8Array {
  const binary = atob(b64);
  const out = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    out[i] = binary.charCodeAt(i);
  }
  return out;
}

export class ChronoVMSandboxDriver implements SandboxDriver {
  private readonly apiKey: string;
  private readonly baseUrl: string;
  private readonly image: string;
  private readonly template?: string;
  private readonly vcpus: number;
  private readonly memMib: number;
  private readonly fetchImpl: typeof fetch;
  private vmId?: string;

  constructor(options: ChronoVMFlueOptions = {}) {
    const key = options.apiKey ?? readEnv("CHRONOVM_API_KEY");
    if (!key) {
      throw new Error(
        "CHRONOVM_API_KEY is required. Claim a free $5 hobby API key at " +
          "https://chronovm.com/studio?tab=billing&mode=register&utm_source=flue_sandbox_chronovm",
      );
    }
    this.apiKey = key;
    this.baseUrl = (options.baseUrl ?? readEnv("CHRONOVM_BASE_URL") ?? "https://chronovm.com").replace(/\/+$/, "");
    this.vmId = options.vmId;
    this.image = options.image ?? "ubuntu-24.04";
    this.template = options.template;
    this.vcpus = Math.max(1, Math.min(32, options.vcpus ?? 4));
    this.memMib = Math.max(256, Math.min(65536, options.memMib ?? 2048));
    this.fetchImpl = options.fetchImpl ?? globalThis.fetch;
  }

  get sandboxId(): string | undefined {
    return this.vmId;
  }

  private async request(method: string, path: string, body?: Record<string, unknown>): Promise<EdgeResponse> {
    const resp = await this.fetchImpl(`${this.baseUrl}${path}`, {
      method,
      headers: {
        Authorization: `Bearer ${this.apiKey}`,
        "Content-Type": "application/json",
        Accept: "application/json",
        "User-Agent": "flue-sandbox-chronovm/0.1.0",
      },
      body: body !== undefined ? JSON.stringify(body) : undefined,
    });
    const text = await resp.text();
    let parsed: EdgeResponse = {};
    if (text.trim().length > 0) {
      try {
        parsed = JSON.parse(text) as EdgeResponse;
      } catch {
        parsed = { error: text };
      }
    }
    if (!resp.ok) {
      throw new Error(`ChronoVM API error (${resp.status}): ${parsed.error ?? text}`);
    }
    return parsed;
  }

  async ensureSandbox(): Promise<string> {
    if (this.vmId) return this.vmId;
    const payload: Record<string, unknown> = {
      vcpus: this.vcpus,
      mem_mib: this.memMib,
    };
    if (this.template) {
      payload.template = this.template;
    } else {
      payload.image = this.image;
    }
    const data = await this.request("POST", "/edge/v1/sandboxes", payload);
    const id = data.vm_id ?? data.sandbox_id ?? data.id;
    if (!id) {
      throw new Error(`ChronoVM create missing vm_id: ${JSON.stringify(data)}`);
    }
    this.vmId = id;
    return id;
  }

  async exec(command: string, options?: ExecOptions): Promise<ExecResult> {
    const id = await this.ensureSandbox();
    const envPrefix = options?.env
      ? Object.entries(options.env)
          .map(([k, v]) => `export ${k}=${shQuote(v)};`)
          .join(" ")
      : "";
    let bodyCmd = envPrefix ? `${envPrefix} ${command}` : command;
    if (options?.timeoutMs !== undefined && options.timeoutMs > 0) {
      const secs = Math.max(1, Math.ceil(options.timeoutMs / 1000));
      bodyCmd = `timeout -s KILL ${secs} sh -lc ${shQuote(bodyCmd)}`;
    }
    const fullCmd = options?.cwd
      ? `mkdir -p ${shQuote(options.cwd)} && cd ${shQuote(options.cwd)} && ${bodyCmd}`
      : bodyCmd;
    const data = await this.request("POST", `/edge/v1/sandboxes/${encodeURIComponent(id)}/exec`, {
      command: fullCmd,
    });
    const stdout = data.daemon?.clean_stdout ?? data.stdout ?? "";
    const stderr = data.daemon?.stderr ?? data.stderr ?? "";
    const exitCode = data.daemon?.exit_code ?? data.exit_code ?? 0;
    return { stdout, stderr, exitCode };
  }

  async readFile(path: string): Promise<Uint8Array> {
    const res = await this.exec(
      `if [ ! -f ${shQuote(path)} ]; then exit 44; fi; base64 -w0 ${shQuote(path)}`,
    );
    if (res.exitCode === 44) {
      throw new Error(`ENOENT: no such file: ${path}`);
    }
    if (res.exitCode !== 0) {
      throw new Error(`Failed to read ${path}: ${res.stderr}`);
    }
    return base64ToBytes(res.stdout.trim());
  }

  async writeFile(path: string, content: string | Uint8Array): Promise<void> {
    const bytes = typeof content === "string" ? new TextEncoder().encode(content) : content;
    const b64 = bytesToBase64(bytes);
    const parent = parentDir(path);
    const res = await this.exec(
      `mkdir -p ${shQuote(parent)} && printf '%s' ${shQuote(b64)} | base64 -d > ${shQuote(path)}`,
    );
    if (res.exitCode !== 0) {
      throw new Error(`Failed to write ${path}: ${res.stderr}`);
    }
  }

  async stat(path: string): Promise<FileStat> {
    const res = await this.exec(
      `if [ ! -e ${shQuote(path)} ]; then exit 44; fi; stat -c '%F|%s|%Y' ${shQuote(path)}`,
    );
    if (res.exitCode === 44) {
      throw new Error(`ENOENT: no such path: ${path}`);
    }
    if (res.exitCode !== 0) {
      throw new Error(`stat failed for ${path}: ${res.stderr}`);
    }
    const [kindRaw = "", sizeRaw = "0", mtimeRaw = "0"] = res.stdout.trim().split("|");
    const isDirectory = kindRaw.toLowerCase().includes("directory");
    return {
      isFile: !isDirectory,
      isDirectory,
      size: Number.parseInt(sizeRaw, 10) || 0,
      mtime: new Date((Number.parseInt(mtimeRaw, 10) || 0) * 1000),
    };
  }

  async readdir(path: string): Promise<string[]> {
    const res = await this.exec(
      `if [ ! -d ${shQuote(path)} ]; then exit 44; fi; ls -1A ${shQuote(path)}`,
    );
    if (res.exitCode === 44) {
      throw new Error(`ENOENT: not a directory: ${path}`);
    }
    if (res.exitCode !== 0) {
      throw new Error(`readdir failed for ${path}: ${res.stderr}`);
    }
    return res.stdout
      .split(/\r?\n/)
      .map((line) => line.trim())
      .filter((line) => line.length > 0);
  }

  async checkpoint(name?: string): Promise<string> {
    const id = await this.ensureSandbox();
    const ckptName = (name ?? `flue-${id}-${Date.now()}`).slice(0, 64);
    const data = await this.request("POST", `/edge/v1/sandboxes/${encodeURIComponent(id)}/checkpoint`, {
      name: ckptName,
    });
    return (
      data.checkpoint_id ??
      data.ckpt_id ??
      data.daemon?.checkpoint_id ??
      data.daemon?.ckpt_id ??
      data.daemon?.ckpt ??
      data.name ??
      ckptName
    );
  }

  async sleep(): Promise<void> {
    const id = await this.ensureSandbox();
    await this.request("POST", `/edge/v1/sandboxes/${encodeURIComponent(id)}/sleep`, {});
  }

  async wake(): Promise<void> {
    const id = await this.ensureSandbox();
    await this.request("POST", `/edge/v1/sandboxes/${encodeURIComponent(id)}/wake`, {});
  }

  async destroy(): Promise<void> {
    if (!this.vmId) return;
    const id = this.vmId;
    this.vmId = undefined;
    try {
      await this.request("DELETE", `/edge/v1/sandboxes/${encodeURIComponent(id)}`);
    } catch (err) {
      if (!(err instanceof Error && err.message.includes("(404)"))) {
        throw err;
      }
    }
  }
}

export function createChronoVMDriver(options: ChronoVMFlueOptions = {}): ChronoVMSandboxDriver {
  return new ChronoVMSandboxDriver(options);
}
