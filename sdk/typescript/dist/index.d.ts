/**
 * chronovm — TypeScript / Node 22 SDK for ChronoVM.
 *
 * Zero-dependency ESM: native `fetch` only (Node >= 22). Publish-ready.
 *
 * Surfaces:
 *  - `ChronoVMClient`  — typed client for the control plane (default http://127.0.0.1:8820)
 *  - `Sandbox`         — managed deterministic Linux 6.12 microVM (turns, fs, lsp,
 *                        rollback, resize, hibernate, tunnel auto-resume)
 *  - `Vms`             — low-level /api/vms lifecycle (spawn/exec/fork/stop/pause/resume)
 *  - `Edge`            — multi-tenant Edge API (Tracks A/B/C): sandboxes, scale, sleep/wake,
 *                        ChronoWasm, router, ChronoGate, outbox, receipts, swarms,
 *                        proxy tokens, harnesses, pricing
 *  - `Simulations`     — world-twin simulation suites, LLM judge, trace promotion
 *  - `RLRollout`       — RLVR / GRPO best-of-N parallel rollout engine
 *  - `GpuBridge`       — Blackwell GPU compute bridge (matmul/checkpoint/fork, :8823)
 */
/** Generic JSON object. */
export type Json = Record<string, unknown>;
export interface ChronoVMClientOptions {
    /** ChronoVM control-plane base URL (default `http://127.0.0.1:8820`). */
    baseUrl?: string;
    /** Blackwell GPU bridge base URL (default `http://127.0.0.1:8823`). */
    gpuBaseUrl?: string;
    /** Edge gateway base URL used by `client.edge` (default: `baseUrl` when it targets the Edge gateway, else `http://127.0.0.1:8825`). */
    edgeBaseUrl?: string;
    /** Dedicated bearer token for Edge requests. */
    edgeApiKey?: string;
    /** Extra headers merged into Edge requests only. */
    edgeHeaders?: Record<string, string>;
    /** Per-request timeout in milliseconds (default 120_000). */
    timeoutMs?: number;
    /** Bearer token / API key forwarded as `Authorization: Bearer <key>`. */
    apiKey?: string;
    /** Extra headers merged into every request. */
    headers?: Record<string, string>;
    /** AbortSignal shared across requests (composed per request with timeouts). */
    signal?: AbortSignal;
}
export interface HealthResponse {
    ok: boolean;
    service: string;
    runtime?: string;
    agentvmm_connected?: boolean;
    agentvmm_kernel?: string;
    kvmd_connected?: boolean;
    wasm_bytes?: number;
    wasm_sha256?: string;
    vms?: number;
    checkpoints?: number;
    total_jobs_run?: number;
    schedules?: number;
    webhooks?: number;
    proxy_port?: number;
    [k: string]: unknown;
}
export interface CreateSandboxOptions {
    /** Snapshot template to fork from (default `coding-agent`). */
    template?: string;
    /** Comma-separated egress domain allowlist (`*` = unrestricted). */
    egressAllowlist?: string;
    /** Auto exit-snapshot when the turn budget lapses (default true). */
    autoExitSnapshot?: boolean;
    /** Maximum plan memory in MiB (clamped server-side to 128..65536). */
    maxPlanMiB?: number;
}
export interface CreateSandboxResult {
    ok: boolean;
    vmId: string;
    template: string;
    status: string;
    memMiB: number;
    forkMs: number;
    turn: number;
    ckptId: string;
    merkleRoot: string;
    egressAllowlist: string;
    autoExitSnapshot: boolean;
    [k: string]: unknown;
}
export interface TurnOptions {
    /** Human-readable label recorded on the turn snapshot. */
    label?: string;
    /** Shell command executed inside the microVM. */
    cmd?: string;
}
export interface TurnResult {
    ok: boolean;
    admitted: boolean;
    vmId: string;
    turn: number;
    ckptId: string;
    merkleRoot: string;
    /** Wall-clock ms reported by the VMM for the exec step. */
    wallMs: number;
    /** True when the sandbox transparently auto-resumed from hibernation. */
    autoResumed: boolean;
    stdout: string;
    [k: string]: unknown;
}
export interface RollbackResult {
    ok: boolean;
    vmId: string;
    rolledBackFromTurn: number;
    restoredTurn: number;
    ckptId: string;
    merkleRoot: string;
    /** Atomic rollback latency in ms (RAM + PIDs + CoW ext4). */
    rollbackMs: number;
    statesRestored: string[];
    [k: string]: unknown;
}
export interface ResizeResult {
    ok: boolean;
    vmId: string;
    prevMemMiB: number;
    newMemMiB: number;
    zeroDowntimeHotplug: boolean;
    resizeMs: number;
    vmmReply: Json;
    [k: string]: unknown;
}
export interface HibernateResult {
    ok: boolean;
    vmId: string;
    status: string;
    reason: string;
    exitCkptId: string;
    merkleRoot: string;
    /** Snapshot latency in ms. */
    snapshotMs: number;
    idleCostUsdHr: string;
    [k: string]: unknown;
}
export interface TunnelResult {
    ok: boolean;
    token: string;
    vmId: string;
    port: number;
    expiresTs: number;
    tunnelUrl: string;
    [k: string]: unknown;
}
export interface TunnelFetchResult {
    status: number;
    ok: boolean;
    /** True when the request auto-resumed the VM from $0/hr hibernation. */
    autoResumedFromZeroCost: boolean;
    /** End-to-end wake+serve latency reported by the server, ms. */
    totalMs: number;
    body: unknown;
    [k: string]: unknown;
}
export interface FsOpResult {
    ok: boolean;
    vmId: string;
    op: 'write' | 'read' | 'ls';
    path: string;
    elapsedMs: number;
    output: string;
    [k: string]: unknown;
}
export interface LspAction {
    action: 'symbols' | 'references' | 'diagnostics';
    dir: string;
    symbol?: string;
}
export interface LspResult {
    ok: boolean;
    vmId: string;
    action: string;
    root: string;
    symbol: string;
    lspMs: number;
    results: string;
    [k: string]: unknown;
}
export interface SpawnVmOptions {
    profile?: string;
    warm?: boolean;
    vcpus?: number;
    memMiB?: number;
}
export interface VmInfo {
    vm_id: string;
    run_id?: string;
    parent_vm_id?: string | null;
    branch?: string;
    profile?: string;
    status?: string;
    vcpus?: number;
    mem_mib?: number;
    fork_depth?: number;
    boot_ms?: string;
    head_ckpt_id?: string;
    head_dag_hash?: string;
    step_count?: number;
    child_token?: string;
    [k: string]: unknown;
}
export interface SpawnVmResult {
    ok: boolean;
    vm: VmInfo;
    [k: string]: unknown;
}
export interface ExecCheckpoint {
    ckpt_id?: string;
    merkle_root?: string;
    exit_code?: number;
    step_index?: number;
    tool_output_redacted?: string;
    reasoning?: string;
    [k: string]: unknown;
}
export interface ExecStepResult {
    ok: boolean;
    checkpoint: ExecCheckpoint;
    [k: string]: unknown;
}
export interface SimulationRunOptions {
    suiteId?: string;
    prRef?: string;
    candidateLabel?: string;
    candidateMode?: string;
    candidateCmd?: string;
}
export interface SimulationRunResult {
    ok: boolean;
    suite_id?: string;
    pr_ref?: string;
    candidate_label?: string;
    scenarios_passed?: number;
    scenarios_total?: number;
    wall_ms?: string | number;
    [k: string]: unknown;
}
export interface JudgeResult {
    ok: boolean;
    verdict?: string;
    score?: number;
    rationale?: string;
    model?: string;
    [k: string]: unknown;
}
export interface TwinCreateResult {
    ok: boolean;
    twin_url: string;
    twin: Record<string, unknown>;
    [k: string]: unknown;
}
export interface SynthesizeTwinResult {
    ok: boolean;
    auto_synthesized: boolean;
    custom_routes_count: number;
    twin_url: string;
    twin: Record<string, unknown>;
    [k: string]: unknown;
}
export interface SandboxSimResult {
    ok: boolean;
    vm_id?: string;
    twin_url?: string;
    stdout?: string;
    [k: string]: unknown;
}
export interface RlRolloutOptions {
    taskName?: string;
    template?: string;
    /** Candidate commands joined with `||` (see server docs). */
    cmds?: string[] | string;
    budgetCapMicros?: number;
}
export interface RlBranchResult {
    branch_id: string;
    reward_milli: number;
    elapsed_ms: string;
    merkle_root: string;
    ckpt_id: string;
}
export interface RlRolloutResult {
    ok: boolean;
    rolloutId: string;
    taskName: string;
    kBranches: number;
    winners: number;
    wallMs: number;
    winningBranchId: string;
    winningMerkleRoot: string;
    grpoDpoPairsExported: number;
    chosen: string;
    rejected: string;
    branches: RlBranchResult[];
    [k: string]: unknown;
}
export interface GpuSlotInfo {
    slot_id: string;
    dtype: string;
    size: number;
    compute_ms?: number;
    tflops?: number;
    device_name?: string;
    vram_bytes: number;
}
export interface GpuStatus {
    listen: string;
    pinned_gpu_index: number;
    cuda_device: string;
    device_name: string;
    gpu: {
        index: number;
        name: string;
        bus_id: string;
        vram_total_mib: number;
        vram_used_mib: number;
        vram_free_mib: number;
    };
    active_slots: GpuSlotInfo[];
    checkpoints: Array<{
        ckpt_id: string;
        bytes: number;
        sha256: string;
        ckpt_ms: number;
    }>;
    vram_budget_used_bytes: number;
    vram_budget_bytes: number;
    forbidden_gpu_index: number;
    [k: string]: unknown;
}
export interface MatmulResult {
    slot_id: string;
    size: number;
    dtype: string;
    compute_ms: number;
    tflops: number;
    checksum: string;
    vram_bytes: number;
    device_name: string;
    vram_budget_used_bytes: number;
    vram_budget_bytes: number;
    [k: string]: unknown;
}
export interface GpuCheckpointResult {
    slot_id: string;
    ckpt_id: string;
    ckpt_ms: number;
    bytes: number;
    sha256: string;
    [k: string]: unknown;
}
export interface GpuForkResult {
    from_ckpt: string;
    new_slot_id: string;
    fork_ms: number;
    sha256: string;
    /** Bit-exact restore verification against the checkpoint hash. */
    sha256_match: boolean;
    bytes: number;
    vram_budget_used_bytes: number;
    [k: string]: unknown;
}
export interface EdgeCreateSandboxOptions {
    /** Snapshot template to fork from (default `coding-agent`). */
    template?: string;
    /** Optional client-chosen sandbox id (2..48 chars, lowercase-safe). */
    vmId?: string;
    /** Initial memory in MiB. */
    memMib?: number;
    /** Initial vCPU count. */
    vcpus?: number;
}
export interface EdgeExecOptions {
    /** Shell command executed inside the sandbox. */
    cmd: string;
    /** When provided, identical repeat calls are served from the idempotent cache. */
    idempotencyKey?: string;
    /** Per-exec RPC timeout in seconds (server clamps 1..600, default 120). */
    timeoutSecs?: number;
}
export interface EdgeExecResult {
    ok: boolean;
    vmId: string;
    /** Guest stdout (from the `daemon` envelope). */
    stdout: string;
    /** Raw `daemon` RPC envelope for advanced inspection. */
    daemon: Json;
    [k: string]: unknown;
}
export interface ScaleOptions {
    vcpus?: number;
    memMib?: number;
    netMbps?: number;
    diskIops?: number;
}
export interface ScaleResult {
    ok: boolean;
    vmId: string;
    daemon: Json;
    [k: string]: unknown;
}
export interface SleepResult {
    ok: boolean;
    vmId: string;
    status: string;
    sleepCkptId: string;
    merkleRoot: string;
    sleepMs: number;
    idleComputeCostUsdPerHr: number;
    derivableWakeUrlTemplate: string;
    [k: string]: unknown;
}
export interface WakeResult {
    ok: boolean;
    vmId: string;
    status: string;
    wokenFromCkpt: string;
    wakeMs: number;
    wakeFeeUsd: number;
    daemon: Json;
    [k: string]: unknown;
}
export interface AppUrlResult {
    status: number;
    ok: boolean;
    vmId: string;
    port: number;
    /** True when the Edge gateway auto-waked a sleeping VM from its Merkle checkpoint. */
    autoWoken: boolean;
    wakeMs: number;
    url: string;
    /** Raw guest response body (string) or parsed JSON when JSON served. */
    body: unknown;
    [k: string]: unknown;
}
export interface WasmModuleInfo {
    name: string;
    [k: string]: unknown;
}
export interface WasmModulesResult {
    ok: boolean;
    builtinModules: WasmModuleInfo[];
    [k: string]: unknown;
}
export interface WasmRunOptions {
    module: string;
    args?: unknown[];
    /** JSON input for JSON-isolate modules. */
    input?: unknown;
    fuelLimit?: number;
}
export interface WasmRunResult {
    ok: boolean;
    returnValue?: number;
    tier?: string;
    wallMs: number;
    outputJson?: Json;
    [k: string]: unknown;
}
export interface ExecuteOptions {
    /** Routing tier: `auto`, `wasm`, `kvm`, or `gpu`. */
    tier?: 'auto' | 'wasm' | 'kvm' | 'gpu' | string;
    /** Wasm module name (Tier 0 ChronoWasm route). */
    module?: string;
    args?: unknown[];
    /** Shell command (KVM route). */
    cmd?: string;
    /** Post-conditions evaluated over the result (e.g. return_value_max, must_contain). */
    postConditions?: Json;
    idempotencyKey?: string;
}
export interface ExecuteResult {
    ok: boolean;
    routedTier: string;
    evalPassed: boolean;
    returnValue?: number;
    stdout?: string;
    /** True when the response was served from the idempotency cache. */
    idempotentReplay?: boolean;
    receipt: Json;
    [k: string]: unknown;
}
export interface SwarmTask {
    name: string;
    tier: 'wasm' | 'kvm' | 'gpu' | string;
    module?: string;
    args?: unknown[];
    cmd?: string;
    [k: string]: unknown;
}
export interface SwarmRunOptions {
    mode: 'race' | 'merge' | 'quorum' | string;
    tasks: SwarmTask[];
}
export interface SwarmRunResult {
    ok: boolean;
    passedCount: number;
    dirtyPagesSavedPct: number;
    conflicts: unknown[];
    mergedFiles: string[];
    winner?: string;
    receipt: Json;
    [k: string]: unknown;
}
export interface GatePolicyOptions {
    name: string;
    actionType: string;
    rules?: Json;
}
export interface GatePolicyResult {
    ok: boolean;
    policyId: string;
    name: string;
    [k: string]: unknown;
}
export interface GateProposeOptions {
    actionType: string;
    resourceId?: string;
    params?: Json;
    idempotencyKey?: string;
    /** VM id to Merkle-freeze at $0/hr while awaiting HITL approval. */
    vmId?: string;
}
export interface GateProposeResult {
    ok: boolean;
    verdict: 'ALLOW' | 'DENY' | 'REQUIRE_APPROVAL' | string;
    outboxId?: string;
    approvalId?: string;
    vmMerkleFrozen?: boolean;
    idleComputeCostUsdPerHr?: number;
    receipt?: Json;
    [k: string]: unknown;
}
export interface GateApprovalResult {
    ok: boolean;
    status: string;
    approvalId?: string;
    resumedFromMerkleFreeze?: boolean;
    resumeMs?: number;
    [k: string]: unknown;
}
export interface OutboxDispatchOptions {
    idempotencyKey: string;
    actionType: string;
    resourceId?: string;
    /** Extra payload fields forwarded verbatim (amount, etc.). */
    payload?: Json;
}
export interface OutboxDispatchResult {
    ok: boolean;
    outboxId?: string;
    deduplicated: boolean;
    duplicateSideEffectsPrevented?: boolean;
    state?: string;
    [k: string]: unknown;
}
export interface OutboxReplayResult {
    ok: boolean;
    replayedZeroSideEffects: boolean;
    [k: string]: unknown;
}
export interface OutboxCompensateResult {
    ok: boolean;
    state: string;
    [k: string]: unknown;
}
export interface VerifiableReceipt {
    receiptId: string;
    [k: string]: unknown;
}
export interface VerifyReceiptResult {
    ok: boolean;
    verified: boolean;
    bundleHashValid: boolean;
    signatureValid: boolean;
    [k: string]: unknown;
}
export interface ProxyTokenOptions {
    label: string;
    spendCapMicros?: number;
    /** Comma-separated allowlist of model ids. */
    allowedModels?: string;
}
export interface ProxyTokenResult {
    ok: boolean;
    tokenId: string;
    token: string;
    [k: string]: unknown;
}
export interface ChargeProxyTokenOptions {
    token: string;
    model: string;
    costMicros: number;
}
export interface ChargeProxyTokenResult {
    ok: boolean;
    spentMicros?: number;
    spendCapMicros?: number;
    [k: string]: unknown;
}
export interface RevokeProxyTokenResult {
    ok: boolean;
    tokenId: string;
    status?: string;
    [k: string]: unknown;
}
/** Structured error thrown for non-2xx responses and transport failures. */
export declare class ChronoVMError extends Error {
    readonly status: number;
    readonly url: string;
    readonly body: unknown;
    constructor(message: string, status: number, url: string, body: unknown);
}
/** Admission-control denial (HTTP 403 from the turn endpoint). */
export declare class AdmissionDeniedError extends ChronoVMError {
    readonly reason: string;
    constructor(reason: string, url: string, body: unknown);
}
/** Internal shared transport used by every high-level facade. */
export declare class Http {
    /** ChronoVM control-plane base URL. */
    readonly baseUrl: string;
    /** Blackwell GPU bridge base URL. */
    readonly gpuBaseUrl: string;
    readonly timeoutMs: number;
    private readonly apiKey?;
    private readonly headers;
    private readonly signal?;
    constructor(options?: ChronoVMClientOptions);
    /** @internal Create a derived transport overriding the base URL / credentials (used by {@link ChronoVMClient}'s Edge facade). */
    withOverrides(overrides: {
        baseUrl?: string;
        apiKey?: string;
        headers?: Record<string, string>;
    }): Http;
    request<T>(method: string, url: string, body?: unknown): Promise<{
        status: number;
        data: T;
    }>;
}
/**
 * A managed ChronoVM sandbox: a deterministic Linux 6.12 microVM forked from a
 * Merkle template snapshot, with per-turn checkpointed time travel.
 */
export declare class Sandbox {
    readonly vmId: string;
    readonly template: string;
    readonly merkleRoot: string;
    readonly forkMs: number;
    /** Current turn index (server-authoritative after each operation). */
    turn: number;
    /** Control-plane base URL this sandbox talks to. */
    readonly baseUrl: string;
    private readonly http;
    /** @internal Prefer {@link Vms.createSandbox}. */
    constructor(http: Http, vmId: string, init?: Partial<CreateSandboxResult>);
    /** POST /api/nextgen/sandboxes/&lt;id&gt;/turn */
    turn_(opts?: TurnOptions): Promise<TurnResult>;
    /** POST /api/nextgen/sandboxes/&lt;id&gt;/exec — one admitted turn with idempotency + timeout. */
    exec_(opts: EdgeExecOptions): Promise<EdgeExecResult>;
    /**
     * Execute a command in one admitted turn and return stdout.
     * Throws {@link AdmissionDeniedError} on policy violation (HTTP 403).
     */
    exec(cmd: string, label?: string): Promise<string>;
    /** POST /edge/v1/sandboxes/&lt;id&gt;/scale — live vCPU/RAM/net/disk-IO reallocation. */
    scale(opts?: ScaleOptions): Promise<ScaleResult>;
    /** POST /edge/v1/sandboxes/&lt;id&gt;/sleep — Merkle-checkpoint and park at $0.00/hr. */
    sleep(): Promise<SleepResult>;
    /** POST /edge/v1/sandboxes/&lt;id&gt;/wake — restore from the Merkle sleep checkpoint. */
    wake(): Promise<WakeResult>;
    /** GET /edge/app/&lt;port&gt;-&lt;vmId&gt;/&lt;subpath&gt; — derivable app URL with ~2ms auto-wake. */
    appUrl(port: number, subpath?: string): Promise<AppUrlResult>;
    /** POST /api/nextgen/sandboxes/&lt;id&gt;/rollback */
    rollback(targetTurn: number): Promise<RollbackResult>;
    /** POST /api/nextgen/sandboxes/&lt;id&gt;/resize — live virtio-mem hotplug, zero downtime. */
    resize(targetMiB: number): Promise<ResizeResult>;
    /** POST /api/nextgen/sandboxes/&lt;id&gt;/hibernate — $0.00/hr parked with full RAM preserved. */
    hibernate(): Promise<HibernateResult>;
    /** POST /api/nextgen/sandboxes/&lt;id&gt;/exit-snapshot */
    exitSnapshot(): Promise<HibernateResult>;
    private hibernateOrSnapshot;
    /** POST /api/nextgen/sandboxes/&lt;id&gt;/tunnel — mint a scoped connect token. */
    tunnel(port?: number, ttlSecs?: number): Promise<TunnelResult>;
    /**
     * GET the tunnel path. The server validates the AnTT connect-token guard,
     * auto-resumes a hibernated VM from $0/hr if needed, and serves the guest.
     */
    tunnelFetch(token: string, subpath?: string): Promise<TunnelFetchResult>;
    /** POST /api/nextgen/sandboxes/&lt;id&gt;/fs/write */
    fsWrite(path: string, content: string): Promise<FsOpResult>;
    /** POST /api/nextgen/sandboxes/&lt;id&gt;/fs/read */
    fsRead(path: string): Promise<FsOpResult>;
    /** POST /api/nextgen/sandboxes/&lt;id&gt;/fs/ls */
    fsLs(path?: string): Promise<FsOpResult>;
    private fsOp;
    /** POST /api/nextgen/sandboxes/&lt;id&gt;/lsp — native headless code intelligence. */
    lsp(opts: LspAction): Promise<LspResult>;
}
/** Deterministic world-twin simulation suites, semantic judge, twin factory. */
export declare class Simulations {
    private readonly http;
    /** @internal */
    constructor(http: Http);
    /** GET /api/simulations/overview */
    overview(): Promise<Json>;
    /** POST /api/simulations/run (or /ci-pr with `ciPr: true`) */
    run(opts?: SimulationRunOptions, ciPr?: boolean): Promise<SimulationRunResult>;
    /** POST /api/simulations/judge — local Qwen LLM-as-a-judge (PASS/FAIL rubric). */
    judge(rubric: string, trace: string): Promise<JudgeResult>;
    /** POST /api/simulations/promote-trace */
    promoteTrace(opts?: {
        suiteId?: string;
        name?: string;
        cmd?: string;
        persona?: string;
        expectedSubstring?: string;
    }): Promise<Json>;
    /** POST /api/simulations/synthesize-twin — auto-synthesize a production-trace twin. */
    synthesizeTwin(name?: string, routesSpec?: string): Promise<SynthesizeTwinResult>;
    /** POST /api/simulations/twins — create a named world twin with services. */
    createTwin(name: string, services?: string): Promise<TwinCreateResult>;
    /** POST /api/simulations/twins/&lt;id&gt;/reset */
    resetTwin(twinId: string): Promise<Json>;
    /** POST /api/simulations/sandbox — launch an interactive world-twin sandbox VM. */
    sandbox(opts?: {
        name?: string;
        services?: string;
        cmd?: string;
    }): Promise<SandboxSimResult>;
}
/** RLVR / GRPO best-of-N parallel rollout engine over real microVM branches. */
export declare class RLRollout {
    private readonly http;
    /** @internal */
    constructor(http: Http);
    /** POST /api/nextgen/rl/rollout */
    run(opts?: RlRolloutOptions): Promise<RlRolloutResult>;
}
/** Physical Blackwell GPU compute bridge client (direct :8823 or authenticated TLS Edge /edge/v1/gpu). */
export declare class GpuBridge {
    private readonly http;
    /** @internal */
    constructor(http: Http);
    private gpuPath;
    /** GET /cuda/status (or /edge/v1/gpu/status) */
    status(): Promise<GpuStatus>;
    /** POST /cuda/matmul — real on-device matmul within the VRAM budget. */
    matmul(slotId: string, size: number, dtype?: 'fp16' | 'fp32' | 'bf16'): Promise<MatmulResult>;
    /** POST /cuda/checkpoint — quiesce + hash the device tensor to host memory. */
    checkpoint(slotId: string, ckptId: string): Promise<GpuCheckpointResult>;
    /** POST /cuda/fork — restore a checkpoint bit-exactly onto a new device slot. */
    fork(fromCkpt: string, newSlotId: string): Promise<GpuForkResult>;
    /** POST /cuda/free — release a device slot back to the VRAM budget. */
    free(slotId: string): Promise<Json>;
}
/** Raw deterministic VM lifecycle endpoints. */
export declare class Vms {
    private readonly http;
    /** @internal */
    constructor(http: Http);
    /** POST /api/vms/spawn */
    spawn(opts?: SpawnVmOptions): Promise<SpawnVmResult>;
    /** POST /api/vms/&lt;id&gt;/exec — one unified checkpointed agent step. */
    exec(vmId: string, cmd: string, opts?: {
        reasoning?: string;
        forceTier?: string;
        checkpoint?: boolean;
    }): Promise<ExecStepResult>;
    /** POST /api/vms/&lt;id&gt;/fork — named deterministic branch fork. */
    fork(vmId: string, branch: string, budgetPct?: number): Promise<Json>;
    /** POST /api/vms/&lt;id&gt;/pause — $0/hr HITL pause. */
    pause(vmId: string): Promise<Json>;
    /** POST /api/vms/&lt;id&gt;/resume */
    resume(vmId: string): Promise<Json>;
    /** POST /api/vms/&lt;id&gt;/stop */
    stop(vmId: string): Promise<Json>;
}
/**
 * ChronoVM Edge API surface (http://127.0.0.1:8825 by default): sandbox lifecycle,
 * live scaling, sleep/wake, Tier 0 ChronoWasm, heterogeneous router, ChronoGate
 * HITL, transactional outbox, signed receipts, swarms, and proxy tokens.
 *
 * ```ts
 * const edge = new ChronoVMClient({ baseUrl: 'http://127.0.0.1:8825' }).edge;
 * const sbx = await edge.sandbox('demo', { template: 'coding-agent' });
 * const out = await sbx.exec('uname -sr');
 * await edge.swarmRun({ mode: 'race', tasks: [{ name: 'w', tier: 'wasm', module: 'add', args: [1, 2] }] });
 * ```
 */
export declare class Edge {
    private readonly http;
    /** @internal */
    constructor(http: Http);
    /** GET /edge/health */
    health(): Promise<Json>;
    /** POST /edge/auth/register — self-register an ephemeral org; returns the session token. */
    register(orgId: string, email: string, password: string): Promise<{
        ok: boolean;
        orgId: string;
        sessionToken: string;
    }>;
    /** POST /edge/v1/budget — raise/reset the org spend budget. */
    setBudget(opts?: {
        capMicros?: number;
        resetSpent?: boolean;
    }): Promise<Json>;
    /** POST /edge/v1/sandboxes — fork a sandbox in the org. */
    sandbox(vmId?: string, opts?: EdgeCreateSandboxOptions): Promise<Sandbox>;
    /** POST /edge/v1/sandboxes/&lt;id&gt;/exec — idempotent checkpointed exec. */
    exec(vmId: string, opts: EdgeExecOptions): Promise<EdgeExecResult>;
    /** POST /edge/v1/sandboxes/&lt;id&gt;/scale — live resource reallocation. */
    scale(vmId: string, opts?: ScaleOptions): Promise<ScaleResult>;
    /** POST /edge/v1/sandboxes/&lt;id&gt;/sleep — Merkle-checkpoint and park at $0.00/hr. */
    sleep(vmId: string): Promise<SleepResult>;
    /** POST /edge/v1/sandboxes/&lt;id&gt;/wake — restore from the Merkle sleep checkpoint. */
    wake(vmId: string): Promise<WakeResult>;
    /** GET /edge/app/&lt;port&gt;-&lt;vmId&gt;/&lt;subpath&gt; — derivable URL with ~2ms auto-wake. */
    appUrl(vmId: string, port: number, subpath?: string): Promise<AppUrlResult>;
    /** GET /edge/v1/sandboxes/&lt;id&gt; — inspect status &amp; metadata (FORCE RLS). */
    getSandbox(vmId: string): Promise<Json>;
    /** POST /edge/v1/sandboxes/&lt;id&gt;/stop */
    stop(vmId: string): Promise<Json>;
    /** DELETE /edge/v1/sandboxes/&lt;id&gt; — stop &amp; destroy a sandbox. */
    deleteSandbox(vmId: string): Promise<Json>;
    /** POST /edge/v1/promo/redeem — redeem a Founding Swarm Partner or launch promo code. */
    redeemPromo(code: string): Promise<Json>;
    /** GET /edge/v1/wasm/modules */
    wasmModules(): Promise<WasmModulesResult>;
    /** POST /edge/v1/wasm/run */
    wasmRun(opts: WasmRunOptions): Promise<WasmRunResult>;
    /** GET /edge/v1/wasm/executions */
    wasmExecutions(): Promise<Json>;
    /** POST /edge/v1/execute — unified heterogeneous router (wasm / kvm / gpu). */
    execute(opts?: ExecuteOptions): Promise<ExecuteResult>;
    /** POST /edge/v1/gate/policies */
    createGatePolicy(opts: GatePolicyOptions): Promise<GatePolicyResult>;
    /** GET /edge/v1/gate/policies */
    gatePolicies(): Promise<Json>;
    /** POST /edge/v1/gate/propose — ALLOW / DENY / REQUIRE_APPROVAL ($0-idle HITL freeze). */
    gatePropose(opts: GateProposeOptions): Promise<GateProposeResult>;
    /** POST /edge/v1/gate/approvals/&lt;id&gt;/approve */
    gateApprove(id: string): Promise<GateApprovalResult>;
    /** POST /edge/v1/gate/approvals/&lt;id&gt;/reject */
    gateReject(id: string): Promise<GateApprovalResult>;
    /** GET /edge/v1/gate/approvals */
    gateApprovals(): Promise<Json>;
    /** POST /edge/v1/outbox/dispatch */
    outboxDispatch(opts: OutboxDispatchOptions): Promise<OutboxDispatchResult>;
    /** POST /edge/v1/outbox/replay */
    outboxReplay(key: string): Promise<OutboxReplayResult>;
    /** POST /edge/v1/outbox/&lt;key&gt;/compensate */
    outboxCompensate(key: string): Promise<OutboxCompensateResult>;
    /** GET /edge/v1/outbox */
    outboxList(): Promise<Json>;
    /** GET /edge/v1/verifiable-receipts */
    listVerifiableReceipts(): Promise<VerifiableReceipt[]>;
    /** POST /edge/v1/verifiable-receipts/verify */
    verifyReceipt(receiptId: string): Promise<VerifyReceiptResult>;
    /** POST /edge/v1/swarms/run */
    swarmRun(opts: SwarmRunOptions): Promise<SwarmRunResult>;
    /** GET /edge/v1/swarms */
    swarms(): Promise<Json>;
    /** GET /edge/v1/harnesses — pre-warmed agent templates. */
    harnesses(): Promise<Json>;
    /** GET /edge/v1/pricing */
    pricing(): Promise<Json>;
    /** POST /edge/v1/proxy-tokens */
    createProxyToken(opts: ProxyTokenOptions): Promise<ProxyTokenResult>;
    /** GET /edge/v1/proxy-tokens */
    proxyTokens(): Promise<Json>;
    /** POST /edge/v1/proxy-tokens/charge */
    chargeProxyToken(opts: ChargeProxyTokenOptions): Promise<ChargeProxyTokenResult>;
    /** POST /edge/v1/proxy-tokens/&lt;tokenId&gt;/revoke */
    revokeProxyToken(tokenId: string): Promise<RevokeProxyTokenResult>;
}
/**
 * Top-level ChronoVM client.
 *
 * ```ts
 * import { ChronoVMClient } from 'chronovm';
 *
 * const client = new ChronoVMClient();
 * const sandbox = await client.sandboxes.create({ template: 'coding-agent' });
 * const out = await sandbox.exec('uname -sr');
 * ```
 */
export declare class ChronoVMClient {
    readonly http: Http;
    readonly vms: Vms;
    readonly sandboxes: Sandboxes;
    readonly simulations: Simulations;
    readonly rl: RLRollout;
    readonly gpu: GpuBridge;
    /** Edge gateway facade (Tracks A/B/C production API, default :8825). */
    readonly edge: Edge;
    constructor(options?: ChronoVMClientOptions);
    /** GET /api/health */
    health(): Promise<HealthResponse>;
}
/** Convenience alias. */
export { ChronoVMClient as ChronoVM };
/** Managed-sandbox factory namespace. */
export declare class Sandboxes {
    private readonly http;
    /** @internal */
    constructor(http: Http);
    /** POST /api/nextgen/sandboxes */
    create(opts?: CreateSandboxOptions): Promise<Sandbox>;
    /** Re-attach to an existing managed sandbox by id. */
    attach(vmId: string): Sandbox;
}
export default ChronoVMClient;
export * from './adapters.js';
