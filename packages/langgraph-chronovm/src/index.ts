/**
 * Zero-dependency, strict TypeScript adapter for **LangGraph.js**
 * (`langchain-ai/langgraphjs`) backed by **ChronoVM** bare-metal AMD Zen 5
 * Linux 6.12 KVM microVMs (Merkle CoW snapshot/fork & $0/hr sleep/wake).
 *
 * Provides:
 *  - `createChronoVMLangGraphTools(config)` — typed tool definitions matching the
 *    LangGraph.js `ToolNode` / `DynamicStructuredTool` structural shape
 *    (`chronovm_create_sandbox`, `chronovm_exec`, `chronovm_checkpoint`,
 *    `chronovm_fork_swarm`, `chronovm_sleep`, `chronovm_wake`,
 *    `chronovm_delete_sandbox`).
 *  - `createSwarmBranchRunner(config)` — a `Send()`-fan-out helper for
 *    LangGraph.js: checkpoints a base VM once, forks N parallel isolated KVM
 *    microVMs, executes branch tasks concurrently, collects typed results, and
 *    cleans up all branches idempotently in a `finally` block.
 *
 * Runtime style: zero third-party dependencies, standard Web APIs only
 * (`fetch`, `TextEncoder`, `TextDecoder`, `btoa`, `atob`) so it runs unchanged
 * on Node 22+, Bun, Deno, and Cloudflare Workers. No Node-only `Buffer`, no
 * untyped globals: `process.env` is read through a structural cast.
 */

// ---------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------

export interface ChronoVMLangGraphConfig {
  /** ChronoVM API key (`cvm_...`). Defaults to `CHRONOVM_API_KEY` env var. */
  readonly apiKey?: string;
  /** ChronoVM Edge base URL. Defaults to `https://chronovm.com`. */
  readonly baseUrl?: string;
  /** Default microVM template (`base`, `coding-agent`, `desktop-agent`, `smp-4vcpu`, `debian-glibc`). Defaults to `base`. */
  readonly template?: string;
  /** Default vCPUs (1..32). Defaults to 1. */
  readonly vcpus?: number;
  /** Default memory in MiB (256..65536). Defaults to 2048. */
  readonly memoryMb?: number;
  /** Default HTTP timeout in ms. Defaults to 30000. */
  readonly timeoutMs?: number;
  /** Optional custom `fetch` implementation (for tests or edge runtimes). */
  readonly fetchImpl?: typeof fetch;
}

// ---------------------------------------------------------------------------
// Typed results (the shapes the tools resolve to)
// ---------------------------------------------------------------------------

export interface CreateSandboxResult {
  readonly ok: true;
  readonly vmId: string;
  readonly template: string;
}

export interface ExecResult {
  readonly ok: boolean;
  readonly vmId: string;
  readonly exitCode: number;
  readonly stdout: string;
  readonly stderr: string;
}

export interface CheckpointResult {
  readonly ok: true;
  readonly vmId: string;
  readonly checkpointId: string;
}

export interface ForkSwarmResult {
  readonly ok: true;
  readonly checkpointId: string;
  readonly vmIds: readonly string[];
}

export interface LifecycleResult {
  readonly ok: true;
  readonly vmId: string;
}

// ---------------------------------------------------------------------------
// LangGraph.js structural tool types (no runtime dependency on @langchain/core)
// ---------------------------------------------------------------------------

/** JSON Schema document for a tool's structured input (Zod `.meta()` shape). */
export type ToolSchema = Record<string, unknown>;

/**
 * Structural subset of LangGraph.js `DynamicStructuredTool` / `BaseTool`
 * compatible with `ToolNode`: a `name`, a `description`, a `schema`
 * (JSON Schema), and an async `invoke`/`_call`-style function returning a
 * string or a structured payload.
 */
export interface LangGraphTool<
  TInput = Record<string, unknown>,
  TOutput = unknown,
> {
  readonly name: string;
  readonly description: string;
  readonly schema: ToolSchema;
  invoke(input: TInput): Promise<TOutput>;
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

export class ChronoVMLangGraphError extends Error {
  public readonly status: number;

  constructor(message: string, status: number) {
    super(message);
    this.name = "ChronoVMLangGraphError";
    this.status = status;
  }
}

// ---------------------------------------------------------------------------
// Internal helpers (Web-standard only)
// ---------------------------------------------------------------------------

function readEnv(name: string): string | undefined {
  const proc = (globalThis as { process?: { env?: Record<string, string | undefined> } }).process;
  return proc?.env?.[name];
}

function encodeBase64(text: string): string {
  const bytes = new TextEncoder().encode(text);
  let bin = "";
  for (let i = 0; i < bytes.length; i++) {
    bin += String.fromCharCode(bytes[i]);
  }
  return btoa(bin);
}

function decodeBase64(b64: string): string {
  const bin = atob(b64.replace(/\s+/g, ""));
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) {
    bytes[i] = bin.charCodeAt(i);
  }
  return new TextDecoder().decode(bytes);
}

function shellQuote(s: string): string {
  return `'${s.replace(/'/g, "'\\''")}'`;
}

/**
 * Strip ChronoVM's trailing `__CMD_DONE__:<code>` sentinel (if present) from
 * stdout, optionally recovering the exit code from it. Mirrors the parsing in
 * the sibling ChronoVM adapter packages.
 */
function stripCmdDone(
  stdout: string,
  exitCode: number | undefined,
): { stdout: string; exitCode: number } {
  const match = stdout.match(/(?:^|\r?\n)__CMD_DONE__:(-?\d+)\r?\n?$/);
  if (!match) return { stdout, exitCode: exitCode ?? 0 };
  const code = Number.parseInt(match[1], 10);
  let cleaned = stdout.slice(0, match.index);
  if (stdout.endsWith("\n") && cleaned.length > 0 && !cleaned.endsWith("\n")) {
    cleaned += "\n";
  }
  return { stdout: cleaned, exitCode: exitCode ?? (Number.isFinite(code) ? code : 0) };
}

// ---------------------------------------------------------------------------
// Client (shared by the tools and the swarm branch runner)
// ---------------------------------------------------------------------------

export class ChronoVMLangGraphClient {
  private readonly apiKey: string;
  private readonly baseUrl: string;
  private readonly template: string;
  private readonly vcpus: number;
  private readonly memoryMb: number;
  private readonly timeoutMs: number;
  private readonly fetchFn: typeof fetch;

  constructor(config: ChronoVMLangGraphConfig = {}) {
    this.apiKey = config.apiKey ?? readEnv("CHRONOVM_API_KEY") ?? "";
    this.baseUrl = (config.baseUrl ?? readEnv("CHRONOVM_BASE_URL") ?? "https://chronovm.com").replace(/\/+$/, "");
    this.template = config.template ?? "base";
    this.vcpus = config.vcpus ?? 1;
    this.memoryMb = config.memoryMb ?? 2048;
    this.timeoutMs = config.timeoutMs ?? 30_000;
    this.fetchFn = config.fetchImpl ?? globalThis.fetch;
  }

  async request(
    method: string,
    path: string,
    body?: Record<string, unknown>,
  ): Promise<Record<string, unknown>> {
    if (!this.apiKey) {
      throw new ChronoVMLangGraphError(
        "CHRONOVM_API_KEY is required (free $5 starter key at https://chronovm.com/studio?tab=billing&mode=register)",
        401,
      );
    }
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), this.timeoutMs);
    try {
      const headers: Record<string, string> = {
        Authorization: `Bearer ${this.apiKey}`,
        Accept: "application/json",
      };
      const init: RequestInit = { method, headers, signal: controller.signal };
      if (body !== undefined) {
        headers["Content-Type"] = "application/json";
        init.body = JSON.stringify(body);
      }
      const res = await this.fetchFn(`${this.baseUrl}${path}`, init);
      const text = await res.text();
      // Never include request bodies or env secrets in error messages.
      if (!res.ok) {
        throw new ChronoVMLangGraphError(`ChronoVM ${method} ${path} failed (${res.status})`, res.status);
      }
      if (!text.trim()) return { ok: true };
      return JSON.parse(text) as Record<string, unknown>;
    } finally {
      clearTimeout(timer);
    }
  }

  private async boot(template: string): Promise<string> {
    const raw = await this.request("POST", "/edge/v1/sandboxes", {
      template,
      vcpus: this.vcpus,
      memory_mb: this.memoryMb,
    });
    const daemon = (raw.daemon ?? {}) as Record<string, unknown>;
    const vmId = String(raw.vm_id ?? raw.id ?? daemon.vm_id ?? "");
    if (!vmId) throw new ChronoVMLangGraphError("ChronoVM create returned empty vm_id", 502);
    return vmId;
  }

  async createSandbox(template?: string): Promise<CreateSandboxResult> {
    const tmpl = template ?? this.template;
    const vmId = await this.boot(tmpl);
    return { ok: true, vmId, template: tmpl };
  }

  async exec(vmId: string, cmd: string, timeoutSecs?: number): Promise<ExecResult> {
    const timeout = Math.max(1, Math.min(600, Math.ceil(timeoutSecs ?? 30)));
    const raw = await this.request("POST", `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/exec`, {
      cmd,
      timeout_secs: timeout,
    });
    const daemon = (raw.daemon ?? {}) as Record<string, unknown>;
    const rawExit =
      typeof daemon.exit_code === "number"
        ? daemon.exit_code
        : typeof raw.exit_code === "number"
          ? Number(raw.exit_code)
          : undefined;
    const rawStdout = String(daemon.clean_stdout ?? daemon.stdout ?? raw.stdout ?? "");
    const stderr = String(daemon.stderr ?? "");
    const { stdout, exitCode } = stripCmdDone(rawStdout, rawExit);
    return { ok: exitCode === 0, vmId, exitCode, stdout, stderr };
  }

  async checkpoint(vmId: string): Promise<CheckpointResult> {
    const raw = await this.request("POST", `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/checkpoint`, {});
    const daemon = (raw.daemon ?? {}) as Record<string, unknown>;
    const checkpointId = String(daemon.ckpt_id ?? raw.checkpoint_id ?? raw.ckpt_id ?? "");
    if (!checkpointId) {
      throw new ChronoVMLangGraphError("ChronoVM checkpoint returned empty ckpt_id", 502);
    }
    return { ok: true, vmId, checkpointId };
  }

  async forkFromCheckpoint(checkpointId: string): Promise<string> {
    return this.boot(checkpointId);
  }

  async sleep(vmId: string): Promise<LifecycleResult> {
    await this.request("POST", `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/sleep`, {});
    return { ok: true, vmId };
  }

  async wake(vmId: string): Promise<LifecycleResult> {
    await this.request("POST", `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/wake`, {});
    return { ok: true, vmId };
  }

  /** Delete a microVM; a 404 (already gone) is treated as success for idempotency. */
  async deleteSandbox(vmId: string): Promise<LifecycleResult> {
    await this.deleteAllow404(vmId);
    return { ok: true, vmId };
  }

  private async deleteAllow404(vmId: string): Promise<void> {
    if (!this.apiKey) {
      throw new ChronoVMLangGraphError(
        "CHRONOVM_API_KEY is required (free $5 starter key at https://chronovm.com/studio?tab=billing&mode=register)",
        401,
      );
    }
    const controller = new AbortController();
    const timer = setTimeout(() => controller.abort(), this.timeoutMs);
    try {
      const res = await this.fetchFn(`${this.baseUrl}/edge/v1/sandboxes/${encodeURIComponent(vmId)}`, {
        method: "DELETE",
        headers: { Authorization: `Bearer ${this.apiKey}`, Accept: "application/json" },
        signal: controller.signal,
      });
      if (!res.ok && res.status !== 404) {
        throw new ChronoVMLangGraphError(
          `ChronoVM DELETE /edge/v1/sandboxes/${vmId} failed (${res.status})`,
          res.status,
        );
      }
    } finally {
      clearTimeout(timer);
    }
  }
}

// ---------------------------------------------------------------------------
// 1. LangGraph.js tool definitions
// ---------------------------------------------------------------------------

/**
 * Build the 7 ChronoVM LangGraph.js tool definitions with JSON Schema inputs,
 * structurally compatible with `ToolNode` / `DynamicStructuredTool`
 * (`@langchain/core/tools`). Pass the array straight to
 * `new ToolNode(tools)` or bind it to a `createReactAgent`.
 */
export function createChronoVMLangGraphTools(
  config: ChronoVMLangGraphConfig = {},
): [
  LangGraphTool<{ readonly template?: string }, CreateSandboxResult>,
  LangGraphTool<{ readonly vmId: string; readonly cmd: string; readonly timeoutSecs?: number }, ExecResult>,
  LangGraphTool<{ readonly vmId: string }, CheckpointResult>,
  LangGraphTool<{ readonly vmId: string; readonly count?: number }, ForkSwarmResult>,
  LangGraphTool<{ readonly vmId: string }, LifecycleResult>,
  LangGraphTool<{ readonly vmId: string }, LifecycleResult>,
  LangGraphTool<{ readonly vmId: string }, LifecycleResult>,
] {
  const client = new ChronoVMLangGraphClient(config);

  const createSandbox: LangGraphTool<{ readonly template?: string }, CreateSandboxResult> = {
    name: "chronovm_create_sandbox",
    description:
      "Boot a persistent hardware-isolated bare-metal AMD Zen 5 Linux 6.12 KVM microVM and return its vmId.",
    schema: {
      type: "object",
      properties: {
        template: {
          type: "string",
          description: "Template name or checkpoint ID (default: base)",
        },
      },
      additionalProperties: false,
    },
    async invoke(input) {
      return client.createSandbox(input.template);
    },
  };

  const exec: LangGraphTool<
    { readonly vmId: string; readonly cmd: string; readonly timeoutSecs?: number },
    ExecResult
  > = {
    name: "chronovm_exec",
    description:
      "Execute a shell command inside a running ChronoVM microVM and return typed exitCode/stdout/stderr.",
    schema: {
      type: "object",
      required: ["vmId", "cmd"],
      properties: {
        vmId: { type: "string" },
        cmd: { type: "string" },
        timeoutSecs: { type: "integer", minimum: 1, maximum: 600 },
      },
      additionalProperties: false,
    },
    async invoke(input) {
      return client.exec(input.vmId, input.cmd, input.timeoutSecs);
    },
  };

  const checkpoint: LangGraphTool<{ readonly vmId: string }, CheckpointResult> = {
    name: "chronovm_checkpoint",
    description:
      "Capture a live Merkle CoW full-RAM + disk checkpoint of a running microVM and return its checkpointId.",
    schema: {
      type: "object",
      required: ["vmId"],
      properties: { vmId: { type: "string" } },
      additionalProperties: false,
    },
    async invoke(input) {
      return client.checkpoint(input.vmId);
    },
  };

  const forkSwarm: LangGraphTool<{ readonly vmId: string; readonly count?: number }, ForkSwarmResult> = {
    name: "chronovm_fork_swarm",
    description:
      "Checkpoint a microVM once, then fork N parallel isolated Merkle CoW KVM microVMs from it for swarm fan-out.",
    schema: {
      type: "object",
      required: ["vmId"],
      properties: {
        vmId: { type: "string" },
        count: { type: "integer", minimum: 1, maximum: 32 },
      },
      additionalProperties: false,
    },
    async invoke(input) {
      const count = Math.max(1, Math.min(32, input.count ?? 1));
      const snap = await client.checkpoint(input.vmId);
      const vmIds: string[] = [];
      for (let i = 0; i < count; i++) {
        vmIds.push(await client.forkFromCheckpoint(snap.checkpointId));
      }
      return { ok: true, checkpointId: snap.checkpointId, vmIds };
    },
  };

  const sleep: LangGraphTool<{ readonly vmId: string }, LifecycleResult> = {
    name: "chronovm_sleep",
    description: "Put a microVM into $0/hr idle sleep, preserving full RAM + disk state for instant wake.",
    schema: {
      type: "object",
      required: ["vmId"],
      properties: { vmId: { type: "string" } },
      additionalProperties: false,
    },
    async invoke(input) {
      return client.sleep(input.vmId);
    },
  };

  const wake: LangGraphTool<{ readonly vmId: string }, LifecycleResult> = {
    name: "chronovm_wake",
    description: "Wake a sleeping microVM back to running state (state fully preserved).",
    schema: {
      type: "object",
      required: ["vmId"],
      properties: { vmId: { type: "string" } },
      additionalProperties: false,
    },
    async invoke(input) {
      return client.wake(input.vmId);
    },
  };

  const deleteSandbox: LangGraphTool<{ readonly vmId: string }, LifecycleResult> = {
    name: "chronovm_delete_sandbox",
    description: "Destroy a microVM and immediately reclaim compute quota (idempotent: 404 is OK).",
    schema: {
      type: "object",
      required: ["vmId"],
      properties: { vmId: { type: "string" } },
      additionalProperties: false,
    },
    async invoke(input) {
      return client.deleteSandbox(input.vmId);
    },
  };

  return [createSandbox, exec, checkpoint, forkSwarm, sleep, wake, deleteSandbox];
}

// ---------------------------------------------------------------------------
// 2. Swarm branch runner (LangGraph.js Send() fan-out helper)
// ---------------------------------------------------------------------------

export interface SwarmBranchTask<TOut> {
  /** Unique branch identifier echoed back on the result. */
  readonly branchId: string;
  /** Shell command (or script) to execute inside the forked microVM. */
  readonly cmd: string;
  /** Optional per-branch timeout in seconds (1..600). */
  readonly timeoutSecs?: number;
  /** Optional per-branch mapper turning the exec result into your typed output. */
  readonly mapResult?: (exec: ExecResult) => TOut;
}

export interface SwarmBranchResult<TOut> {
  readonly branchId: string;
  readonly vmId: string;
  readonly exec: ExecResult;
  readonly output: TOut;
}

export interface SwarmRunOptions<TOut> {
  /** Base microVM to checkpoint once and fork from. */
  readonly baseVmId: string;
  /** Branch tasks to run in parallel, one forked microVM each. */
  readonly branches: ReadonlyArray<SwarmBranchTask<TOut>>;
  /** Whether to delete the forked branch microVMs in `finally`. Defaults to true. */
  readonly cleanup?: boolean;
}

export interface SwarmBranchRunner {
  run<TOut>(options: SwarmRunOptions<TOut>): Promise<SwarmBranchResult<TOut>[]>;
}

/**
 * Build a LangGraph.js `Send()`-fan-out helper: checkpoints the base VM once,
 * forks N parallel isolated KVM microVMs concurrently (Merkle CoW, ~ms),
 * executes each branch task concurrently, collects typed results, and deletes
 * all forked branch microVMs idempotently in a `finally` block.
 *
 * Typical LangGraph.js usage with `Send`:
 *
 * ```ts
 * const runner = createSwarmBranchRunner({ apiKey: process.env.CHRONOVM_API_KEY });
 *
 * function fanOut(state: SwarmState) {
 *   return state.tasks.map((t) => new Send("branch", t));
 * }
 *
 * async function branchNode(_: unknown, send: unknown) {
 *   const results = await runner.run({ baseVmId: state.vmId, branches: [...] });
 *   return { results };
 * }
 * ```
 */
export function createSwarmBranchRunner(config: ChronoVMLangGraphConfig = {}): SwarmBranchRunner {
  const client = new ChronoVMLangGraphClient(config);

  return {
    async run<TOut>(options: SwarmRunOptions<TOut>): Promise<SwarmBranchResult<TOut>[]> {
      const { baseVmId, branches } = options;
      const cleanup = options.cleanup ?? true;
      if (branches.length === 0) return [];

      // 1. One checkpoint of the base VM, forked N times concurrently.
      const snap = await client.checkpoint(baseVmId);
      const forkResults = await Promise.allSettled(
        branches.map(() => client.forkFromCheckpoint(snap.checkpointId)),
      );

      const branchVmIds: string[] = branches.map(() => "");
      for (const [i, r] of forkResults.entries()) {
        if (r.status === "fulfilled") branchVmIds[i] = r.value;
      }

      // 2. Execute each branch concurrently; capture per-branch failures.
      try {
        const settled = await Promise.allSettled(
          branches.map(async (task, i): Promise<SwarmBranchResult<TOut>> => {
            const vmId = branchVmIds[i];
            if (!vmId) {
              throw new ChronoVMLangGraphError(`fork for branch ${task.branchId} failed`, 502);
            }
            const exec = await client.exec(vmId, task.cmd, task.timeoutSecs);
            const output = task.mapResult ? task.mapResult(exec) : (exec.stdout as unknown as TOut);
            return { branchId: task.branchId, vmId, exec, output };
          }),
        );

        const results: SwarmBranchResult<TOut>[] = [];
        const errors: Error[] = [];
        for (const r of settled) {
          if (r.status === "fulfilled") results.push(r.value);
          else errors.push(r.reason instanceof Error ? r.reason : new Error(String(r.reason)));
        }
        if (errors.length > 0) {
          throw new ChronoVMLangGraphError(
            `${errors.length}/${branches.length} swarm branches failed: ${errors.map((e) => e.message).join("; ")}`,
            500,
          );
        }
        return results;
      } finally {
        // 3. Idempotent cleanup of every successfully forked branch VM.
        if (cleanup) {
          await Promise.allSettled(
            branchVmIds.filter((id) => id !== "").map((id) => client.deleteSandbox(id)),
          );
        }
      }
    },
  };
}