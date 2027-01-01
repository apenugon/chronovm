/**
 * ChronoVM bare-metal AMD Zen 5 Linux 6.12 KVM microVM implementation of
 * Open Managed Agents' `SandboxPort` (`packages/sandbox/src/ports.ts`).
 */
const DEFAULT_BASE_URL = "https://chronovm.com";
const DEFAULT_WORKSPACE_ROOT = "/workspace";
function readEnv(key) {
    const proc = globalThis.process;
    return proc?.env?.[key];
}
function shellQuote(arg) {
    return `'${arg.replace(/'/g, `'\\''`)}'`;
}
function bytesToBase64(bytes) {
    let binary = "";
    for (let i = 0; i < bytes.length; i++) {
        binary += String.fromCharCode(bytes[i]);
    }
    return btoa(binary);
}
function base64ToBytes(b64) {
    const binary = atob(b64);
    const out = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i++) {
        out[i] = binary.charCodeAt(i);
    }
    return out;
}
export class ChronoVMSandboxExecutor {
    baseUrl;
    apiKey;
    template;
    vcpus;
    memMib;
    workspaceRoot;
    fetchImpl;
    envVars = {};
    commandSecrets = [];
    vmId;
    constructor(config = {}) {
        this.baseUrl = (config.baseUrl ??
            readEnv("CHRONOVM_URL") ??
            DEFAULT_BASE_URL).replace(/\/+$/, "");
        this.apiKey = config.apiKey ?? readEnv("CHRONOVM_API_KEY") ?? "";
        if (!this.apiKey) {
            throw new Error("CHRONOVM_API_KEY is required. Mint a free $5 starter key at " +
                "https://chronovm.com/studio?tab=billing&mode=register&utm_source=openma_chronovm " +
                "or POST https://chronovm.com/edge/v1/agent/trial for a $0.25 trial key.");
        }
        this.template = config.template ?? "base";
        this.vcpus = config.vcpus ?? 2;
        this.memMib = config.memMib ?? 1024;
        this.workspaceRoot = config.workspaceRoot ?? DEFAULT_WORKSPACE_ROOT;
        this.vmId = config.vmId ?? null;
        this.fetchImpl = config.fetchImpl ?? globalThis.fetch;
    }
    get id() {
        return this.vmId;
    }
    async request(method, path, body) {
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
            throw new Error(`chronovm: HTTP ${res.status} ${method} ${path}: ${detail}`);
        }
        return (await res.json());
    }
    async ensureSandbox() {
        if (this.vmId !== null)
            return this.vmId;
        const data = await this.request("POST", "/edge/v1/sandboxes", { template: this.template, vcpus: this.vcpus, mem_mib: this.memMib });
        const id = data.vm_id ?? data.id;
        if (!id)
            throw new Error("chronovm: create response missing vm_id");
        this.vmId = id;
        return id;
    }
    resolvePath(p) {
        if (p.startsWith("/"))
            return p;
        return `${this.workspaceRoot.replace(/\/+$/, "")}/${p}`;
    }
    async resolveWorkspaceRoot() {
        return this.workspaceRoot;
    }
    async setEnvVars(envVars) {
        Object.assign(this.envVars, envVars);
    }
    registerCommandSecrets(commandPrefix, secrets) {
        this.commandSecrets.push({ prefix: commandPrefix.trim(), secrets });
    }
    async setOutboundContext() {
        // Outbound network policy is enforced at the ChronoVM VMM virtio-net boundary.
    }
    async renewActivityTimeout() {
        // ChronoVM microVMs auto-sleep at $0/hr on idle and wake cleanly on demand.
    }
    async pause() {
        if (this.vmId === null)
            return;
        await this.request("POST", `/edge/v1/sandboxes/${encodeURIComponent(this.vmId)}/sleep`, {});
    }
    async resume() {
        if (this.vmId === null)
            return;
        const info = await this.request("GET", `/edge/v1/sandboxes/${encodeURIComponent(this.vmId)}`);
        const st = String(info.status ?? "").toLowerCase();
        if (st === "sleeping" || st === "paused" || st === "suspended") {
            await this.request("POST", `/edge/v1/sandboxes/${encodeURIComponent(this.vmId)}/wake`, {});
        }
    }
    async exec(command, timeoutMs) {
        const id = await this.ensureSandbox();
        const mergedEnv = { ...this.envVars };
        const trimmed = command.trimStart();
        for (const entry of this.commandSecrets) {
            if (trimmed === entry.prefix ||
                trimmed.startsWith(`${entry.prefix} `)) {
                Object.assign(mergedEnv, entry.secrets);
            }
        }
        const envPrefix = Object.entries(mergedEnv)
            .map(([k, v]) => `export ${k}=${shellQuote(v)}`)
            .join("; ");
        const inner = timeoutMs && timeoutMs > 0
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
        const data = await this.request("POST", `/edge/v1/sandboxes/${encodeURIComponent(id)}/exec`, { cmd: fullCmd });
        const daemon = data.daemon ?? {};
        const ok = Boolean(data.ok) && daemon.ok !== false;
        const stdout = String(daemon.clean_stdout ?? daemon.stdout ?? "");
        const stderr = String(daemon.stderr ?? "");
        if (!ok) {
            const code = Number(daemon.exit_code ?? 1) || 1;
            throw new Error(`chronovm: exec exited ${code}: ${stderr || stdout}`);
        }
        return stdout;
    }
    async readFileBytes(path) {
        const target = this.resolvePath(path);
        const out = await this.exec(`base64 -w 0 ${shellQuote(target)}`);
        return base64ToBytes(out.trim());
    }
    async readFile(path) {
        const bytes = await this.readFileBytes(path);
        return new TextDecoder().decode(bytes);
    }
    async writeFileBytes(path, bytes) {
        const target = this.resolvePath(path);
        const b64 = bytesToBase64(bytes);
        await this.exec(`mkdir -p "$(dirname ${shellQuote(target)})" && printf %s ${shellQuote(b64)} | base64 -d > ${shellQuote(target)}`);
        return target;
    }
    async writeFile(path, content) {
        return this.writeFileBytes(path, new TextEncoder().encode(content));
    }
    async destroy() {
        if (this.vmId === null)
            return;
        const id = this.vmId;
        this.vmId = null;
        await this.request("DELETE", `/edge/v1/sandboxes/${encodeURIComponent(id)}`);
    }
}
export function createChronoVMSandbox(config = {}) {
    return new ChronoVMSandboxExecutor(config);
}
