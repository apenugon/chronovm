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
/** JSON Schema document for a tool's structured input (Zod `.meta()` shape). */
export type ToolSchema = Record<string, unknown>;
/**
 * Structural subset of LangGraph.js `DynamicStructuredTool` / `BaseTool`
 * compatible with `ToolNode`: a `name`, a `description`, a `schema`
 * (JSON Schema), and an async `invoke`/`_call`-style function returning a
 * string or a structured payload.
 */
export interface LangGraphTool<TInput = Record<string, unknown>, TOutput = unknown> {
    readonly name: string;
    readonly description: string;
    readonly schema: ToolSchema;
    invoke(input: TInput): Promise<TOutput>;
}
export declare class ChronoVMLangGraphError extends Error {
    readonly status: number;
    constructor(message: string, status: number);
}
export declare class ChronoVMLangGraphClient {
    private readonly apiKey;
    private readonly baseUrl;
    private readonly template;
    private readonly vcpus;
    private readonly memoryMb;
    private readonly timeoutMs;
    private readonly fetchFn;
    constructor(config?: ChronoVMLangGraphConfig);
    request(method: string, path: string, body?: Record<string, unknown>): Promise<Record<string, unknown>>;
    private boot;
    createSandbox(template?: string): Promise<CreateSandboxResult>;
    exec(vmId: string, cmd: string, timeoutSecs?: number): Promise<ExecResult>;
    checkpoint(vmId: string): Promise<CheckpointResult>;
    forkFromCheckpoint(checkpointId: string): Promise<string>;
    sleep(vmId: string): Promise<LifecycleResult>;
    wake(vmId: string): Promise<LifecycleResult>;
    /** Delete a microVM; a 404 (already gone) is treated as success for idempotency. */
    deleteSandbox(vmId: string): Promise<LifecycleResult>;
    private deleteAllow404;
}
/**
 * Build the 7 ChronoVM LangGraph.js tool definitions with JSON Schema inputs,
 * structurally compatible with `ToolNode` / `DynamicStructuredTool`
 * (`@langchain/core/tools`). Pass the array straight to
 * `new ToolNode(tools)` or bind it to a `createReactAgent`.
 */
export declare function createChronoVMLangGraphTools(config?: ChronoVMLangGraphConfig): [
    LangGraphTool<{
        readonly template?: string;
    }, CreateSandboxResult>,
    LangGraphTool<{
        readonly vmId: string;
        readonly cmd: string;
        readonly timeoutSecs?: number;
    }, ExecResult>,
    LangGraphTool<{
        readonly vmId: string;
    }, CheckpointResult>,
    LangGraphTool<{
        readonly vmId: string;
        readonly count?: number;
    }, ForkSwarmResult>,
    LangGraphTool<{
        readonly vmId: string;
    }, LifecycleResult>,
    LangGraphTool<{
        readonly vmId: string;
    }, LifecycleResult>,
    LangGraphTool<{
        readonly vmId: string;
    }, LifecycleResult>
];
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
export declare function createSwarmBranchRunner(config?: ChronoVMLangGraphConfig): SwarmBranchRunner;
