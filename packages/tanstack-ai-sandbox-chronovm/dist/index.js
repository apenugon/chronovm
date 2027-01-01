export const DEFAULT_BASE_URL = "https://chronovm.com";
export const DEFAULT_WORKSPACE_ROOT = "/workspace";
export const CHRONOVM_CAPS = {
    fs: true,
    exec: true,
    env: true,
    ports: true,
    backgroundProcesses: false,
    writableStdin: false,
    killableProcesses: false,
    snapshots: false,
    networkPolicy: false,
    durableFilesystem: true,
    fork: true,
};
function readEnv(key) {
    const proc = globalThis.process;
    return proc?.env?.[key];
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
function shellQuote(arg) {
    return `'${arg.replace(/'/g, `'\\''`)}'`;
}
function assertHttps(baseUrl) {
    const parsed = new URL(baseUrl);
    const loopback = parsed.hostname === "localhost" || parsed.hostname === "127.0.0.1";
    if (parsed.protocol !== "https:" && !loopback) {
        throw new Error(`chronovm: baseUrl must use https (got ${parsed.protocol}//${parsed.host})`);
    }
}
class ChronoVMEdgeHttp {
    baseUrl;
    apiKey;
    fetchImpl;
    constructor(config) {
        const baseUrl = (config.baseUrl ??
            readEnv("CHRONOVM_URL") ??
            DEFAULT_BASE_URL).replace(/\/+$/, "");
        assertHttps(baseUrl);
        const apiKey = config.apiKey ?? readEnv("CHRONOVM_API_KEY") ?? "";
        if (!apiKey) {
            throw new Error("chronovm: CHRONOVM_API_KEY is required. Mint a free $5 starter key at " +
                "https://chronovm.com/edge/auth/github/start?utm_source=tanstack_ai_sandbox " +
                "or POST https://chronovm.com/edge/v1/agent/trial for a $0.25 trial key.");
        }
        this.baseUrl = baseUrl;
        this.apiKey = apiKey;
        this.fetchImpl = config.fetchImpl ?? globalThis.fetch;
    }
    async request(method, path, body, signal) {
        signal?.throwIfAborted();
        const res = await this.fetchImpl(`${this.baseUrl}${path}`, {
            method,
            headers: {
                Authorization: `Bearer ${this.apiKey}`,
                "Content-Type": "application/json",
                "User-Agent": "tanstack-ai-sandbox-chronovm/0.1.0",
            },
            body: body !== undefined ? JSON.stringify(body) : undefined,
            signal,
        });
        if (!res.ok) {
            const detail = await res.text().catch(() => "");
            throw new Error(`chronovm: HTTP ${res.status} ${method} ${path}: ${detail}`);
        }
        return (await res.json());
    }
}
export class ChronoVMHandle {
    id;
    provider = "chronovm";
    workspaceRoot;
    capabilities = CHRONOVM_CAPS;
    fs;
    git;
    process;
    ports;
    env;
    http;
    envVars;
    template;
    vcpus;
    memMib;
    constructor(opts) {
        this.id = opts.id;
        this.http = opts.http;
        this.workspaceRoot = opts.workspaceRoot;
        this.envVars = { ...(opts.envVars ?? {}) };
        this.template = opts.template;
        this.vcpus = opts.vcpus;
        this.memMib = opts.memMib;
        this.env = {
            set: async (vars) => {
                Object.assign(this.envVars, vars);
            },
        };
        this.process = {
            exec: (command, options) => this.execCommand(command, options),
            spawn: async () => {
                throw new Error("chronovm: backgroundProcesses/spawn is not supported (capabilities.backgroundProcesses=false); use process.exec.");
            },
        };
        this.fs = {
            read: async (path, options) => {
                const bytes = await this.fs.readBytes(path, options);
                return new TextDecoder().decode(bytes);
            },
            readBytes: async (path, options) => {
                const target = this.resolvePath(path);
                const res = await this.execCommand(`base64 -w 0 ${shellQuote(target)}`, { signal: options?.signal });
                if (res.exitCode !== 0) {
                    throw new Error(`chronovm: fs.read failed for ${target}: ${res.stderr || res.stdout}`);
                }
                return base64ToBytes(res.stdout.trim());
            },
            write: async (path, data, options) => {
                const target = this.resolvePath(path);
                const bytes = typeof data === "string" ? new TextEncoder().encode(data) : data;
                const b64 = bytesToBase64(bytes);
                const res = await this.execCommand(`mkdir -p "$(dirname ${shellQuote(target)})" && printf %s ${shellQuote(b64)} | base64 -d > ${shellQuote(target)}`, { signal: options?.signal });
                if (res.exitCode !== 0) {
                    throw new Error(`chronovm: fs.write failed for ${target}: ${res.stderr || res.stdout}`);
                }
            },
            list: async (path, options) => {
                const target = this.resolvePath(path);
                const res = await this.execCommand(`ls -1Ap ${shellQuote(target)}`, { signal: options?.signal });
                if (res.exitCode !== 0) {
                    throw new Error(`chronovm: fs.list failed for ${target}: ${res.stderr || res.stdout}`);
                }
                const entries = [];
                const base = target.replace(/\/+$/, "");
                for (const line of res.stdout.split("\n")) {
                    const trimmed = line.trim();
                    if (!trimmed)
                        continue;
                    const isDir = trimmed.endsWith("/");
                    const name = isDir ? trimmed.slice(0, -1) : trimmed;
                    if (!name)
                        continue;
                    entries.push({
                        name,
                        path: `${base}/${name}`,
                        type: isDir ? "dir" : "file",
                    });
                }
                return entries;
            },
            mkdir: async (path, options) => {
                const target = this.resolvePath(path);
                const res = await this.execCommand(`mkdir -p ${shellQuote(target)}`, {
                    signal: options?.signal,
                });
                if (res.exitCode !== 0) {
                    throw new Error(`chronovm: fs.mkdir failed: ${res.stderr || res.stdout}`);
                }
            },
            remove: async (path, options) => {
                const target = this.resolvePath(path);
                const res = await this.execCommand(`rm -rf ${shellQuote(target)}`, {
                    signal: options?.signal,
                });
                if (res.exitCode !== 0) {
                    throw new Error(`chronovm: fs.remove failed: ${res.stderr || res.stdout}`);
                }
            },
            rename: async (from, to, options) => {
                const src = this.resolvePath(from);
                const dst = this.resolvePath(to);
                const res = await this.execCommand(`mkdir -p "$(dirname ${shellQuote(dst)})" && mv ${shellQuote(src)} ${shellQuote(dst)}`, { signal: options?.signal });
                if (res.exitCode !== 0) {
                    throw new Error(`chronovm: fs.rename failed: ${res.stderr || res.stdout}`);
                }
            },
            exists: async (path, options) => {
                const target = this.resolvePath(path);
                const res = await this.execCommand(`test -e ${shellQuote(target)} && echo YES || echo NO`, { signal: options?.signal });
                return res.stdout.trim() === "YES";
            },
        };
        this.git = {
            clone: async (input) => {
                const dir = this.resolvePath(input.dir ?? this.workspaceRoot);
                const depthArg = input.depth && input.depth !== "full"
                    ? `--depth ${Number(input.depth)}`
                    : "";
                const refArg = input.ref ? `--branch ${shellQuote(input.ref)}` : "";
                let cloneUrl = input.url;
                if (input.auth?.token && cloneUrl.startsWith("https://")) {
                    const user = encodeURIComponent(input.auth.username ?? "x-access-token");
                    const tok = encodeURIComponent(input.auth.token);
                    cloneUrl = cloneUrl.replace("https://", `https://${user}:${tok}@`);
                }
                const res = await this.execCommand(`git clone ${depthArg} ${refArg} ${shellQuote(cloneUrl)} ${shellQuote(dir)}`, { signal: input.signal });
                if (res.exitCode !== 0) {
                    throw new Error(`chronovm: git.clone failed: ${res.stderr || res.stdout}`);
                }
            },
            status: async (dir) => {
                const res = await this.execCommand("git status --short", {
                    cwd: this.resolvePath(dir ?? this.workspaceRoot),
                });
                return res.stdout;
            },
            add: async (paths, dir) => {
                const args = paths.map(shellQuote).join(" ");
                const res = await this.execCommand(`git add ${args}`, {
                    cwd: this.resolvePath(dir ?? this.workspaceRoot),
                });
                if (res.exitCode !== 0) {
                    throw new Error(`chronovm: git.add failed: ${res.stderr || res.stdout}`);
                }
            },
            commit: async (message, dir) => {
                const res = await this.execCommand(`git commit -m ${shellQuote(message)}`, { cwd: this.resolvePath(dir ?? this.workspaceRoot) });
                if (res.exitCode !== 0) {
                    throw new Error(`chronovm: git.commit failed: ${res.stderr || res.stdout}`);
                }
            },
            push: async (dir, options) => {
                const res = await this.execCommand("git push", {
                    cwd: this.resolvePath(dir ?? this.workspaceRoot),
                    signal: options?.signal,
                });
                if (res.exitCode !== 0) {
                    throw new Error(`chronovm: git.push failed: ${res.stderr || res.stdout}`);
                }
            },
            pull: async (dir, options) => {
                const res = await this.execCommand("git pull", {
                    cwd: this.resolvePath(dir ?? this.workspaceRoot),
                    signal: options?.signal,
                });
                if (res.exitCode !== 0) {
                    throw new Error(`chronovm: git.pull failed: ${res.stderr || res.stdout}`);
                }
            },
            branch: async (dir) => {
                const res = await this.execCommand("git rev-parse --abbrev-ref HEAD", {
                    cwd: this.resolvePath(dir ?? this.workspaceRoot),
                });
                return res.stdout.trim();
            },
        };
        this.ports = {
            expose: async (port) => ({
                url: `${this.http.baseUrl}/edge/v1/sandboxes/${encodeURIComponent(this.id)}/proxy/${port}`,
            }),
            connect: async (port) => ({
                url: `${this.http.baseUrl}/edge/v1/sandboxes/${encodeURIComponent(this.id)}/proxy/${port}`,
            }),
        };
    }
    resolvePath(p) {
        if (p.startsWith("/"))
            return p;
        return `${this.workspaceRoot.replace(/\/+$/, "")}/${p}`;
    }
    async execCommand(command, options) {
        const mergedEnv = { ...this.envVars, ...(options?.env ?? {}) };
        const envPrefix = Object.entries(mergedEnv)
            .map(([k, v]) => `export ${k}=${shellQuote(v)}`)
            .join("; ");
        const cwdPrefix = options?.cwd ? `cd ${shellQuote(options.cwd)}` : "";
        const parts = [envPrefix, cwdPrefix, command].filter(Boolean);
        const fullCmd = parts.join(" && ");
        const data = await this.http.request("POST", `/edge/v1/sandboxes/${encodeURIComponent(this.id)}/exec`, { cmd: fullCmd }, options?.signal);
        const daemon = data.daemon ?? {};
        const ok = Boolean(data.ok) && daemon.ok !== false;
        const stdout = String(daemon.clean_stdout ?? daemon.stdout ?? "");
        const stderr = String(daemon.stderr ?? "");
        const exitCode = ok ? 0 : Number(daemon.exit_code ?? 1) || 1;
        return { stdout, stderr, exitCode };
    }
    fork = async (options) => {
        const data = await this.http.request("POST", "/edge/v1/sandboxes", {
            template: this.template,
            parent_vm_id: this.id,
            vcpus: this.vcpus,
            mem_mib: this.memMib,
        }, options?.signal);
        const forkedId = data.vm_id ?? data.id;
        if (!forkedId) {
            throw new Error("chronovm: fork response missing vm_id");
        }
        return new ChronoVMHandle({
            id: forkedId,
            http: this.http,
            workspaceRoot: this.workspaceRoot,
            envVars: { ...this.envVars },
            template: this.template,
            vcpus: this.vcpus,
            memMib: this.memMib,
        });
    };
    async destroy() {
        await this.http.request("DELETE", `/edge/v1/sandboxes/${encodeURIComponent(this.id)}`);
    }
}
export class ChronoVMSandboxProvider {
    name = "chronovm";
    http;
    template;
    vcpus;
    memMib;
    workspaceRoot;
    constructor(config = {}) {
        this.http = new ChronoVMEdgeHttp(config);
        this.template = config.template ?? "base";
        this.vcpus = config.vcpus ?? 2;
        this.memMib = config.memMib ?? 1024;
        this.workspaceRoot = config.workspaceRoot ?? DEFAULT_WORKSPACE_ROOT;
    }
    capabilities() {
        return CHRONOVM_CAPS;
    }
    async create(input = {}) {
        const payload = {
            template: this.template,
            vcpus: this.vcpus,
            mem_mib: this.memMib,
        };
        if (input.id) {
            payload["vm_id"] = input.id.replace(/[^a-zA-Z0-9_-]/g, "-").slice(0, 48);
        }
        const data = await this.http.request("POST", "/edge/v1/sandboxes", payload, input.signal);
        const id = data.vm_id ?? data.id;
        if (!id) {
            throw new Error("chronovm: create response missing vm_id");
        }
        return new ChronoVMHandle({
            id,
            http: this.http,
            workspaceRoot: this.workspaceRoot,
            envVars: input.env,
            template: this.template,
            vcpus: this.vcpus,
            memMib: this.memMib,
        });
    }
    async resume(input) {
        let info;
        try {
            info = await this.http.request("GET", `/edge/v1/sandboxes/${encodeURIComponent(input.id)}`, undefined, input.signal);
        }
        catch (err) {
            if (err instanceof Error && err.message.includes("HTTP 404")) {
                return null;
            }
            throw err;
        }
        const status = String(info.status ?? "").toLowerCase();
        if (status === "stopped" || status === "destroyed" || status === "deleted") {
            return null;
        }
        if (status === "sleeping" || status === "paused" || status === "suspended") {
            try {
                await this.http.request("POST", `/edge/v1/sandboxes/${encodeURIComponent(input.id)}/wake`, {}, input.signal);
            }
            catch (err) {
                if (err instanceof Error && err.message.includes("HTTP 404")) {
                    return null;
                }
                throw err;
            }
        }
        return new ChronoVMHandle({
            id: input.id,
            http: this.http,
            workspaceRoot: this.workspaceRoot,
            template: this.template,
            vcpus: this.vcpus,
            memMib: this.memMib,
        });
    }
    async destroy(input) {
        await this.http.request("DELETE", `/edge/v1/sandboxes/${encodeURIComponent(input.id)}`, undefined, input.signal);
    }
}
export function chronovmSandbox(config = {}) {
    return new ChronoVMSandboxProvider(config);
}
