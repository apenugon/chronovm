/**
 * ChronoVM bare-metal AMD Zen 5 Linux 6.12 KVM microVM implementation of
 * Open Managed Agents' `SandboxPort` (`packages/sandbox/src/ports.ts`).
 */

export interface SandboxPort {
  exec(command: string, timeout?: number): Promise<string>;
  resolveWorkspaceRoot?(): Promise<string>;
  setEnvVars?(envVars: Record<string, string>): Promise<void>;
  registerCommandSecrets?(
    commandPrefix: string,
    secrets: Record<string, string>,
  ): void;
  setOutboundContext?(opts: {
    tenantId: string;
    sessionId: string;
  }): Promise<void>;
  readFile(path: string): Promise<string>;
  readFileBytes?(path: string): Promise<Uint8Array>;
  writeFile(path: string, content: string): Promise<string>;
  writeFileBytes?(path: string, bytes: Uint8Array): Promise<string>;
  destroy?(): Promise<void>;
  renewActivityTimeout?(): Promise<void>;
}

export interface ChronoVMOpenMAConfig {
  apiKey?: string;
  baseUrl?: string;
  template?: string;
  vcpus?: number;
  memMib?: number;
  workspaceRoot?: string;
  vmId?: string;
  fetchImpl?: typeof fetch;
}

const DEFAULT_BASE_URL = "https://chronovm.com";
const DEFAULT_WORKSPACE_ROOT = "/workspace";

function readEnv(key: string): string | undefined {
  const proc = (
    globalThis as { process?: { env?: Record<string, string | undefined> } }
  ).process;
  return proc?.env?.[key];
}

function shellQuote(arg: string): string {
  return `'${arg.replace(/'/g, `'\\''`)}'`;
}

function bytesToBase64(bytes: Uint8Array): string {
  let binary = "";
  for (let i = 0; i < bytes.length; i++) {
    binary += String.fromCharCode(bytes[i]!);
  }
  return btoa(binary);
}

function base64ToBytes(b64: string): Uint8Array {
  const binary = atob(b64);
  const out = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    out[i] = binary.charCodeAt(i);
  }
  return out;
}

interface ExecPayload {
  ok?: boolean;
  daemon?: {
    ok?: boolean;
    clean_stdout?: string;
    stdout?: string;
    stderr?: string;
    exit_code?: number;
  };
}

export class ChronoVMSandboxExecutor implements SandboxPort {
  private readonly baseUrl: string;
  private readonly apiKey: string;
  private readonly template: string;
  private readonly vcpus: number;
  private readonly memMib: number;
  private readonly workspaceRoot: string;
  private readonly fetchImpl: typeof fetch;
  private readonly envVars: Record<string, string> = {};
  private readonly commandSecrets: Array<{
    prefix: string;
    secrets: Record<string, string>;
  }> = [];
  private vmId: string | null;

  constructor(config: ChronoVMOpenMAConfig = {}) {
    this.baseUrl = (
      config.baseUrl ??
      readEnv("CHRONOVM_URL") ??
      DEFAULT_BASE_URL
    ).replace(/\/+$/, "");
    this.apiKey = config.apiKey ?? readEnv("CHRONOVM_API_KEY") ?? "";
    if (!this.apiKey) {
      throw new Error(
        "CHRONOVM_API_KEY is required. Mint a free $5 starter key at " +
          "https://chronovm.com/studio?tab=billing&mode=register&utm_source=openma_chronovm " +
          "or POST https://chronovm.com/edge/v1/agent/trial for a $0.25 trial key.",
      );
    }
    this.template = config.template ?? "base";
    this.vcpus = config.vcpus ?? 2;
    this.memMib = config.memMib ?? 1024;
    this.workspaceRoot = config.workspaceRoot ?? DEFAULT_WORKSPACE_ROOT;
    this.vmId = config.vmId ?? null;
    this.fetchImpl = config.fetchImpl ?? globalThis.fetch;
  }

  get id(): string | null {
    return this.vmId;
  }

  private async request<T>(
    method: string,
    path: string,
    body?: unknown,
  ): Promise<T> {
    const res = await this.fetchImpl(`${this.baseUrl}${path}`, {
      method,
      headers: {
        Authorization: `Bearer ${this.apiKey}`,
        "Content-Type": "application/json",
        "User-Agent": "openma-sandbox-adapter-chronovm/0.1.0",
      },
      body: body !== undefined ? JSON.stringify(body) : undefined,
    });
    if (!res.ok) {
      const detail = await res.text().catch(() => "");
      throw new Error(
        `chronovm: HTTP ${res.status} ${method} ${path}: ${detail}`,
      );
    }
    return (await res.json()) as T;
  }

  private async ensureSandbox(): Promise<string> {
    if (this.vmId !== null) return this.vmId;
    const data = await this.request<{ vm_id?: string; id?: string }>(
      "POST",
      "/edge/v1/sandboxes",
      { template: this.template, vcpus: this.vcpus, mem_mib: this.memMib },
    );
    const id = data.vm_id ?? data.id;
    if (!id) throw new Error("chronovm: create response missing vm_id");
    this.vmId = id;
    return id;
  }

  private resolvePath(p: string): string {
    if (p.startsWith("/")) return p;
    return `${this.workspaceRoot.replace(/\/+$/, "")}/${p}`;
  }

  async resolveWorkspaceRoot(): Promise<string> {
    return this.workspaceRoot;
  }

  async setEnvVars(envVars: Record<string, string>): Promise<void> {
    Object.assign(this.envVars, envVars);
  }

  registerCommandSecrets(
    commandPrefix: string,
    secrets: Record<string, string>,
  ): void {
    this.commandSecrets.push({ prefix: commandPrefix.trim(), secrets });
  }

  async setOutboundContext(): Promise<void> {
    // Outbound network policy is enforced at the ChronoVM VMM virtio-net boundary.
  }

  async renewActivityTimeout(): Promise<void> {
    // ChronoVM microVMs auto-sleep at $0/hr on idle and wake cleanly on demand.
  }

  async pause(): Promise<void> {
    if (this.vmId === null) return;
    await this.request(
      "POST",
      `/edge/v1/sandboxes/${encodeURIComponent(this.vmId)}/sleep`,
      {},
    );
  }

  async resume(): Promise<void> {
    if (this.vmId === null) return;
    const info = await this.request<{ status?: string }>(
      "GET",
      `/edge/v1/sandboxes/${encodeURIComponent(this.vmId)}`,
    );
    const st = String(info.status ?? "").toLowerCase();
    if (st === "sleeping" || st === "paused" || st === "suspended") {
      await this.request(
        "POST",
        `/edge/v1/sandboxes/${encodeURIComponent(this.vmId)}/wake`,
        {},
      );
    }
  }

  async exec(command: string, timeoutMs?: number): Promise<string> {
    const id = await this.ensureSandbox();
    const mergedEnv: Record<string, string> = { ...this.envVars };
    const trimmed = command.trimStart();
    for (const entry of this.commandSecrets) {
      if (
        trimmed === entry.prefix ||
        trimmed.startsWith(`${entry.prefix} `)
      ) {
        Object.assign(mergedEnv, entry.secrets);
      }
    }
    const envPrefix = Object.entries(mergedEnv)
      .map(([k, v]) => `export ${k}=${shellQuote(v)}`)
      .join("; ");
    const inner =
      timeoutMs && timeoutMs > 0
        ? `timeout ${Math.max(1, Math.ceil(timeoutMs / 1000))}s sh -c ${shellQuote(command)}`
        : command;
    const fullCmd = [
      envPrefix,
      `mkdir -p ${shellQuote(this.workspaceRoot)}`,
      `cd ${shellQuote(this.workspaceRoot)}`,
      inner,
    ]
      .filter(Boolean)
      .join(" && ");

    const data = await this.request<ExecPayload>(
      "POST",
      `/edge/v1/sandboxes/${encodeURIComponent(id)}/exec`,
      { cmd: fullCmd },
    );
    const daemon = data.daemon ?? {};
    const ok = Boolean(data.ok) && daemon.ok !== false;
    const stdout = String(daemon.clean_stdout ?? daemon.stdout ?? "");
    const stderr = String(daemon.stderr ?? "");
    if (!ok) {
      const code = Number(daemon.exit_code ?? 1) || 1;
      throw new Error(
        `chronovm: exec exited ${code}: ${stderr || stdout}`,
      );
    }
    return stdout;
  }

  async readFileBytes(path: string): Promise<Uint8Array> {
    const target = this.resolvePath(path);
    const out = await this.exec(`base64 -w 0 ${shellQuote(target)}`);
    return base64ToBytes(out.trim());
  }

  async readFile(path: string): Promise<string> {
    const bytes = await this.readFileBytes(path);
    return new TextDecoder().decode(bytes);
  }

  async writeFileBytes(path: string, bytes: Uint8Array): Promise<string> {
    const target = this.resolvePath(path);
    const b64 = bytesToBase64(bytes);
    await this.exec(
      `mkdir -p "$(dirname ${shellQuote(target)})" && printf %s ${shellQuote(b64)} | base64 -d > ${shellQuote(target)}`,
    );
    return target;
  }

  async writeFile(path: string, content: string): Promise<string> {
    return this.writeFileBytes(path, new TextEncoder().encode(content));
  }

  async destroy(): Promise<void> {
    if (this.vmId === null) return;
    const id = this.vmId;
    this.vmId = null;
    await this.request("DELETE", `/edge/v1/sandboxes/${encodeURIComponent(id)}`);
  }
}

export function createChronoVMSandbox(
  config: ChronoVMOpenMAConfig = {},
): ChronoVMSandboxExecutor {
  return new ChronoVMSandboxExecutor(config);
}
