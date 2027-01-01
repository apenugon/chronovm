/**
 * Zero-dependency `OpenCoworkAI/open-cowork` `SandboxExecutor` backed by
 * ChronoVM bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.
 *
 * Matches `src/main/sandbox/types.ts` (`initialize`, `executeCommand`,
 * `readFile`, `writeFile`, `listDirectory`, `fileExists`, `deleteFile`,
 * `createDirectory`, `copyFile`, `shutdown`) plus `$0/hr` `pause()`/`resume()`
 * and live Merkle CoW `checkpoint()`. Works on Windows, macOS, and Linux with
 * zero local WSL/Lima/Docker installation.
 */

export interface ExecutionResult {
  success: boolean;
  stdout: string;
  stderr: string;
  exitCode: number;
}

export interface DirectoryEntry {
  name: string;
  isDirectory: boolean;
  size?: number;
}

export interface SandboxConfig {
  workspacePath: string;
  wslWorkspacePath?: string;
  timeout?: number;
  env?: Record<string, string>;
}

export interface SandboxExecutor {
  initialize(config: SandboxConfig): Promise<void>;
  executeCommand(
    command: string,
    cwd?: string,
    env?: Record<string, string>,
    timeoutMs?: number,
  ): Promise<ExecutionResult>;
  readFile(filePath: string): Promise<string>;
  writeFile(filePath: string, content: string): Promise<void>;
  listDirectory(dirPath: string): Promise<DirectoryEntry[]>;
  fileExists(filePath: string): Promise<boolean>;
  deleteFile(filePath: string): Promise<void>;
  createDirectory(dirPath: string): Promise<void>;
  copyFile(src: string, dest: string): Promise<void>;
  shutdown(): Promise<void>;
}

export interface ChronoVMExecutorOptions {
  readonly apiKey?: string;
  readonly baseUrl?: string;
  readonly image?: string;
  readonly template?: string;
  readonly vcpus?: number;
  readonly memMib?: number;
  readonly fetchFn?: typeof fetch;
}

export class ChronoVMExecutorError extends Error {
  readonly status: number;
  constructor(status: number, message: string) {
    super(`ChronoVM API error (${status}): ${message}`);
    this.name = "ChronoVMExecutorError";
    this.status = status;
  }
}

function readEnv(name: string): string | undefined {
  const g = globalThis as { process?: { env?: Record<string, string | undefined> } };
  return g.process?.env?.[name];
}

function shQuote(value: string): string {
  return `'${value.replace(/'/g, "'\\''")}'`;
}

function parentDir(filePath: string): string {
  const idx = filePath.lastIndexOf("/");
  return idx <= 0 ? "/" : filePath.slice(0, idx);
}

function toBase64(bytes: Uint8Array): string {
  let bin = "";
  for (let i = 0; i < bytes.length; i += 1) {
    bin += String.fromCharCode(bytes[i]);
  }
  return btoa(bin);
}

function fromBase64(b64: string): Uint8Array {
  const bin = atob(b64.replace(/\s+/g, ""));
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i += 1) {
    out[i] = bin.charCodeAt(i);
  }
  return out;
}

export class ChronoVMExecutor implements SandboxExecutor {
  private readonly apiKey: string;
  private readonly baseUrl: string;
  private readonly image: string;
  private readonly template?: string;
  private readonly vcpus: number;
  private readonly memMib: number;
  private readonly fetchImpl: typeof fetch;
  private vmId: string | null = null;
  private workspacePath = "/workspace";
  private defaultEnv: Record<string, string> = {};
  private defaultTimeoutMs = 60_000;

  constructor(options: ChronoVMExecutorOptions = {}) {
    const key = options.apiKey ?? readEnv("CHRONOVM_API_KEY") ?? "";
    if (!key) {
      throw new Error(
        "CHRONOVM_API_KEY is required. Claim a free $5 hobby API key at " +
          "https://chronovm.com/studio?tab=billing&mode=register&utm_source=opencowork_sandbox_chronovm",
      );
    }
    this.apiKey = key;
    this.baseUrl = (options.baseUrl ?? readEnv("CHRONOVM_BASE_URL") ?? "https://chronovm.com").replace(/\/+$/, "");
    this.image = options.image ?? "ubuntu-24.04";
    this.template = options.template;
    this.vcpus = Math.max(1, Math.min(32, options.vcpus ?? 4));
    this.memMib = Math.max(256, Math.min(65536, options.memMib ?? 4096));
    this.fetchImpl = options.fetchFn ?? fetch;
  }

  get sandboxId(): string | null {
    return this.vmId;
  }

  private async requestJson(
    method: string,
    path: string,
    body?: Record<string, unknown>,
  ): Promise<Record<string, unknown>> {
    const resp = await this.fetchImpl(`${this.baseUrl}${path}`, {
      method,
      headers: {
        Authorization: `Bearer ${this.apiKey}`,
        "Content-Type": "application/json",
        Accept: "application/json",
        "User-Agent": "opencowork-sandbox-chronovm/0.1.0",
      },
      body: body !== undefined ? JSON.stringify(body) : undefined,
    });
    const text = await resp.text();
    if (!resp.ok) {
      throw new ChronoVMExecutorError(resp.status, text || resp.statusText);
    }
    if (!text) return {};
    const parsed: unknown = JSON.parse(text);
    return parsed && typeof parsed === "object" && !Array.isArray(parsed)
      ? (parsed as Record<string, unknown>)
      : { data: parsed };
  }

  private requireVmId(): string {
    if (!this.vmId) {
      throw new Error("ChronoVMExecutor is not initialized. Call initialize(config) first.");
    }
    return this.vmId;
  }

  async initialize(config: SandboxConfig): Promise<void> {
    if (this.vmId) return;
    this.workspacePath = config.wslWorkspacePath || config.workspacePath || "/workspace";
    this.defaultEnv = { ...(config.env ?? {}) };
    if (config.timeout && config.timeout > 0) {
      this.defaultTimeoutMs = config.timeout;
    }
    const payload: Record<string, unknown> = {
      vcpus: this.vcpus,
      mem_mib: this.memMib,
    };
    if (this.template) {
      payload.template = this.template;
    } else {
      payload.image = this.image;
    }
    const resp = await this.requestJson("POST", "/edge/v1/sandboxes", payload);
    const id = String(resp.vm_id ?? resp.id ?? "");
    if (!id) {
      throw new ChronoVMExecutorError(500, `missing vm_id in response: ${JSON.stringify(resp)}`);
    }
    this.vmId = id;
    await this.createDirectory(this.workspacePath);
  }

  async executeCommand(
    command: string,
    cwd?: string,
    env?: Record<string, string>,
    timeoutMs?: number,
  ): Promise<ExecutionResult> {
    const vmId = this.requireVmId();
    const mergedEnv = { ...this.defaultEnv, ...(env ?? {}) };
    const exportsPrefix = Object.entries(mergedEnv)
      .map(([k, v]) => `export ${k}=${shQuote(v)};`)
      .join(" ");
    const targetCwd = cwd || this.workspacePath;
    const wrapped = `${exportsPrefix} cd ${shQuote(targetCwd)} && ${command}`.trim();
    const timeoutSecs = Math.max(1, Math.ceil((timeoutMs ?? this.defaultTimeoutMs) / 1000));
    const resp = await this.requestJson("POST", `/edge/v1/sandboxes/${vmId}/exec`, {
      command: wrapped,
      timeout_secs: timeoutSecs,
    });
    const rawDaemon = resp.daemon;
    const d =
      rawDaemon && typeof rawDaemon === "object" && !Array.isArray(rawDaemon)
        ? (rawDaemon as Record<string, unknown>)
        : resp;
    const exitCode = typeof d.exit_code === "number" ? d.exit_code : 0;
    return {
      success: exitCode === 0,
      stdout: String(d.clean_stdout ?? d.stdout ?? ""),
      stderr: String(d.stderr ?? ""),
      exitCode,
    };
  }

  async readFile(filePath: string): Promise<string> {
    const res = await this.executeCommand(`base64 -w0 -- ${shQuote(filePath)}`, "/");
    if (!res.success) {
      throw new Error(`readFile('${filePath}') failed: ${res.stderr || `exit ${res.exitCode}`}`);
    }
    return new TextDecoder().decode(fromBase64(res.stdout));
  }

  async writeFile(filePath: string, content: string): Promise<void> {
    const b64 = toBase64(new TextEncoder().encode(content));
    const res = await this.executeCommand(
      `mkdir -p -- ${shQuote(parentDir(filePath))} && printf '%s' ${shQuote(b64)} | base64 -d > ${shQuote(filePath)}`,
      "/",
    );
    if (!res.success) {
      throw new Error(`writeFile('${filePath}') failed: ${res.stderr || `exit ${res.exitCode}`}`);
    }
  }

  async listDirectory(dirPath: string): Promise<DirectoryEntry[]> {
    const script =
      `python3 -c "import json,os,sys; p=sys.argv[1]; ` +
      `print(json.dumps([{'name':e.name,'isDirectory':e.is_dir(follow_symlinks=False),'size':(e.stat(follow_symlinks=False).st_size if e.is_file(follow_symlinks=False) else None)} for e in sorted(os.scandir(p), key=lambda x: x.name)]))" ` +
      shQuote(dirPath);
    const res = await this.executeCommand(script, "/");
    if (!res.success) {
      throw new Error(`listDirectory('${dirPath}') failed: ${res.stderr || `exit ${res.exitCode}`}`);
    }
    const parsed: unknown = JSON.parse(res.stdout.trim() || "[]");
    if (!Array.isArray(parsed)) return [];
    return parsed.map((item) => {
      const rec = item as Record<string, unknown>;
      const entry: DirectoryEntry = {
        name: String(rec.name ?? ""),
        isDirectory: Boolean(rec.isDirectory),
      };
      if (typeof rec.size === "number") {
        entry.size = rec.size;
      }
      return entry;
    });
  }

  async fileExists(filePath: string): Promise<boolean> {
    const res = await this.executeCommand(`test -e ${shQuote(filePath)}`, "/");
    return res.exitCode === 0;
  }

  async deleteFile(filePath: string): Promise<void> {
    const res = await this.executeCommand(`rm -rf -- ${shQuote(filePath)}`, "/");
    if (!res.success) {
      throw new Error(`deleteFile('${filePath}') failed: ${res.stderr || `exit ${res.exitCode}`}`);
    }
  }

  async createDirectory(dirPath: string): Promise<void> {
    const res = await this.executeCommand(`mkdir -p -- ${shQuote(dirPath)}`, "/");
    if (!res.success) {
      throw new Error(`createDirectory('${dirPath}') failed: ${res.stderr || `exit ${res.exitCode}`}`);
    }
  }

  async copyFile(src: string, dest: string): Promise<void> {
    const res = await this.executeCommand(
      `mkdir -p -- ${shQuote(parentDir(dest))} && cp -a -- ${shQuote(src)} ${shQuote(dest)}`,
      "/",
    );
    if (!res.success) {
      throw new Error(`copyFile('${src}', '${dest}') failed: ${res.stderr || `exit ${res.exitCode}`}`);
    }
  }

  /** Pause the microVM at $0/hr compute via ChronoVM `/sleep`. */
  async pause(): Promise<void> {
    const vmId = this.requireVmId();
    await this.requestJson("POST", `/edge/v1/sandboxes/${vmId}/sleep`, {});
  }

  /** Resume a paused microVM with RAM & workspace intact via `/wake`. */
  async resume(): Promise<void> {
    const vmId = this.requireVmId();
    await this.requestJson("POST", `/edge/v1/sandboxes/${vmId}/wake`, {});
  }

  /** Capture a live Merkle CoW checkpoint for instant workspace rollback/branching. */
  async checkpoint(name = "opencowork-ckpt"): Promise<string> {
    const vmId = this.requireVmId();
    const resp = await this.requestJson("POST", `/edge/v1/sandboxes/${vmId}/checkpoint`, { name });
    const rawDaemon = resp.daemon;
    const d =
      rawDaemon && typeof rawDaemon === "object" && !Array.isArray(rawDaemon)
        ? (rawDaemon as Record<string, unknown>)
        : {};
    const ckpt = String(resp.checkpoint_id ?? resp.ckpt_id ?? d.checkpoint_id ?? d.ckpt_id ?? "");
    if (!ckpt) {
      throw new ChronoVMExecutorError(500, `missing checkpoint_id in response: ${JSON.stringify(resp)}`);
    }
    return ckpt;
  }

  async shutdown(): Promise<void> {
    if (!this.vmId) return;
    const id = this.vmId;
    this.vmId = null;
    await this.requestJson("DELETE", `/edge/v1/sandboxes/${id}`);
  }
}
