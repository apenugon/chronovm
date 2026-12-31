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
// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------
/** Structured error thrown for non-2xx responses and transport failures. */
export class ChronoVMError extends Error {
    status;
    url;
    body;
    constructor(message, status, url, body) {
        super(message);
        this.name = 'ChronoVMError';
        this.status = status;
        this.url = url;
        this.body = body;
    }
}
/** Admission-control denial (HTTP 403 from the turn endpoint). */
export class AdmissionDeniedError extends ChronoVMError {
    reason;
    constructor(reason, url, body) {
        super(`ADMISSION_DENIED: ${reason}`, 403, url, body);
        this.name = 'AdmissionDeniedError';
        this.reason = reason;
    }
}
// ---------------------------------------------------------------------------
// Low-level HTTP transport
// ---------------------------------------------------------------------------
function joinUrl(base, path) {
    if (path.startsWith('http://') || path.startsWith('https://'))
        return path;
    return `${base.replace(/\/+$/, '')}/${path.replace(/^\/+/, '')}`;
}
/** Internal shared transport used by every high-level facade. */
export class Http {
    /** ChronoVM control-plane base URL. */
    baseUrl;
    /** Blackwell GPU bridge base URL. */
    gpuBaseUrl;
    timeoutMs;
    apiKey;
    headers;
    signal;
    constructor(options = {}) {
        this.baseUrl = options.baseUrl ?? process.env['CHRONOVM_URL'] ?? 'http://127.0.0.1:8820';
        this.gpuBaseUrl = options.gpuBaseUrl ?? process.env['CHRONOVM_GPU_URL'] ?? 'http://127.0.0.1:8823';
        this.timeoutMs = options.timeoutMs ?? 120_000;
        this.apiKey = options.apiKey ?? process.env['CHRONOVM_API_KEY'];
        this.headers = { ...(options.headers ?? {}) };
        this.signal = options.signal;
    }
    /** @internal Create a derived transport overriding the base URL / credentials (used by {@link ChronoVMClient}'s Edge facade). */
    withOverrides(overrides) {
        return new Http({
            baseUrl: overrides.baseUrl ?? this.baseUrl,
            gpuBaseUrl: this.gpuBaseUrl,
            timeoutMs: this.timeoutMs,
            apiKey: overrides.apiKey ?? this.apiKey,
            headers: { ...this.headers, ...(overrides.headers ?? {}) },
            signal: this.signal,
        });
    }
    async request(method, url, body) {
        const hdrs = { Accept: 'application/json', 'User-Agent': 'chronovm-ts/0.4.3', ...this.headers };
        if (this.apiKey !== undefined)
            hdrs['Authorization'] = `Bearer ${this.apiKey}`;
        let payload;
        if (body !== undefined) {
            hdrs['Content-Type'] = 'application/json';
            payload = JSON.stringify(body);
        }
        const timeout = AbortSignal.timeout(this.timeoutMs);
        const signal = this.signal ? AbortSignal.any([this.signal, timeout]) : timeout;
        let res;
        try {
            res = await fetch(url, { method, headers: hdrs, body: payload, signal });
        }
        catch (err) {
            throw new ChronoVMError(`transport failure: ${err.message}`, 0, url, null);
        }
        const text = await res.text();
        let data = null;
        if (text.length > 0) {
            try {
                data = JSON.parse(text);
            }
            catch {
                data = { raw: text };
            }
        }
        if (!res.ok) {
            const obj = (data ?? {});
            const msg = typeof obj['error'] === 'string' ? obj['error'] : `${method} ${url} -> HTTP ${res.status}`;
            if (res.status === 403 && msg.includes('ADMISSION_DENIED')) {
                throw new AdmissionDeniedError(msg, url, data);
            }
            throw new ChronoVMError(msg, res.status, url, data);
        }
        return { status: res.status, data: data };
    }
}
/** Convert a raw JSON object into a typed result, coercing numeric strings. */
function num(v, fallback = 0) {
    if (typeof v === 'number')
        return v;
    if (typeof v === 'string') {
        const n = Number(v);
        return Number.isFinite(n) ? n : fallback;
    }
    return fallback;
}
function str(v, fallback = '') {
    return typeof v === 'string' ? v : fallback;
}
function bool(v, fallback = false) {
    return typeof v === 'boolean' ? v : fallback;
}
// ---------------------------------------------------------------------------
// Sandbox — managed deterministic microVM
// ---------------------------------------------------------------------------
/**
 * A managed ChronoVM sandbox: a deterministic Linux 6.12 microVM forked from a
 * Merkle template snapshot, with per-turn checkpointed time travel.
 */
export class Sandbox {
    vmId;
    template;
    merkleRoot;
    forkMs;
    /** Current turn index (server-authoritative after each operation). */
    turn = 0;
    /** Control-plane base URL this sandbox talks to. */
    baseUrl;
    http;
    /** @internal Prefer {@link Vms.createSandbox}. */
    constructor(http, vmId, init = {}) {
        this.http = http;
        this.vmId = vmId;
        this.baseUrl = http.baseUrl;
        this.template = str(init.template, 'coding-agent');
        this.merkleRoot = str(init.merkleRoot, '0x0');
        this.forkMs = num(init.forkMs);
        this.turn = num(init.turn);
    }
    /** POST /api/nextgen/sandboxes/&lt;id&gt;/turn */
    async turn_(opts = {}) {
        const r = await this.http.request('POST', `${this.http.baseUrl}/api/nextgen/sandboxes/${this.vmId}/turn`, {
            label: opts.label ?? 'agent-turn',
            cmd: opts.cmd ?? 'uname -sr',
        });
        const d = r.data;
        this.turn = num(d['turn'], this.turn + 1);
        return {
            ok: bool(d['ok']),
            admitted: bool(d['admitted'], true),
            vmId: str(d['vm_id'], this.vmId),
            turn: num(d['turn']),
            ckptId: str(d['ckpt_id']),
            merkleRoot: str(d['merkle_root']),
            wallMs: num(d['wall_ms']),
            autoResumed: bool(d['auto_resumed']),
            stdout: str(d['stdout']),
        };
    }
    /** POST /api/nextgen/sandboxes/&lt;id&gt;/exec — one admitted turn with idempotency + timeout. */
    async exec_(opts) {
        const body = { cmd: opts.cmd };
        if (opts.idempotencyKey !== undefined)
            body['idempotency_key'] = opts.idempotencyKey;
        if (opts.timeoutSecs !== undefined)
            body['timeout_secs'] = opts.timeoutSecs;
        const r = await this.http.request('POST', `${this.http.baseUrl}/edge/v1/sandboxes/${this.vmId}/exec`, body);
        const d = r.data;
        const daemon = (d['daemon'] ?? {});
        return {
            ok: bool(d['ok']),
            vmId: str(d['vm_id'], this.vmId),
            stdout: str(daemon['stdout']),
            daemon,
        };
    }
    /**
     * Execute a command in one admitted turn and return stdout.
     * Throws {@link AdmissionDeniedError} on policy violation (HTTP 403).
     */
    async exec(cmd, label = 'agent-turn') {
        const r = await this.turn_({ label, cmd });
        return r.stdout;
    }
    /** POST /edge/v1/sandboxes/&lt;id&gt;/scale — live vCPU/RAM/net/disk-IO reallocation. */
    async scale(opts = {}) {
        const body = {};
        if (opts.vcpus !== undefined)
            body['vcpus'] = opts.vcpus;
        if (opts.memMib !== undefined)
            body['mem_mib'] = opts.memMib;
        if (opts.netMbps !== undefined)
            body['net_mbps'] = opts.netMbps;
        if (opts.diskIops !== undefined)
            body['disk_iops'] = opts.diskIops;
        const r = await this.http.request('POST', `${this.http.baseUrl}/edge/v1/sandboxes/${this.vmId}/scale`, body);
        const d = r.data;
        return {
            ok: bool(d['ok']),
            vmId: str(d['vm_id'], this.vmId),
            daemon: (d['daemon'] ?? {}),
        };
    }
    /** POST /edge/v1/sandboxes/&lt;id&gt;/sleep — Merkle-checkpoint and park at $0.00/hr. */
    async sleep() {
        const r = await this.http.request('POST', `${this.http.baseUrl}/edge/v1/sandboxes/${this.vmId}/sleep`, {});
        const d = r.data;
        return {
            ok: bool(d['ok']),
            vmId: str(d['vm_id'], this.vmId),
            status: str(d['status']),
            sleepCkptId: str(d['sleep_ckpt_id']),
            merkleRoot: str(d['merkle_root']),
            sleepMs: num(d['sleep_ms']),
            idleComputeCostUsdPerHr: num(d['idle_compute_cost_usd_per_hr']),
            derivableWakeUrlTemplate: str(d['derivable_wake_url_template']),
        };
    }
    /** POST /edge/v1/sandboxes/&lt;id&gt;/wake — restore from the Merkle sleep checkpoint. */
    async wake() {
        const r = await this.http.request('POST', `${this.http.baseUrl}/edge/v1/sandboxes/${this.vmId}/wake`, {});
        const d = r.data;
        return {
            ok: bool(d['ok']),
            vmId: str(d['vm_id'], this.vmId),
            status: str(d['status']),
            wokenFromCkpt: str(d['woken_from_ckpt']),
            wakeMs: num(d['wake_ms']),
            wakeFeeUsd: num(d['wake_fee_usd']),
            daemon: (d['daemon'] ?? {}),
        };
    }
    /** GET /edge/app/&lt;port&gt;-&lt;vmId&gt;/&lt;subpath&gt; — derivable app URL with ~2ms auto-wake. */
    async appUrl(port, subpath = '') {
        const path = subpath.startsWith('/') ? subpath : (subpath === '' ? '' : `/${subpath}`);
        const url = `${this.http.baseUrl}/edge/app/${port}-${this.vmId}${path}`;
        const r = await this.http.request('GET', url);
        const d = r.data;
        return {
            status: r.status,
            ok: r.status >= 200 && r.status < 300,
            vmId: str(d['vm_id'], this.vmId),
            port,
            autoWoken: bool(d['auto_woken']),
            wakeMs: num(d['wake_ms']),
            url,
            body: d['body'] ?? d,
        };
    }
    /** POST /api/nextgen/sandboxes/&lt;id&gt;/rollback */
    async rollback(targetTurn) {
        const r = await this.http.request('POST', `${this.http.baseUrl}/api/nextgen/sandboxes/${this.vmId}/rollback`, {
            target_turn: targetTurn,
        });
        const d = r.data;
        this.turn = num(d['restored_turn'], targetTurn);
        return {
            ok: bool(d['ok']),
            vmId: str(d['vm_id'], this.vmId),
            rolledBackFromTurn: num(d['rolled_back_from_turn']),
            restoredTurn: num(d['restored_turn']),
            ckptId: str(d['ckpt_id']),
            merkleRoot: str(d['merkle_root']),
            rollbackMs: num(d['rollback_ms']),
            statesRestored: Array.isArray(d['states_restored']) ? d['states_restored'] : [],
        };
    }
    /** POST /api/nextgen/sandboxes/&lt;id&gt;/resize — live virtio-mem hotplug, zero downtime. */
    async resize(targetMiB) {
        const r = await this.http.request('POST', `${this.http.baseUrl}/api/nextgen/sandboxes/${this.vmId}/resize`, {
            target_mib: targetMiB,
        });
        const d = r.data;
        const vmmReply = d['vmm_reply'];
        return {
            ok: bool(d['ok']),
            vmId: str(d['vm_id'], this.vmId),
            prevMemMiB: num(d['prev_mem_mib']),
            newMemMiB: num(d['new_mem_mib'], targetMiB),
            zeroDowntimeHotplug: bool(d['zero_downtime_hotplug'], true),
            resizeMs: num(d['resize_ms']),
            vmmReply: vmmReply !== null && typeof vmmReply === 'object' ? vmmReply : { raw: vmmReply },
        };
    }
    /** POST /api/nextgen/sandboxes/&lt;id&gt;/hibernate — $0.00/hr parked with full RAM preserved. */
    async hibernate() {
        return this.hibernateOrSnapshot('hibernate');
    }
    /** POST /api/nextgen/sandboxes/&lt;id&gt;/exit-snapshot */
    async exitSnapshot() {
        return this.hibernateOrSnapshot('exit-snapshot');
    }
    async hibernateOrSnapshot(action) {
        const r = await this.http.request('POST', `${this.http.baseUrl}/api/nextgen/sandboxes/${this.vmId}/${action}`, {});
        const d = r.data;
        return {
            ok: bool(d['ok']),
            vmId: str(d['vm_id'], this.vmId),
            status: str(d['status']),
            reason: str(d['reason']),
            exitCkptId: str(d['exit_ckpt_id']),
            merkleRoot: str(d['merkle_root']),
            snapshotMs: num(d['snapshot_ms']),
            idleCostUsdHr: str(d['idle_cost_usd_hr'], '0.00'),
        };
    }
    /** POST /api/nextgen/sandboxes/&lt;id&gt;/tunnel — mint a scoped connect token. */
    async tunnel(port = 8080, ttlSecs = 3600) {
        const r = await this.http.request('POST', `${this.http.baseUrl}/api/nextgen/sandboxes/${this.vmId}/tunnel`, {
            port,
            ttl_secs: ttlSecs,
        });
        const d = r.data;
        return {
            ok: bool(d['ok']),
            token: str(d['token']),
            vmId: str(d['vm_id'], this.vmId),
            port: num(d['port'], port),
            expiresTs: num(d['expires_ts']),
            tunnelUrl: str(d['tunnel_url']),
        };
    }
    /**
     * GET the tunnel path. The server validates the AnTT connect-token guard,
     * auto-resumes a hibernated VM from $0/hr if needed, and serves the guest.
     */
    async tunnelFetch(token, subpath = 'index.html') {
        const r = await this.http.request('GET', `${this.http.baseUrl}/tunnel/${token}/${subpath}`);
        const d = r.data;
        return {
            status: r.status,
            ok: r.status >= 200 && r.status < 300,
            autoResumedFromZeroCost: bool(d['auto_resumed_from_zero_cost']),
            totalMs: num(d['total_ms']),
            body: d['body'] ?? d,
        };
    }
    /** POST /api/nextgen/sandboxes/&lt;id&gt;/fs/write */
    async fsWrite(path, content) {
        return this.fsOp('write', path, content);
    }
    /** POST /api/nextgen/sandboxes/&lt;id&gt;/fs/read */
    async fsRead(path) {
        return this.fsOp('read', path);
    }
    /** POST /api/nextgen/sandboxes/&lt;id&gt;/fs/ls */
    async fsLs(path = '/mnt/disk') {
        return this.fsOp('ls', path);
    }
    async fsOp(op, path, content = '') {
        const r = await this.http.request('POST', `${this.http.baseUrl}/api/nextgen/sandboxes/${this.vmId}/fs/${op}`, {
            path,
            ...(op === 'write' ? { content } : {}),
        });
        const d = r.data;
        return {
            ok: bool(d['ok']),
            vmId: str(d['vm_id'], this.vmId),
            op: op,
            path: str(d['path'], path),
            elapsedMs: num(d['elapsed_ms']),
            output: str(d['output']),
        };
    }
    /** POST /api/nextgen/sandboxes/&lt;id&gt;/lsp — native headless code intelligence. */
    async lsp(opts) {
        const r = await this.http.request('POST', `${this.http.baseUrl}/api/nextgen/sandboxes/${this.vmId}/lsp`, {
            action: opts.action,
            dir: opts.dir,
            symbol: opts.symbol ?? '',
        });
        const d = r.data;
        return {
            ok: bool(d['ok']),
            vmId: str(d['vm_id'], this.vmId),
            action: str(d['action']),
            root: str(d['root']),
            symbol: str(d['symbol']),
            lspMs: num(d['lsp_ms']),
            results: str(d['results']),
        };
    }
}
// ---------------------------------------------------------------------------
// Simulations
// ---------------------------------------------------------------------------
/** Deterministic world-twin simulation suites, semantic judge, twin factory. */
export class Simulations {
    http;
    /** @internal */
    constructor(http) {
        this.http = http;
    }
    /** GET /api/simulations/overview */
    async overview() {
        return (await this.http.request('GET', `${this.http.baseUrl}/api/simulations/overview`)).data;
    }
    /** POST /api/simulations/run (or /ci-pr with `ciPr: true`) */
    async run(opts = {}, ciPr = false) {
        const path = ciPr ? '/api/simulations/ci-pr' : '/api/simulations/run';
        const body = {};
        if (opts.suiteId !== undefined)
            body['suite_id'] = opts.suiteId;
        if (opts.prRef !== undefined)
            body['pr_ref'] = opts.prRef;
        if (opts.candidateLabel !== undefined)
            body['candidate_label'] = opts.candidateLabel;
        if (opts.candidateMode !== undefined)
            body['candidate_mode'] = opts.candidateMode;
        if (opts.candidateCmd !== undefined)
            body['candidate_cmd'] = opts.candidateCmd;
        return (await this.http.request('POST', `${this.http.baseUrl}${path}`, body)).data;
    }
    /** POST /api/simulations/judge — local Qwen LLM-as-a-judge (PASS/FAIL rubric). */
    async judge(rubric, trace) {
        return (await this.http.request('POST', `${this.http.baseUrl}/api/simulations/judge`, { rubric, trace })).data;
    }
    /** POST /api/simulations/promote-trace */
    async promoteTrace(opts = {}) {
        const body = {};
        if (opts.suiteId !== undefined)
            body['suite_id'] = opts.suiteId;
        if (opts.name !== undefined)
            body['name'] = opts.name;
        if (opts.cmd !== undefined)
            body['cmd'] = opts.cmd;
        if (opts.persona !== undefined)
            body['persona'] = opts.persona;
        if (opts.expectedSubstring !== undefined)
            body['expected_substring'] = opts.expectedSubstring;
        return (await this.http.request('POST', `${this.http.baseUrl}/api/simulations/promote-trace`, body)).data;
    }
    /** POST /api/simulations/synthesize-twin — auto-synthesize a production-trace twin. */
    async synthesizeTwin(name, routesSpec) {
        const body = {};
        if (name !== undefined)
            body['name'] = name;
        if (routesSpec !== undefined)
            body['routes_spec'] = routesSpec;
        return (await this.http.request('POST', `${this.http.baseUrl}/api/simulations/synthesize-twin`, body)).data;
    }
    /** POST /api/simulations/twins — create a named world twin with services. */
    async createTwin(name, services = 'stripe,slack,github,kv') {
        return (await this.http.request('POST', `${this.http.baseUrl}/api/simulations/twins`, { name, services })).data;
    }
    /** POST /api/simulations/twins/&lt;id&gt;/reset */
    async resetTwin(twinId) {
        return (await this.http.request('POST', `${this.http.baseUrl}/api/simulations/twins/${twinId}/reset`)).data;
    }
    /** POST /api/simulations/sandbox — launch an interactive world-twin sandbox VM. */
    async sandbox(opts = {}) {
        const body = {};
        if (opts.name !== undefined)
            body['name'] = opts.name;
        if (opts.services !== undefined)
            body['services'] = opts.services;
        if (opts.cmd !== undefined)
            body['cmd'] = opts.cmd;
        return (await this.http.request('POST', `${this.http.baseUrl}/api/simulations/sandbox`, body)).data;
    }
}
// ---------------------------------------------------------------------------
// RL rollout
// ---------------------------------------------------------------------------
/** RLVR / GRPO best-of-N parallel rollout engine over real microVM branches. */
export class RLRollout {
    http;
    /** @internal */
    constructor(http) {
        this.http = http;
    }
    /** POST /api/nextgen/rl/rollout */
    async run(opts = {}) {
        const cmds = Array.isArray(opts.cmds) ? opts.cmds.join('||') : opts.cmds;
        const body = {};
        if (opts.taskName !== undefined)
            body['task_name'] = opts.taskName;
        if (opts.template !== undefined)
            body['template'] = opts.template;
        if (cmds !== undefined)
            body['cmds'] = cmds;
        if (opts.budgetCapMicros !== undefined)
            body['budget_cap_micros'] = opts.budgetCapMicros;
        const r = await this.http.request('POST', `${this.http.baseUrl}/api/nextgen/rl/rollout`, body);
        const d = r.data;
        return {
            ok: bool(d['ok']),
            rolloutId: str(d['rollout_id']),
            taskName: str(d['task_name']),
            kBranches: num(d['k_branches']),
            winners: num(d['winners']),
            wallMs: num(d['wall_ms']),
            winningBranchId: str(d['winning_branch_id']),
            winningMerkleRoot: str(d['winning_merkle_root']),
            grpoDpoPairsExported: num(d['grpo_dpo_pairs_exported']),
            chosen: str(d['chosen']),
            rejected: str(d['rejected']),
            branches: Array.isArray(d['branches']) ? d['branches'] : [],
        };
    }
}
// ---------------------------------------------------------------------------
// GPU bridge (Blackwell)
// ---------------------------------------------------------------------------
/** Physical Blackwell GPU compute bridge client (direct :8823 or authenticated TLS Edge /edge/v1/gpu). */
export class GpuBridge {
    http;
    /** @internal */
    constructor(http) {
        this.http = http;
    }
    gpuPath(op) {
        const base = this.http.gpuBaseUrl.replace(/\/+$/, '');
        return base.includes('/edge/v1/gpu') ? `${base}/${op}` : `${base}/cuda/${op}`;
    }
    /** GET /cuda/status (or /edge/v1/gpu/status) */
    async status() {
        return (await this.http.request('GET', this.gpuPath('status'))).data;
    }
    /** POST /cuda/matmul — real on-device matmul within the VRAM budget. */
    async matmul(slotId, size, dtype = 'fp16') {
        const r = await this.http.request('POST', this.gpuPath('matmul'), {
            slot_id: slotId,
            size,
            dtype,
        });
        const d = r.data;
        return {
            slot_id: str(d['slot_id'], slotId),
            size: num(d['size'], size),
            dtype: str(d['dtype'], dtype),
            compute_ms: num(d['compute_ms']),
            tflops: num(d['tflops']),
            checksum: str(d['checksum']),
            vram_bytes: num(d['vram_bytes']),
            device_name: str(d['device_name']),
            vram_budget_used_bytes: num(d['vram_budget_used_bytes']),
            vram_budget_bytes: num(d['vram_budget_bytes']),
        };
    }
    /** POST /cuda/checkpoint — quiesce + hash the device tensor to host memory. */
    async checkpoint(slotId, ckptId) {
        const r = await this.http.request('POST', this.gpuPath('checkpoint'), {
            slot_id: slotId,
            ckpt_id: ckptId,
        });
        const d = r.data;
        return {
            slot_id: str(d['slot_id'], slotId),
            ckpt_id: str(d['ckpt_id'], ckptId),
            ckpt_ms: num(d['ckpt_ms']),
            bytes: num(d['bytes']),
            sha256: str(d['sha256']),
        };
    }
    /** POST /cuda/fork — restore a checkpoint bit-exactly onto a new device slot. */
    async fork(fromCkpt, newSlotId) {
        const r = await this.http.request('POST', this.gpuPath('fork'), {
            from_ckpt: fromCkpt,
            new_slot_id: newSlotId,
        });
        const d = r.data;
        return {
            from_ckpt: str(d['from_ckpt'], fromCkpt),
            new_slot_id: str(d['new_slot_id'], newSlotId),
            fork_ms: num(d['fork_ms']),
            sha256: str(d['sha256']),
            sha256_match: bool(d['sha256_match']),
            bytes: num(d['bytes']),
            vram_budget_used_bytes: num(d['vram_budget_used_bytes']),
        };
    }
    /** POST /cuda/free — release a device slot back to the VRAM budget. */
    async free(slotId) {
        return (await this.http.request('POST', this.gpuPath('free'), { slot_id: slotId })).data;
    }
}
// ---------------------------------------------------------------------------
// Low-level VM lifecycle (/api/vms)
// ---------------------------------------------------------------------------
/** Raw deterministic VM lifecycle endpoints. */
export class Vms {
    http;
    /** @internal */
    constructor(http) {
        this.http = http;
    }
    /** POST /api/vms/spawn */
    async spawn(opts = {}) {
        const body = {};
        if (opts.profile !== undefined)
            body['profile'] = opts.profile;
        if (opts.warm !== undefined)
            body['warm'] = opts.warm;
        if (opts.vcpus !== undefined)
            body['vcpus'] = opts.vcpus;
        if (opts.memMiB !== undefined)
            body['mem_mib'] = opts.memMiB;
        const r = await this.http.request('POST', `${this.http.baseUrl}/api/vms/spawn`, body);
        const d = r.data;
        const vm = (d['vm'] ?? {});
        return { ok: bool(d['ok']), vm };
    }
    /** POST /api/vms/&lt;id&gt;/exec — one unified checkpointed agent step. */
    async exec(vmId, cmd, opts = {}) {
        const body = { cmd };
        if (opts.reasoning !== undefined)
            body['reasoning'] = opts.reasoning;
        if (opts.forceTier !== undefined)
            body['force_tier'] = opts.forceTier;
        if (opts.checkpoint !== undefined)
            body['checkpoint'] = opts.checkpoint;
        return (await this.http.request('POST', `${this.http.baseUrl}/api/vms/${vmId}/exec`, body)).data;
    }
    /** POST /api/vms/&lt;id&gt;/fork — named deterministic branch fork. */
    async fork(vmId, branch, budgetPct = 50) {
        return (await this.http.request('POST', `${this.http.baseUrl}/api/vms/${vmId}/fork`, {
            branch,
            budget_pct: budgetPct,
        })).data;
    }
    /** POST /api/vms/&lt;id&gt;/pause — $0/hr HITL pause. */
    async pause(vmId) {
        return (await this.http.request('POST', `${this.http.baseUrl}/api/vms/${vmId}/pause`)).data;
    }
    /** POST /api/vms/&lt;id&gt;/resume */
    async resume(vmId) {
        return (await this.http.request('POST', `${this.http.baseUrl}/api/vms/${vmId}/resume`)).data;
    }
    /** POST /api/vms/&lt;id&gt;/stop */
    async stop(vmId) {
        return (await this.http.request('POST', `${this.http.baseUrl}/api/vms/${vmId}/stop`)).data;
    }
}
// ---------------------------------------------------------------------------
// Edge — multi-tenant production gateway (Tracks A/B/C)
// ---------------------------------------------------------------------------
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
export class Edge {
    http;
    /** @internal */
    constructor(http) {
        this.http = http;
    }
    /** GET /edge/health */
    async health() {
        return (await this.http.request('GET', `${this.http.baseUrl}/edge/health`)).data;
    }
    /** POST /edge/auth/register — self-register an ephemeral org; returns the session token. */
    async register(orgId, email, password) {
        const r = await this.http.request('POST', `${this.http.baseUrl}/edge/auth/register`, {
            org_id: orgId,
            email,
            password,
        });
        const d = r.data;
        return { ok: bool(d['ok']), orgId: str(d['org_id'], orgId), sessionToken: str(d['session_token']) };
    }
    /** POST /edge/v1/budget — raise/reset the org spend budget. */
    async setBudget(opts = {}) {
        const body = {};
        if (opts.capMicros !== undefined)
            body['cap_micros'] = opts.capMicros;
        if (opts.resetSpent !== undefined)
            body['reset_spent'] = opts.resetSpent;
        return (await this.http.request('POST', `${this.http.baseUrl}/edge/v1/budget`, body)).data;
    }
    /** POST /edge/v1/sandboxes — fork a sandbox in the org. */
    async sandbox(vmId, opts = {}) {
        const body = { template: opts.template ?? 'coding-agent' };
        if (vmId !== undefined)
            body['vm_id'] = vmId;
        if (opts.vmId !== undefined)
            body['vm_id'] = opts.vmId;
        if (opts.memMib !== undefined)
            body['mem_mib'] = opts.memMib;
        if (opts.vcpus !== undefined)
            body['vcpus'] = opts.vcpus;
        const r = await this.http.request('POST', `${this.http.baseUrl}/edge/v1/sandboxes`, body);
        const d = r.data;
        const daemon = (d['daemon'] ?? {});
        return new Sandbox(this.http, str(d['vm_id'], opts.vmId ?? vmId ?? ''), {
            template: opts.template ?? 'coding-agent',
            merkleRoot: str(daemon['merkle_root']),
            forkMs: num(d['tenant_daemon_boot_ms']),
        });
    }
    /** POST /edge/v1/sandboxes/&lt;id&gt;/exec — idempotent checkpointed exec. */
    async exec(vmId, opts) {
        const body = { cmd: opts.cmd };
        if (opts.idempotencyKey !== undefined)
            body['idempotency_key'] = opts.idempotencyKey;
        if (opts.timeoutSecs !== undefined)
            body['timeout_secs'] = opts.timeoutSecs;
        const r = await this.http.request('POST', `${this.http.baseUrl}/edge/v1/sandboxes/${vmId}/exec`, body);
        const d = r.data;
        const daemon = (d['daemon'] ?? {});
        return {
            ok: bool(d['ok']),
            vmId: str(d['vm_id'], vmId),
            stdout: str(daemon['stdout']),
            daemon,
        };
    }
    /** POST /edge/v1/sandboxes/&lt;id&gt;/scale — live resource reallocation. */
    async scale(vmId, opts = {}) {
        const body = {};
        if (opts.vcpus !== undefined)
            body['vcpus'] = opts.vcpus;
        if (opts.memMib !== undefined)
            body['mem_mib'] = opts.memMib;
        if (opts.netMbps !== undefined)
            body['net_mbps'] = opts.netMbps;
        if (opts.diskIops !== undefined)
            body['disk_iops'] = opts.diskIops;
        const r = await this.http.request('POST', `${this.http.baseUrl}/edge/v1/sandboxes/${vmId}/scale`, body);
        const d = r.data;
        return {
            ok: bool(d['ok']),
            vmId: str(d['vm_id'], vmId),
            daemon: (d['daemon'] ?? {}),
        };
    }
    /** POST /edge/v1/sandboxes/&lt;id&gt;/sleep — Merkle-checkpoint and park at $0.00/hr. */
    async sleep(vmId) {
        const r = await this.http.request('POST', `${this.http.baseUrl}/edge/v1/sandboxes/${vmId}/sleep`, {});
        const d = r.data;
        return {
            ok: bool(d['ok']),
            vmId: str(d['vm_id'], vmId),
            status: str(d['status']),
            sleepCkptId: str(d['sleep_ckpt_id']),
            merkleRoot: str(d['merkle_root']),
            sleepMs: num(d['sleep_ms']),
            idleComputeCostUsdPerHr: num(d['idle_compute_cost_usd_per_hr']),
            derivableWakeUrlTemplate: str(d['derivable_wake_url_template']),
        };
    }
    /** POST /edge/v1/sandboxes/&lt;id&gt;/wake — restore from the Merkle sleep checkpoint. */
    async wake(vmId) {
        const r = await this.http.request('POST', `${this.http.baseUrl}/edge/v1/sandboxes/${vmId}/wake`, {});
        const d = r.data;
        return {
            ok: bool(d['ok']),
            vmId: str(d['vm_id'], vmId),
            status: str(d['status']),
            wokenFromCkpt: str(d['woken_from_ckpt']),
            wakeMs: num(d['wake_ms']),
            wakeFeeUsd: num(d['wake_fee_usd']),
            daemon: (d['daemon'] ?? {}),
        };
    }
    /** GET /edge/app/&lt;port&gt;-&lt;vmId&gt;/&lt;subpath&gt; — derivable URL with ~2ms auto-wake. */
    async appUrl(vmId, port, subpath = '') {
        const suffix = subpath === '' ? '' : (subpath.startsWith('/') ? subpath : `/${subpath}`);
        const url = `${this.http.baseUrl}/edge/app/${port}-${vmId}${suffix}`;
        const r = await this.http.request('GET', url);
        const d = r.data;
        return {
            status: r.status,
            ok: r.status >= 200 && r.status < 300,
            vmId: str(d['vm_id'], vmId),
            port,
            autoWoken: bool(d['auto_woken']),
            wakeMs: num(d['wake_ms']),
            url,
            body: d['body'] ?? d,
        };
    }
    /** GET /edge/v1/sandboxes/&lt;id&gt; — inspect status &amp; metadata (FORCE RLS). */
    async getSandbox(vmId) {
        return (await this.http.request('GET', `${this.http.baseUrl}/edge/v1/sandboxes/${encodeURIComponent(vmId)}`)).data;
    }
    /** POST /edge/v1/sandboxes/&lt;id&gt;/stop */
    async stop(vmId) {
        return (await this.http.request('POST', `${this.http.baseUrl}/edge/v1/sandboxes/${encodeURIComponent(vmId)}/stop`, {})).data;
    }
    /** DELETE /edge/v1/sandboxes/&lt;id&gt; — stop &amp; destroy a sandbox. */
    async deleteSandbox(vmId) {
        return (await this.http.request('DELETE', `${this.http.baseUrl}/edge/v1/sandboxes/${encodeURIComponent(vmId)}`)).data;
    }
    /** POST /edge/v1/promo/redeem — redeem a Founding Swarm Partner or launch promo code. */
    async redeemPromo(code) {
        const cleaned = code.trim();
        const url = `${this.http.baseUrl}/edge/v1/promo/redeem`;
        if (!cleaned)
            throw new ChronoVMError('redeemPromo called with empty code', 400, url, null);
        return (await this.http.request('POST', url, { code: cleaned })).data;
    }
    // -- Track C: Tier 0 ChronoWasm -------------------------------------------
    /** GET /edge/v1/wasm/modules */
    async wasmModules() {
        const r = await this.http.request('GET', `${this.http.baseUrl}/edge/v1/wasm/modules`);
        const d = r.data;
        return {
            ok: bool(d['ok']),
            builtinModules: Array.isArray(d['builtin_modules']) ? d['builtin_modules'] : [],
        };
    }
    /** POST /edge/v1/wasm/run */
    async wasmRun(opts) {
        const body = { module: opts.module };
        if (opts.args !== undefined)
            body['args'] = opts.args;
        if (opts.input !== undefined)
            body['input'] = opts.input;
        if (opts.fuelLimit !== undefined)
            body['fuel_limit'] = opts.fuelLimit;
        const r = await this.http.request('POST', `${this.http.baseUrl}/edge/v1/wasm/run`, body);
        const d = r.data;
        const rv = d['return_value'];
        return {
            ok: bool(d['ok']),
            returnValue: typeof rv === 'number' ? rv : undefined,
            tier: str(d['tier']) || undefined,
            wallMs: num(d['wall_ms']),
            outputJson: (d['output_json'] ?? undefined),
        };
    }
    /** GET /edge/v1/wasm/executions */
    async wasmExecutions() {
        return (await this.http.request('GET', `${this.http.baseUrl}/edge/v1/wasm/executions`)).data;
    }
    /** POST /edge/v1/execute — unified heterogeneous router (wasm / kvm / gpu). */
    async execute(opts = {}) {
        const body = {};
        if (opts.tier !== undefined)
            body['tier'] = opts.tier;
        if (opts.module !== undefined)
            body['module'] = opts.module;
        if (opts.args !== undefined)
            body['args'] = opts.args;
        if (opts.cmd !== undefined)
            body['cmd'] = opts.cmd;
        if (opts.postConditions !== undefined)
            body['post_conditions'] = opts.postConditions;
        if (opts.idempotencyKey !== undefined)
            body['idempotency_key'] = opts.idempotencyKey;
        const r = await this.http.request('POST', `${this.http.baseUrl}/edge/v1/execute`, body);
        const d = r.data;
        return {
            ok: bool(d['ok']),
            routedTier: str(d['routed_tier']),
            evalPassed: bool(d['eval_passed']),
            returnValue: typeof d['return_value'] === 'number' ? d['return_value'] : undefined,
            stdout: typeof d['stdout'] === 'string' ? d['stdout'] : undefined,
            idempotentReplay: bool(d['idempotent_replay']),
            receipt: (d['receipt'] ?? {}),
        };
    }
    // -- Track C: Pillar 2 ChronoGate ------------------------------------------
    /** POST /edge/v1/gate/policies */
    async createGatePolicy(opts) {
        const body = { name: opts.name, action_type: opts.actionType };
        if (opts.rules !== undefined)
            body['rules'] = opts.rules;
        const r = await this.http.request('POST', `${this.http.baseUrl}/edge/v1/gate/policies`, body);
        const d = r.data;
        return { ok: bool(d['ok']), policyId: str(d['policy_id']), name: str(d['name'], opts.name) };
    }
    /** GET /edge/v1/gate/policies */
    async gatePolicies() {
        return (await this.http.request('GET', `${this.http.baseUrl}/edge/v1/gate/policies`)).data;
    }
    /** POST /edge/v1/gate/propose — ALLOW / DENY / REQUIRE_APPROVAL ($0-idle HITL freeze). */
    async gatePropose(opts) {
        const body = { action_type: opts.actionType };
        if (opts.resourceId !== undefined)
            body['resource_id'] = opts.resourceId;
        if (opts.params !== undefined)
            body['params'] = opts.params;
        if (opts.idempotencyKey !== undefined)
            body['idempotency_key'] = opts.idempotencyKey;
        if (opts.vmId !== undefined)
            body['vm_id'] = opts.vmId;
        const r = await this.http.request('POST', `${this.http.baseUrl}/edge/v1/gate/propose`, body);
        const d = r.data;
        return {
            ok: bool(d['ok']),
            verdict: str(d['verdict']),
            outboxId: str(d['outbox_id']) || undefined,
            approvalId: str(d['approval_id']) || undefined,
            vmMerkleFrozen: typeof d['vm_merkle_frozen'] === 'boolean' ? d['vm_merkle_frozen'] : undefined,
            idleComputeCostUsdPerHr: typeof d['idle_compute_cost_usd_per_hr'] === 'number' ? d['idle_compute_cost_usd_per_hr'] : undefined,
            receipt: (d['receipt'] ?? undefined),
        };
    }
    /** POST /edge/v1/gate/approvals/&lt;id&gt;/approve */
    async gateApprove(id) {
        const r = await this.http.request('POST', `${this.http.baseUrl}/edge/v1/gate/approvals/${id}/approve`, {});
        const d = r.data;
        return {
            ok: bool(d['ok']),
            status: str(d['status'], str(d['decision'])),
            approvalId: str(d['approval_id']) || undefined,
            resumedFromMerkleFreeze: typeof d['resumed_from_merkle_freeze'] === 'boolean' ? d['resumed_from_merkle_freeze'] : undefined,
            resumeMs: typeof d['resume_ms'] === 'number' ? d['resume_ms'] : undefined,
        };
    }
    /** POST /edge/v1/gate/approvals/&lt;id&gt;/reject */
    async gateReject(id) {
        const r = await this.http.request('POST', `${this.http.baseUrl}/edge/v1/gate/approvals/${id}/reject`, {});
        const d = r.data;
        return {
            ok: bool(d['ok']),
            status: str(d['status']),
            approvalId: str(d['approval_id']) || undefined,
        };
    }
    /** GET /edge/v1/gate/approvals */
    async gateApprovals() {
        return (await this.http.request('GET', `${this.http.baseUrl}/edge/v1/gate/approvals`)).data;
    }
    // -- Track C: Pillar 3 transactional outbox ---------------------------------
    /** POST /edge/v1/outbox/dispatch */
    async outboxDispatch(opts) {
        const body = {
            idempotency_key: opts.idempotencyKey,
            action_type: opts.actionType,
            ...(opts.payload ?? {}),
        };
        if (opts.resourceId !== undefined)
            body['resource_id'] = opts.resourceId;
        const r = await this.http.request('POST', `${this.http.baseUrl}/edge/v1/outbox/dispatch`, body);
        const d = r.data;
        return {
            ok: bool(d['ok']),
            outboxId: str(d['outbox_id']) || undefined,
            deduplicated: bool(d['deduplicated']),
            duplicateSideEffectsPrevented: bool(d['duplicate_side_effects_prevented']),
            state: str(d['state']) || undefined,
        };
    }
    /** POST /edge/v1/outbox/replay */
    async outboxReplay(key) {
        const r = await this.http.request('POST', `${this.http.baseUrl}/edge/v1/outbox/replay`, { idempotency_key: key });
        const d = r.data;
        return { ok: bool(d['ok']), replayedZeroSideEffects: bool(d['replayed_zero_side_effects']) };
    }
    /** POST /edge/v1/outbox/&lt;key&gt;/compensate */
    async outboxCompensate(key) {
        const r = await this.http.request('POST', `${this.http.baseUrl}/edge/v1/outbox/${key}/compensate`, {});
        const d = r.data;
        return { ok: bool(d['ok']), state: str(d['state']) };
    }
    /** GET /edge/v1/outbox */
    async outboxList() {
        return (await this.http.request('GET', `${this.http.baseUrl}/edge/v1/outbox`)).data;
    }
    // -- Track C: Pillar 4 signed verifiable receipts ----------------------------
    /** GET /edge/v1/verifiable-receipts */
    async listVerifiableReceipts() {
        const r = await this.http.request('GET', `${this.http.baseUrl}/edge/v1/verifiable-receipts`);
        const d = r.data;
        const receipts = Array.isArray(d['receipts']) ? d['receipts'] : [];
        return receipts.map((x) => ({ receiptId: str(x['receipt_id']) }));
    }
    /** POST /edge/v1/verifiable-receipts/verify */
    async verifyReceipt(receiptId) {
        const r = await this.http.request('POST', `${this.http.baseUrl}/edge/v1/verifiable-receipts/verify`, {
            receipt_id: receiptId,
        });
        const d = r.data;
        return {
            ok: bool(d['ok']),
            verified: bool(d['verified']),
            bundleHashValid: bool(d['bundle_hash_valid']),
            signatureValid: bool(d['signature_valid']),
        };
    }
    // -- Track B: Agent Swarm platform -------------------------------------------
    /** POST /edge/v1/swarms/run */
    async swarmRun(opts) {
        const r = await this.http.request('POST', `${this.http.baseUrl}/edge/v1/swarms/run`, {
            mode: opts.mode,
            tasks: opts.tasks,
        });
        const d = r.data;
        return {
            ok: bool(d['ok']),
            passedCount: num(d['passed_count']),
            dirtyPagesSavedPct: num(d['dirty_pages_saved_pct']),
            conflicts: Array.isArray(d['conflicts']) ? d['conflicts'] : [],
            mergedFiles: Array.isArray(d['merged_files']) ? d['merged_files'] : [],
            winner: str(d['winner']) || undefined,
            receipt: (d['receipt'] ?? {}),
        };
    }
    /** GET /edge/v1/swarms */
    async swarms() {
        return (await this.http.request('GET', `${this.http.baseUrl}/edge/v1/swarms`)).data;
    }
    /** GET /edge/v1/harnesses — pre-warmed agent templates. */
    async harnesses() {
        return (await this.http.request('GET', `${this.http.baseUrl}/edge/v1/harnesses`)).data;
    }
    /** GET /edge/v1/pricing */
    async pricing() {
        return (await this.http.request('GET', `${this.http.baseUrl}/edge/v1/pricing`)).data;
    }
    // -- Track B: revocable per-worker proxy tokens -------------------------------
    /** POST /edge/v1/proxy-tokens */
    async createProxyToken(opts) {
        const body = { label: opts.label };
        if (opts.spendCapMicros !== undefined)
            body['spend_cap_micros'] = opts.spendCapMicros;
        if (opts.allowedModels !== undefined)
            body['allowed_models'] = opts.allowedModels;
        const r = await this.http.request('POST', `${this.http.baseUrl}/edge/v1/proxy-tokens`, body);
        const d = r.data;
        return { ok: bool(d['ok']), tokenId: str(d['token_id']), token: str(d['token']) };
    }
    /** GET /edge/v1/proxy-tokens */
    async proxyTokens() {
        return (await this.http.request('GET', `${this.http.baseUrl}/edge/v1/proxy-tokens`)).data;
    }
    /** POST /edge/v1/proxy-tokens/charge */
    async chargeProxyToken(opts) {
        const r = await this.http.request('POST', `${this.http.baseUrl}/edge/v1/proxy-tokens/charge`, {
            token: opts.token,
            model: opts.model,
            cost_micros: opts.costMicros,
        });
        const d = r.data;
        return {
            ok: bool(d['ok']),
            spentMicros: num(d['spent_micros']) || undefined,
            spendCapMicros: num(d['spend_cap_micros']) || undefined,
        };
    }
    /** POST /edge/v1/proxy-tokens/&lt;tokenId&gt;/revoke */
    async revokeProxyToken(tokenId) {
        const r = await this.http.request('POST', `${this.http.baseUrl}/edge/v1/proxy-tokens/${tokenId}/revoke`, {});
        const d = r.data;
        return { ok: bool(d['ok']), tokenId: str(d['token_id'], tokenId), status: str(d['status']) || undefined };
    }
}
// ---------------------------------------------------------------------------
// Client facade
// ---------------------------------------------------------------------------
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
export class ChronoVMClient {
    http;
    vms;
    sandboxes;
    simulations;
    rl;
    gpu;
    /** Edge gateway facade (Tracks A/B/C production API, default :8825). */
    edge;
    constructor(options = {}) {
        this.http = new Http(options);
        this.vms = new Vms(this.http);
        this.sandboxes = new Sandboxes(this.http);
        this.simulations = new Simulations(this.http);
        this.rl = new RLRollout(this.http);
        this.gpu = new GpuBridge(this.http);
        // The local Edge gateway (:8825) lives on a separate port only when targeting the
        // local control plane (:8820); for cloud HTTPS URLs (e.g. https://chronovm.com),
        // the edge routes live directly on `baseUrl`.
        const isLocalControlPlane = this.http.baseUrl.includes(':8820');
        const edgeBase = options.edgeBaseUrl ?? (isLocalControlPlane ? 'http://127.0.0.1:8825' : this.http.baseUrl);
        this.edge = new Edge(this.http.withOverrides({
            baseUrl: edgeBase,
            ...(options.edgeApiKey !== undefined ? { apiKey: options.edgeApiKey } : {}),
            ...(options.edgeHeaders !== undefined ? { headers: options.edgeHeaders } : {}),
        }));
    }
    /** GET /api/health */
    async health() {
        return (await this.http.request('GET', `${this.http.baseUrl}/api/health`)).data;
    }
}
/** Convenience alias. */
export { ChronoVMClient as ChronoVM };
/** Managed-sandbox factory namespace. */
export class Sandboxes {
    http;
    /** @internal */
    constructor(http) {
        this.http = http;
    }
    /** POST /api/nextgen/sandboxes */
    async create(opts = {}) {
        const body = {};
        if (opts.template !== undefined)
            body['template'] = opts.template;
        if (opts.egressAllowlist !== undefined)
            body['egress_allowlist'] = opts.egressAllowlist;
        if (opts.autoExitSnapshot !== undefined)
            body['auto_exit_snapshot'] = opts.autoExitSnapshot;
        if (opts.maxPlanMiB !== undefined)
            body['max_plan_mib'] = opts.maxPlanMiB;
        const r = await this.http.request('POST', `${this.http.baseUrl}/api/nextgen/sandboxes`, body);
        const d = r.data;
        return new Sandbox(this.http, str(d['vm_id']), {
            template: str(d['template']),
            forkMs: num(d['fork_ms']),
            turn: num(d['turn']),
            ckptId: str(d['ckpt_id']),
            merkleRoot: str(d['merkle_root']),
            egressAllowlist: str(d['egress_allowlist']),
            autoExitSnapshot: bool(d['auto_exit_snapshot']),
        });
    }
    /** Re-attach to an existing managed sandbox by id. */
    attach(vmId) {
        return new Sandbox(this.http, vmId);
    }
}
export default ChronoVMClient;
// Re-export zero-dependency agent-framework adapters.
export * from './adapters.js';
