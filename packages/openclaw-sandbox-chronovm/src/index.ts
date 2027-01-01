/**
 * Zero-dependency OpenClaw SandboxBackend plugin backed by ChronoVM bare-metal KVM microVMs.
 *
 * Implements OpenClaw's `SandboxBackendHandle`, `SandboxBackendManager`, and
 * `RegisteredSandboxBackend` contract (`openclaw/plugin-sdk/sandbox`) using Node 20+ native
 * `fetch` with zero third-party runtime dependencies.
 */

export const CHRONOVM_SANDBOX_BACKEND_ID = "chronovm" as const;

export interface ChronoVMPluginConfig {
  apiKey?: string;
  apiUrl?: string;
  image?: string;
  vcpus?: number;
  memoryMb?: number;
  workdir?: string;
  timeoutMs?: number;
}

export interface SandboxBackendCommandParams {
  script: string;
  args?: string[];
  stdin?: Uint8Array | string;
  allowFailure?: boolean;
  signal?: AbortSignal;
}

export interface SandboxBackendCommandResult {
  stdout: Uint8Array;
  stderr: Uint8Array;
  code: number;
}

export interface SandboxBackendExecSpec {
  argv: string[];
  env: Record<string, string | undefined>;
  cwd?: string;
  stdinMode: "pipe-open" | "pipe-closed";
}

export interface SandboxBackendHandle {
  id: string;
  runtimeId: string;
  runtimeLabel: string;
  workdir: string;
  env?: Record<string, string>;
  workdirValidation?: "host" | "backend";
  capabilities?: {
    browser?: boolean;
    readOnlyResourceMounts?: boolean;
  };
  buildExecSpec(params: {
    command: string;
    argv?: readonly string[];
    workdir?: string;
    env: Record<string, string>;
    usePty: boolean;
    stdin?: boolean;
  }): Promise<SandboxBackendExecSpec>;
  runShellCommand(params: SandboxBackendCommandParams): Promise<SandboxBackendCommandResult>;
  checkpoint(): Promise<string>;
  sleep(): Promise<void>;
  wake(): Promise<void>;
  destroy(): Promise<void>;
}

export interface SandboxRegistryEntry {
  containerName?: string;
  runtimeId?: string;
  backendId?: string;
}

export interface SandboxBackendRuntimeInfo {
  running: boolean;
  actualConfigLabel?: string;
  configLabelMatch: boolean;
}

export interface SandboxBackendManager {
  describeRuntime(params: {
    entry: SandboxRegistryEntry;
    config?: unknown;
    agentId?: string;
  }): Promise<SandboxBackendRuntimeInfo>;
  removeRuntime(params: {
    entry: SandboxRegistryEntry;
    config?: unknown;
    agentId?: string;
  }): Promise<void>;
}

export interface CreateSandboxBackendParams {
  sessionKey?: string;
  scopeKey?: string;
  runtimeId?: string;
  workspaceDir?: string;
  agentWorkspaceDir?: string;
  cfg?: Record<string, unknown>;
}

export interface RegisteredSandboxBackend {
  factory: (params: CreateSandboxBackendParams) => Promise<SandboxBackendHandle>;
  manager: SandboxBackendManager;
  resolveWorkdir: (params: CreateSandboxBackendParams) => string;
  capabilities: {
    readOnlyResourceMounts: boolean;
  };
}

export class ChronoVMOpenClawError extends Error {
  readonly status: number;
  constructor(status: number, message: string) {
    super(message);
    this.name = "ChronoVMOpenClawError";
    this.status = status;
  }
}

function shellQuote(arg: string): string {
  return `'${arg.replace(/'/g, "'\\''")}'`;
}

function resolveApiKey(cfg: ChronoVMPluginConfig): string {
  const env = (globalThis as { process?: { env?: Record<string, string | undefined> } }).process?.env;
  const key = (cfg.apiKey ?? env?.CHRONOVM_API_KEY ?? "").trim();
  if (!key) {
    throw new ChronoVMOpenClawError(
      401,
      "CHRONOVM_API_KEY is required. Claim a free $5 starter key at https://chronovm.com/studio?tab=billing&mode=register&utm_source=openclaw_plugin",
    );
  }
  return key;
}

const utf8Encoder = new TextEncoder();
const utf8Decoder = new TextDecoder();

function bytesToBase64(bytes: Uint8Array): string {
  let binary = "";
  for (let i = 0; i < bytes.length; i++) {
    binary += String.fromCharCode(bytes[i]);
  }
  return btoa(binary);
}

async function edgeRequest(
  cfg: ChronoVMPluginConfig,
  method: string,
  path: string,
  body?: Record<string, unknown>,
  signal?: AbortSignal,
): Promise<Record<string, unknown>> {
  const base = (cfg.apiUrl ?? "https://chronovm.com").replace(/\/+$/, "");
  const headers: Record<string, string> = {
    Authorization: `Bearer ${resolveApiKey(cfg)}`,
    Accept: "application/json",
    "User-Agent": "openclaw-sandbox-chronovm/0.1.0",
  };
  let payload: string | undefined;
  if (body !== undefined) {
    headers["Content-Type"] = "application/json";
    payload = JSON.stringify(body);
  }
  const timeoutSignal = AbortSignal.timeout(cfg.timeoutMs ?? 60_000);
  const combinedSignal = signal ? AbortSignal.any([signal, timeoutSignal]) : timeoutSignal;
  const resp = await fetch(`${base}${path}`, {
    method,
    headers,
    body: payload,
    signal: combinedSignal,
  });
  const text = await resp.text();
  if (!resp.ok) {
    throw new ChronoVMOpenClawError(
      resp.status,
      `ChronoVM HTTP ${resp.status} on ${method} ${path}: ${text.slice(0, 400)}`,
    );
  }
  if (!text.trim()) {
    return {};
  }
  const parsed: unknown = JSON.parse(text);
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) {
    throw new ChronoVMOpenClawError(502, `Unexpected non-object JSON from ${path}`);
  }
  return parsed as Record<string, unknown>;
}

function extractVmId(payload: Record<string, unknown>): string {
  for (const k of ["vm_id", "sandbox_id", "id"]) {
    const v = payload[k];
    if (typeof v === "string" && v.trim()) {
      return v.trim();
    }
  }
  throw new ChronoVMOpenClawError(502, `ChronoVM response missing vm_id: ${JSON.stringify(payload)}`);
}

function extractCheckpointId(payload: Record<string, unknown>): string {
  const daemon =
    typeof payload.daemon === "object" && payload.daemon !== null
      ? (payload.daemon as Record<string, unknown>)
      : undefined;
  for (const src of daemon ? [payload, daemon] : [payload]) {
    for (const k of ["checkpoint_id", "ckpt_id", "snapshot_id", "id"]) {
      const v = src[k];
      if (typeof v === "string" && v.trim()) {
        return v.trim();
      }
    }
  }
  throw new ChronoVMOpenClawError(
    502,
    `ChronoVM response missing checkpoint_id: ${JSON.stringify(payload)}`,
  );
}

function extractExecResult(payload: Record<string, unknown>): SandboxBackendCommandResult {
  const daemon =
    typeof payload.daemon === "object" && payload.daemon !== null
      ? (payload.daemon as Record<string, unknown>)
      : undefined;
  const src = daemon ?? payload;
  const rawCode = src.exit_code ?? payload.exit_code;
  if (typeof rawCode !== "number" || !Number.isInteger(rawCode)) {
    throw new ChronoVMOpenClawError(
      502,
      `ChronoVM exec response missing integer exit_code: ${JSON.stringify(payload)}`,
    );
  }
  const stdoutStr =
    typeof src.clean_stdout === "string"
      ? src.clean_stdout
      : typeof src.stdout === "string"
        ? src.stdout
        : "";
  const stderrStr = typeof src.stderr === "string" ? src.stderr : "";
  return {
    stdout: utf8Encoder.encode(stdoutStr),
    stderr: utf8Encoder.encode(stderrStr),
    code: rawCode,
  };
}

export function createChronoVMSandboxBackendFactory(
  pluginConfig: ChronoVMPluginConfig = {},
): (params: CreateSandboxBackendParams) => Promise<SandboxBackendHandle> {
  const workdir = pluginConfig.workdir ?? "/workspace";

  return async (params: CreateSandboxBackendParams): Promise<SandboxBackendHandle> => {
    const existingId = params.runtimeId?.trim();
    const vmId = existingId
      ? existingId
      : extractVmId(
          await edgeRequest(pluginConfig, "POST", "/edge/v1/sandboxes", {
            image: pluginConfig.image ?? "ubuntu:24.04",
            vcpus: pluginConfig.vcpus ?? 2,
            memory_mb: pluginConfig.memoryMb ?? 512,
          }),
        );

    const handle: SandboxBackendHandle = {
      id: CHRONOVM_SANDBOX_BACKEND_ID,
      runtimeId: vmId,
      runtimeLabel: `chronovm:${vmId}`,
      workdir,
      workdirValidation: "backend",
      capabilities: {
        browser: false,
        readOnlyResourceMounts: false,
      },

      async buildExecSpec(execParams): Promise<SandboxBackendExecSpec> {
        const targetDir = execParams.workdir ?? workdir;
        const envLines = Object.entries(execParams.env ?? {})
          .map(([k, v]) => `export ${k}=${shellQuote(v)}`)
          .join("\n");
        const cmd =
          execParams.argv && execParams.argv.length > 0
            ? execParams.argv.map(shellQuote).join(" ")
            : execParams.command;
        const fullScript = [
          `cd ${shellQuote(targetDir)} || exit $?`,
          ...(envLines ? [envLines] : []),
          cmd,
        ].join("\n");
        return {
          argv: ["sh", "-lc", fullScript],
          env: { ...execParams.env, CHRONOVM_SANDBOX_ID: vmId },
          cwd: targetDir,
          stdinMode: execParams.stdin ? "pipe-open" : "pipe-closed",
        };
      },

      async runShellCommand(cmdParams): Promise<SandboxBackendCommandResult> {
        let script = cmdParams.script;
        if (cmdParams.args && cmdParams.args.length > 0) {
          const positional = cmdParams.args.map(shellQuote).join(" ");
          script = `set -- ${positional}\n${script}`;
        }
        if (cmdParams.stdin !== undefined) {
          const bytes =
            typeof cmdParams.stdin === "string" ? utf8Encoder.encode(cmdParams.stdin) : cmdParams.stdin;
          const b64 = bytesToBase64(bytes);
          script = `printf '%s' ${shellQuote(b64)} | base64 -d | sh -lc ${shellQuote(script)}`;
        }
        const payload = await edgeRequest(
          pluginConfig,
          "POST",
          `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/exec`,
          { command: script },
          cmdParams.signal,
        );
        const result = extractExecResult(payload);
        if (!cmdParams.allowFailure && result.code !== 0) {
          throw new ChronoVMOpenClawError(
            500,
            `ChronoVM command exited with code ${result.code}: ${utf8Decoder.decode(result.stderr)}`,
          );
        }
        return result;
      },

      async checkpoint(): Promise<string> {
        const payload = await edgeRequest(
          pluginConfig,
          "POST",
          `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/checkpoint`,
          {},
        );
        return extractCheckpointId(payload);
      },

      async sleep(): Promise<void> {
        await edgeRequest(
          pluginConfig,
          "POST",
          `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/sleep`,
          {},
        );
      },

      async wake(): Promise<void> {
        await edgeRequest(
          pluginConfig,
          "POST",
          `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/wake`,
          {},
        );
      },

      async destroy(): Promise<void> {
        await edgeRequest(pluginConfig, "DELETE", `/edge/v1/sandboxes/${encodeURIComponent(vmId)}`);
      },
    };

    return handle;
  };
}

export function createChronoVMSandboxBackendManager(
  pluginConfig: ChronoVMPluginConfig = {},
): SandboxBackendManager {
  return {
    async describeRuntime({ entry }): Promise<SandboxBackendRuntimeInfo> {
      const id = (entry.runtimeId ?? entry.containerName ?? "").trim();
      if (!id) {
        return { running: false, configLabelMatch: false };
      }
      try {
        const res = await edgeRequest(
          pluginConfig,
          "GET",
          `/edge/v1/sandboxes/${encodeURIComponent(id)}`,
        );
        const state = String(res.status ?? res.state ?? "running").toLowerCase();
        return {
          running: state !== "stopped" && state !== "deleted" && state !== "terminated",
          actualConfigLabel: CHRONOVM_SANDBOX_BACKEND_ID,
          configLabelMatch: true,
        };
      } catch (err) {
        if (err instanceof ChronoVMOpenClawError && err.status === 404) {
          return { running: false, configLabelMatch: false };
        }
        throw err;
      }
    },

    async removeRuntime({ entry }): Promise<void> {
      const id = (entry.runtimeId ?? entry.containerName ?? "").trim();
      if (!id) {
        return;
      }
      try {
        await edgeRequest(pluginConfig, "DELETE", `/edge/v1/sandboxes/${encodeURIComponent(id)}`);
      } catch (err) {
        if (err instanceof ChronoVMOpenClawError && err.status === 404) {
          return;
        }
        throw err;
      }
    },
  };
}

export function createChronoVMSandboxRegistration(
  pluginConfig: ChronoVMPluginConfig = {},
): RegisteredSandboxBackend {
  const workdir = pluginConfig.workdir ?? "/workspace";
  return {
    factory: createChronoVMSandboxBackendFactory(pluginConfig),
    manager: createChronoVMSandboxBackendManager(pluginConfig),
    resolveWorkdir: () => workdir,
    capabilities: {
      readOnlyResourceMounts: false,
    },
  };
}

export function registerChronoVMOpenClawPlugin(
  registerBackend: (id: string, registration: RegisteredSandboxBackend) => void,
  pluginConfig: ChronoVMPluginConfig = {},
): void {
  registerBackend(CHRONOVM_SANDBOX_BACKEND_ID, createChronoVMSandboxRegistration(pluginConfig));
}

export default {
  id: CHRONOVM_SANDBOX_BACKEND_ID,
  name: "ChronoVM Sandbox",
  description:
    "Bare-metal AMD Zen 5 Linux 6.12 KVM microVM sandbox backend for OpenClaw with sub-20 ms warm boot, Merkle CoW forks, and $0/hr idle sleep.",
  createRegistration: createChronoVMSandboxRegistration,
  register: registerChronoVMOpenClawPlugin,
};
