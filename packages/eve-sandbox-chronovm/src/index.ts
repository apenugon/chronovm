/**
 * Zero-dependency `vercel/eve` (`eve/sandbox/provider`) implementation backed by
 * ChronoVM bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.
 *
 * Implements `SandboxProviderImplementation` (`prepare`, `start`, `resume`,
 * `onSessionIdle`, `onSessionEnd`) and `SandboxConnection` (`spawn`, `readFile`,
 * `writeFiles`, `removePath`, `stop`, plus `extensions.checkpoint()`), using
 * Web-standard `fetch`, `ReadableStream`, and `TextEncoder` (Node 22+, Bun, Deno,
 * Workers — zero runtime dependencies).
 */

export interface SandboxProcess {
  readonly pid?: number;
  readonly stdout: ReadableStream<Uint8Array>;
  readonly stderr: ReadableStream<Uint8Array>;
  wait(): Promise<{ exitCode: number }>;
  kill(): Promise<void>;
}

export interface SandboxWriteFileEntry {
  readonly path: string;
  readonly content: string | Uint8Array;
}

export interface SandboxWriteFilesOptions {
  readonly files: readonly SandboxWriteFileEntry[];
  readonly signal?: AbortSignal;
}

export interface SandboxRemovePathOptions {
  readonly path: string;
  readonly recursive?: boolean;
  readonly force?: boolean;
  readonly signal?: AbortSignal;
}

export interface ChronoVMExtensions {
  checkpoint(name?: string): Promise<string>;
}

export interface SandboxConnection<Extensions extends object = ChronoVMExtensions> {
  readonly workspaceRoot?: string;
  spawn(options: {
    readonly signal?: AbortSignal;
    readonly stdin?: boolean;
    readonly command: string;
    readonly env: Readonly<Record<string, string>>;
    readonly workingDirectory: string;
  }): Promise<SandboxProcess>;
  readFile(options: {
    readonly signal?: AbortSignal;
    readonly path: string;
  }): Promise<Uint8Array | ReadableStream<Uint8Array> | null>;
  writeFiles(options: SandboxWriteFilesOptions): Promise<void>;
  removePath(options: SandboxRemovePathOptions): Promise<void>;
  stop(): Promise<void>;
  readonly extensions?: Extensions;
}

export interface SandboxPrepareContext {
  readonly isEmpty: boolean;
  log(message: string): void;
  populate(connection: SandboxConnection<object>): Promise<void>;
}

export interface SandboxSessionContext {
  readonly session: { readonly id: string };
  readonly kind: "session" | "tool-session";
}

export interface SandboxSessionIdleOptions {
  readonly signal?: AbortSignal;
}

export interface SandboxSessionEndOptions {
  readonly signal?: AbortSignal;
  readonly reason: "completed" | "expired" | "failed" | "deleted";
}

export interface ChronoVMArtifact {
  readonly image: string;
  readonly checkpointId?: string;
}

export interface ChronoVMState {
  readonly vmId: string;
  readonly workspaceRoot: string;
}

export interface ChronoVMOpenOptions {
  readonly image?: string;
  readonly vcpus?: number;
  readonly memMib?: number;
  readonly workspaceRoot?: string;
}

export interface ChronoVMEveProviderOptions {
  readonly apiKey?: string;
  readonly baseUrl?: string;
  readonly image?: string;
  readonly vcpus?: number;
  readonly memMib?: number;
  readonly workspaceRoot?: string;
  readonly fetchFn?: typeof fetch;
}

export class ChronoVMEveError extends Error {
  readonly status: number;
  constructor(status: number, message: string) {
    super(`ChronoVM API error (${status}): ${message}`);
    this.name = "ChronoVMEveError";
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

function streamFromText(text: string): ReadableStream<Uint8Array> {
  const bytes = new TextEncoder().encode(text);
  return new ReadableStream<Uint8Array>({
    start(controller) {
      if (bytes.byteLength > 0) {
        controller.enqueue(bytes);
      }
      controller.close();
    },
  });
}

function parentDir(filePath: string): string {
  const idx = filePath.lastIndexOf("/");
  return idx <= 0 ? "/" : filePath.slice(0, idx);
}

export interface ChronoVMProviderImplementation {
  prepare(ctx: SandboxPrepareContext): Promise<ChronoVMArtifact>;
  start(
    ctx: SandboxSessionContext,
    options: Readonly<ChronoVMOpenOptions> | undefined,
    artifact: Readonly<ChronoVMArtifact>,
  ): Promise<{ readonly connection: SandboxConnection<ChronoVMExtensions>; readonly state: ChronoVMState }>;
  resume(
    ctx: SandboxSessionContext,
    artifact: Readonly<ChronoVMArtifact>,
    state: Readonly<ChronoVMState>,
  ): Promise<SandboxConnection<ChronoVMExtensions>>;
  onSessionIdle(
    ctx: SandboxSessionContext,
    state: Readonly<ChronoVMState>,
    options?: SandboxSessionIdleOptions,
  ): Promise<void>;
  onSessionEnd(
    ctx: SandboxSessionContext,
    state: Readonly<ChronoVMState>,
    options?: SandboxSessionEndOptions,
  ): Promise<void>;
}

/**
 * Create a `vercel/eve` `SandboxProviderImplementation` backed by ChronoVM.
 * Pass the returned object straight to `defineSandboxProvider(createChronoVMProvider(...))`.
 */
export function createChronoVMProvider(
  config: ChronoVMEveProviderOptions = {},
): ChronoVMProviderImplementation {
  const apiKey = config.apiKey ?? readEnv("CHRONOVM_API_KEY") ?? "";
  if (!apiKey) {
    throw new Error(
      "CHRONOVM_API_KEY is required. Claim a free $5 hobby API key at " +
        "https://chronovm.com/studio?tab=billing&mode=register&utm_source=eve_sandbox_chronovm",
    );
  }
  const baseUrl = (config.baseUrl ?? readEnv("CHRONOVM_BASE_URL") ?? "https://chronovm.com").replace(/\/+$/, "");
  const defaultImage = config.image ?? "ubuntu-24.04";
  const defaultVcpus = Math.max(1, Math.min(32, config.vcpus ?? 4));
  const defaultMemMib = Math.max(256, Math.min(65536, config.memMib ?? 4096));
  const defaultWorkspaceRoot = config.workspaceRoot ?? "/workspace";
  const fetchImpl = config.fetchFn ?? fetch;

  async function requestJson(
    method: string,
    path: string,
    body?: Record<string, unknown>,
    signal?: AbortSignal,
  ): Promise<Record<string, unknown>> {
    const resp = await fetchImpl(`${baseUrl}${path}`, {
      method,
      headers: {
        Authorization: `Bearer ${apiKey}`,
        "Content-Type": "application/json",
        Accept: "application/json",
        "User-Agent": "eve-sandbox-chronovm/0.1.0",
      },
      body: body !== undefined ? JSON.stringify(body) : undefined,
      signal,
    });
    const text = await resp.text();
    if (!resp.ok) {
      throw new ChronoVMEveError(resp.status, text || resp.statusText);
    }
    if (!text) return {};
    const parsed: unknown = JSON.parse(text);
    return parsed && typeof parsed === "object" && !Array.isArray(parsed)
      ? (parsed as Record<string, unknown>)
      : { data: parsed };
  }

  async function execRaw(
    vmId: string,
    command: string,
    signal?: AbortSignal,
  ): Promise<{ exitCode: number; stdout: string; stderr: string }> {
    const resp = await requestJson("POST", `/edge/v1/sandboxes/${vmId}/exec`, { command }, signal);
    const rawDaemon = resp.daemon;
    const d =
      rawDaemon && typeof rawDaemon === "object" && !Array.isArray(rawDaemon)
        ? (rawDaemon as Record<string, unknown>)
        : resp;
    return {
      exitCode: typeof d.exit_code === "number" ? d.exit_code : 0,
      stdout: String(d.clean_stdout ?? d.stdout ?? ""),
      stderr: String(d.stderr ?? ""),
    };
  }

  async function createCheckpoint(vmId: string, name: string, signal?: AbortSignal): Promise<string> {
    const resp = await requestJson("POST", `/edge/v1/sandboxes/${vmId}/checkpoint`, { name }, signal);
    const rawDaemon = resp.daemon;
    const d =
      rawDaemon && typeof rawDaemon === "object" && !Array.isArray(rawDaemon)
        ? (rawDaemon as Record<string, unknown>)
        : {};
    const ckpt = String(resp.checkpoint_id ?? resp.ckpt_id ?? d.checkpoint_id ?? d.ckpt_id ?? "");
    if (!ckpt) {
      throw new ChronoVMEveError(500, `missing checkpoint_id in response: ${JSON.stringify(resp)}`);
    }
    return ckpt;
  }

  function makeConnection(vmId: string, workspaceRoot: string): SandboxConnection<ChronoVMExtensions> {
    return {
      workspaceRoot,
      async spawn(options) {
        if (options.stdin) {
          throw new Error("ChronoVM Edge exec does not support interactive stdin streams.");
        }
        const exportsPrefix = Object.entries(options.env)
          .map(([k, v]) => `export ${k}=${shQuote(v)};`)
          .join(" ");
        const cwd = options.workingDirectory || workspaceRoot;
        const inner = `${exportsPrefix} cd ${shQuote(cwd)} && ${options.command}`.trim();
        const result = await execRaw(vmId, `bash -lc ${shQuote(inner)}`, options.signal);
        return {
          stdout: streamFromText(result.stdout),
          stderr: streamFromText(result.stderr),
          async wait() {
            return { exitCode: result.exitCode };
          },
          async kill() {
            // Single-shot exec already completed.
          },
        };
      },

      async readFile(options) {
        const res = await execRaw(
          vmId,
          `if [ ! -e ${shQuote(options.path)} ]; then echo "__CHRONOVM_ENOENT__"; elif [ -d ${shQuote(options.path)} ]; then echo "__CHRONOVM_EISDIR__"; exit 21; else base64 -w0 ${shQuote(options.path)}; fi`,
          options.signal,
        );
        if (res.stdout.trim() === "__CHRONOVM_ENOENT__") {
          return null;
        }
        if (res.stdout.trim() === "__CHRONOVM_EISDIR__" || res.exitCode === 21) {
          throw new Error(`EISDIR: illegal operation on a directory, read '${options.path}'`);
        }
        if (res.exitCode !== 0) {
          throw new Error(`Failed to read '${options.path}': ${res.stderr || `exit ${res.exitCode}`}`);
        }
        return fromBase64(res.stdout);
      },

      async writeFiles(options) {
        if (options.files.length === 0) return;
        const encoder = new TextEncoder();
        const parts: string[] = ["set -e"];
        for (const f of options.files) {
          const bytes = typeof f.content === "string" ? encoder.encode(f.content) : f.content;
          const b64 = toBase64(bytes);
          parts.push(
            `mkdir -p ${shQuote(parentDir(f.path))} && printf '%s' ${shQuote(b64)} | base64 -d > ${shQuote(f.path)}`,
          );
        }
        const res = await execRaw(vmId, parts.join(" && "), options.signal);
        if (res.exitCode !== 0) {
          throw new Error(`writeFiles failed: ${res.stderr || `exit ${res.exitCode}`}`);
        }
      },

      async removePath(options) {
        const flags = `${options.recursive ? "r" : ""}${options.force ? "f" : ""}`;
        const cmd = flags ? `rm -${flags} ${shQuote(options.path)}` : `rm ${shQuote(options.path)}`;
        const res = await execRaw(vmId, cmd, options.signal);
        if (res.exitCode !== 0 && !options.force) {
          throw new Error(`removePath failed for '${options.path}': ${res.stderr || `exit ${res.exitCode}`}`);
        }
      },

      async stop() {
        await requestJson("POST", `/edge/v1/sandboxes/${vmId}/sleep`, {});
      },

      extensions: {
        checkpoint(name = "eve-ckpt") {
          return createCheckpoint(vmId, name);
        },
      },
    };
  }

  return {
    async prepare(ctx) {
      if (ctx.isEmpty) {
        return { image: defaultImage };
      }
      ctx.log(`Booting ChronoVM build microVM (${defaultImage})...`);
      const resp = await requestJson("POST", "/edge/v1/sandboxes", {
        image: defaultImage,
        vcpus: defaultVcpus,
        mem_mib: defaultMemMib,
      });
      const vmId = String(resp.vm_id ?? resp.id ?? "");
      if (!vmId) {
        throw new ChronoVMEveError(500, `missing vm_id in response: ${JSON.stringify(resp)}`);
      }
      try {
        await execRaw(vmId, `mkdir -p ${shQuote(defaultWorkspaceRoot)}`);
        const conn = makeConnection(vmId, defaultWorkspaceRoot);
        await ctx.populate(conn);
        const checkpointId = await createCheckpoint(vmId, "eve-prepared");
        ctx.log(`Captured ChronoVM Merkle CoW checkpoint: ${checkpointId}`);
        return { image: defaultImage, checkpointId };
      } finally {
        await requestJson("DELETE", `/edge/v1/sandboxes/${vmId}`);
      }
    },

    async start(_ctx, options, artifact) {
      const workspaceRoot = options?.workspaceRoot ?? defaultWorkspaceRoot;
      const vcpus = Math.max(1, Math.min(32, options?.vcpus ?? defaultVcpus));
      const memMib = Math.max(256, Math.min(65536, options?.memMib ?? defaultMemMib));
      const payload: Record<string, unknown> = { vcpus, mem_mib: memMib };
      if (artifact.checkpointId) {
        payload.template = artifact.checkpointId;
      } else {
        payload.image = options?.image ?? artifact.image ?? defaultImage;
      }
      const resp = await requestJson("POST", "/edge/v1/sandboxes", payload);
      const vmId = String(resp.vm_id ?? resp.id ?? "");
      if (!vmId) {
        throw new ChronoVMEveError(500, `missing vm_id in response: ${JSON.stringify(resp)}`);
      }
      await execRaw(vmId, `mkdir -p ${shQuote(workspaceRoot)}`);
      return {
        connection: makeConnection(vmId, workspaceRoot),
        state: { vmId, workspaceRoot },
      };
    },

    async resume(_ctx, _artifact, state) {
      await requestJson("POST", `/edge/v1/sandboxes/${state.vmId}/wake`, {});
      return makeConnection(state.vmId, state.workspaceRoot);
    },

    async onSessionIdle(_ctx, state, options) {
      await requestJson("POST", `/edge/v1/sandboxes/${state.vmId}/sleep`, {}, options?.signal);
    },

    async onSessionEnd(_ctx, state, options) {
      await requestJson("DELETE", `/edge/v1/sandboxes/${state.vmId}`, undefined, options?.signal);
    },
  };
}
