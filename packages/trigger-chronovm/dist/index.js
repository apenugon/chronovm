const DEFAULT_BASE_URL = 'https://chronovm.com';
function shellQuote(value) {
    return `'${value.replace(/'/g, "'\\''")}'`;
}
async function apiRequest(baseUrl, apiKey, fetchImpl, method, path, body) {
    if (!apiKey) {
        throw new Error('ChronoVM API key required: pass apiKey or set CHRONOVM_API_KEY ' +
            '(free $5 key at https://chronovm.com/edge/auth/github/start?utm_source=npm_trigger_chronovm ' +
            'or POST https://chronovm.com/edge/v1/agent/trial).');
    }
    const resp = await fetchImpl(`${baseUrl}${path}`, {
        method,
        headers: {
            Authorization: `Bearer ${apiKey}`,
            'Content-Type': 'application/json',
            Accept: 'application/json',
        },
        body: body !== undefined ? JSON.stringify(body) : undefined,
    });
    const text = await resp.text();
    let parsed = {};
    if (text) {
        try {
            parsed = JSON.parse(text);
        }
        catch {
            parsed = { raw: text };
        }
    }
    if (!resp.ok) {
        throw new Error(`ChronoVM ${method} ${path} failed (${resp.status}): ${text.slice(0, 400)}`);
    }
    return parsed;
}
export class ChronoVMTaskSandbox {
    vmId;
    baseUrl;
    apiKey;
    timeoutSecs;
    fetchImpl;
    destroyed = false;
    constructor(vmId, opts) {
        this.vmId = vmId;
        this.baseUrl = opts.baseUrl;
        this.apiKey = opts.apiKey;
        this.timeoutSecs = opts.timeoutSecs;
        this.fetchImpl = opts.fetchImpl;
    }
    static async create(options = {}) {
        const apiKey = options.apiKey ?? process.env.CHRONOVM_API_KEY ?? '';
        const baseUrl = (options.baseUrl ?? process.env.CHRONOVM_EDGE_URL ?? DEFAULT_BASE_URL).replace(/\/+$/, '');
        const fetchImpl = options.fetchImpl ?? fetch;
        const timeoutSecs = options.timeoutSecs ?? 120;
        const data = await apiRequest(baseUrl, apiKey, fetchImpl, 'POST', '/edge/v1/sandboxes', {
            template: options.template ?? 'base',
            vcpus: options.cpus ?? 2,
            mem_mib: options.memMib ?? 2048,
        });
        const vmId = String(data.vm_id ?? data.id ?? data.sandbox_id ?? '');
        if (!vmId) {
            throw new Error(`ChronoVM create_sandbox returned no vm_id: ${JSON.stringify(data)}`);
        }
        return new ChronoVMTaskSandbox(vmId, { baseUrl, apiKey, timeoutSecs, fetchImpl });
    }
    static attach(vmId, options = {}) {
        const apiKey = options.apiKey ?? process.env.CHRONOVM_API_KEY ?? '';
        const baseUrl = (options.baseUrl ?? process.env.CHRONOVM_EDGE_URL ?? DEFAULT_BASE_URL).replace(/\/+$/, '');
        return new ChronoVMTaskSandbox(vmId, {
            baseUrl,
            apiKey,
            timeoutSecs: options.timeoutSecs ?? 120,
            fetchImpl: options.fetchImpl ?? fetch,
        });
    }
    async exec(cmd, timeoutSecs) {
        const data = await apiRequest(this.baseUrl, this.apiKey, this.fetchImpl, 'POST', `/edge/v1/sandboxes/${encodeURIComponent(this.vmId)}/exec`, { cmd, timeout_secs: timeoutSecs ?? this.timeoutSecs });
        const daemon = (typeof data.daemon === 'object' && data.daemon !== null
            ? data.daemon
            : {});
        const stdout = typeof daemon.clean_stdout === 'string'
            ? daemon.clean_stdout
            : String(daemon.stdout ?? '');
        return {
            ok: Boolean(data.ok ?? true) && Boolean(daemon.ok ?? true),
            vmId: this.vmId,
            exitCode: Number(daemon.exit_code ?? 0),
            stdout,
            stderr: String(daemon.stderr ?? ''),
            elapsedMs: Number(daemon.elapsed_ms ?? 0),
        };
    }
    async writeFile(filePath, content) {
        const b64 = Buffer.from(content, 'utf8').toString('base64');
        const res = await this.exec(`mkdir -p "$(dirname ${shellQuote(filePath)})" && printf %s ${shellQuote(b64)} | base64 -d > ${shellQuote(filePath)}`);
        if (!res.ok || res.exitCode !== 0) {
            throw new Error(`writeFile(${filePath}) failed: ${res.stderr || res.stdout}`);
        }
    }
    async readFile(filePath) {
        const res = await this.exec(`base64 -w 0 ${shellQuote(filePath)}`);
        if (!res.ok || res.exitCode !== 0) {
            throw new Error(`readFile(${filePath}) failed: ${res.stderr || res.stdout}`);
        }
        return Buffer.from(res.stdout.trim(), 'base64').toString('utf8');
    }
    async scale(opts) {
        const payload = {};
        if (opts.cpus !== undefined)
            payload.vcpus = opts.cpus;
        if (opts.memMib !== undefined)
            payload.mem_mib = opts.memMib;
        return apiRequest(this.baseUrl, this.apiKey, this.fetchImpl, 'POST', `/edge/v1/sandboxes/${encodeURIComponent(this.vmId)}/scale`, payload);
    }
    async sleep() {
        await apiRequest(this.baseUrl, this.apiKey, this.fetchImpl, 'POST', `/edge/v1/sandboxes/${encodeURIComponent(this.vmId)}/sleep`, {});
    }
    async wake() {
        await apiRequest(this.baseUrl, this.apiKey, this.fetchImpl, 'POST', `/edge/v1/sandboxes/${encodeURIComponent(this.vmId)}/wake`, {});
    }
    async destroy() {
        if (this.destroyed)
            return;
        this.destroyed = true;
        await apiRequest(this.baseUrl, this.apiKey, this.fetchImpl, 'DELETE', `/edge/v1/sandboxes/${encodeURIComponent(this.vmId)}`);
    }
}
export async function runInChronoVM(cmd, options = {}) {
    const sb = await ChronoVMTaskSandbox.create(options);
    try {
        return await sb.exec(cmd, options.timeoutSecs);
    }
    finally {
        await sb.destroy().catch(() => undefined);
    }
}
