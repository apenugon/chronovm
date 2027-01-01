/**
 * Structural TypeScript contracts matching `@rivet-dev/sandbox-adapter` v0.5.x
 * (`packages/sandbox-adapter/src/index.ts`).
 */
const DEFAULT_BASE_URL = "https://chronovm.com";
const DEFAULT_CWD = "/workspace";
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
class ChronoVMHttpError extends Error {
    status;
    constructor(status, message) {
        super(message);
        this.status = status;
    }
}
class ChronoVMHttpClient {
    baseUrl;
    apiKey;
    fetchImpl;
    constructor(options) {
        const baseUrl = (options.baseUrl ??
            readEnv("CHRONOVM_URL") ??
            DEFAULT_BASE_URL).replace(/\/+$/, "");
        const parsed = new URL(baseUrl);
        const loopback = parsed.hostname === "localhost" || parsed.hostname === "127.0.0.1";
        if (parsed.protocol !== "https:" && !loopback) {
            throw new Error(`chronovm: baseUrl must use https (got ${parsed.protocol}//${parsed.host})`);
        }
        const apiKey = options.apiKey ?? readEnv("CHRONOVM_API_KEY") ?? "";
        if (!apiKey) {
            throw new Error("chronovm: CHRONOVM_API_KEY is required. Mint a free $5 starter key at " +
                "https://chronovm.com/edge/auth/github/start?utm_source=rivet_sandbox_adapter " +
                "or POST https://chronovm.com/edge/v1/agent/trial for a $0.25 trial key.");
        }
        this.baseUrl = baseUrl;
        this.apiKey = apiKey;
        this.fetchImpl = options.fetchImpl ?? globalThis.fetch;
    }
    async request(method, path, body, signal) {
        if (signal?.aborted) {
            throw new Error("aborted");
        }
        const res = await this.fetchImpl(`${this.baseUrl}${path}`, {
            method,
            headers: {
                Authorization: `Bearer ${this.apiKey}`,
                "Content-Type": "application/json",
                "User-Agent": "rivet-sandbox-adapter-chronovm/0.1.0",
            },
            body: body !== undefined ? JSON.stringify(body) : undefined,
            signal,
        });
        if (!res.ok) {
            const detail = await res.text().catch(() => "");
            throw new ChronoVMHttpError(res.status, `chronovm: HTTP ${res.status} ${method} ${path}: ${detail}`);
        }
        return (await res.json());
    }
}
async function execInVm(http, vmId, command, options) {
    if (options?.signal?.aborted) {
        throw new Error("aborted");
    }
    const envPrefix = options?.env
        ? Object.entries(options.env)
            .map(([k, v]) => `export ${k}=${shellQuote(v)}`)
            .join("; ")
        : "";
    const cwdPrefix = options?.cwd ? `cd ${shellQuote(options.cwd)}` : "";
    let inner = command;
    if (options?.timeoutMs && options.timeoutMs > 0) {
        const secs = Math.max(1, Math.ceil(options.timeoutMs / 1000));
        inner = `timeout ${secs}s sh -c ${shellQuote(command)}`;
    }
    const fullCmd = [envPrefix, cwdPrefix, inner].filter(Boolean).join(" && ");
    let data;
    try {
        data = await http.request("POST", `/edge/v1/sandboxes/${encodeURIComponent(vmId)}/exec`, { cmd: fullCmd }, options?.signal);
    }
    catch (err) {
        if (options?.signal?.aborted) {
            throw new Error("aborted");
        }
        throw err;
    }
    const daemon = data.daemon ?? {};
    const ok = Boolean(data.ok) && daemon.ok !== false;
    const stdout = String(daemon.clean_stdout ?? daemon.stdout ?? "");
    const stderr = String(daemon.stderr ?? "");
    const rawCode = ok ? 0 : Number(daemon.exit_code ?? 1) || 1;
    const timedOut = Boolean(options?.timeoutMs && options.timeoutMs > 0 && rawCode === 124);
    if (options?.onData) {
        const enc = new TextEncoder();
        if (stdout)
            options.onData(enc.encode(stdout));
        if (stderr)
            options.onData(enc.encode(stderr));
    }
    return {
        exitCode: timedOut ? null : rawCode,
        timedOut,
        stdout,
        stderr,
    };
}
function createChronoVMSandbox(http, vmId, cwd) {
    return {
        cwd,
        exec: (command, options) => execInVm(http, vmId, command, options),
        readFile: async (path) => {
            const res = await execInVm(http, vmId, `base64 -w 0 ${shellQuote(path)}`);
            if (res.exitCode !== 0) {
                throw new Error(`chronovm: readFile failed for ${path}: ${res.stderr || res.stdout}`);
            }
            return base64ToBytes(res.stdout.trim());
        },
        writeFile: async (path, content) => {
            const b64 = bytesToBase64(new TextEncoder().encode(content));
            const res = await execInVm(http, vmId, `mkdir -p "$(dirname ${shellQuote(path)})" && printf %s ${shellQuote(b64)} | base64 -d > ${shellQuote(path)}`);
            if (res.exitCode !== 0) {
                throw new Error(`chronovm: writeFile failed for ${path}: ${res.stderr || res.stdout}`);
            }
        },
        mkdir: async (path) => {
            const res = await execInVm(http, vmId, `mkdir -p ${shellQuote(path)}`);
            if (res.exitCode !== 0) {
                throw new Error(`chronovm: mkdir failed for ${path}: ${res.stderr || res.stdout}`);
            }
        },
        stat: async (path) => {
            const res = await execInVm(http, vmId, `if [ -d ${shellQuote(path)} ]; then echo DIR; elif [ -e ${shellQuote(path)} ]; then echo FILE; else exit 2; fi`);
            if (res.exitCode !== 0) {
                throw new Error(`chronovm: ENOENT ${path}`);
            }
            return { isDirectory: res.stdout.trim() === "DIR" };
        },
        readdir: async (path) => {
            const res = await execInVm(http, vmId, `ls -1A ${shellQuote(path)}`);
            if (res.exitCode !== 0) {
                throw new Error(`chronovm: readdir failed for ${path}: ${res.stderr || res.stdout}`);
            }
            return res.stdout
                .split("\n")
                .map((line) => line.trim())
                .filter(Boolean);
        },
        exists: async (path) => {
            const res = await execInVm(http, vmId, `test -e ${shellQuote(path)} && echo YES || echo NO`);
            return res.stdout.trim() === "YES";
        },
    };
}
/**
 * Runs a Rivet Actor's file and shell tools in a ChronoVM bare-metal AMD Zen 5
 * Linux 6.12 KVM microVM. Freezes at $0.00/hr on `suspend()` and wakes in
 * milliseconds on `connect()`.
 */
export function chronovmProvider(options = {}) {
    const cwd = options.cwd ?? DEFAULT_CWD;
    if (!cwd.startsWith("/")) {
        throw new Error(`chronovm cwd must be an absolute path, received ${cwd}`);
    }
    const template = options.template ?? "base";
    const vcpus = options.vcpus ?? 2;
    const memMib = options.memMib ?? 1024;
    let http;
    const client = () => {
        http ??= new ChronoVMHttpClient(options);
        return http;
    };
    return {
        name: "chronovm",
        cwd,
        create: async () => {
            const data = await client().request("POST", "/edge/v1/sandboxes", { template, vcpus, mem_mib: memMib });
            const id = data.vm_id ?? data.id;
            if (!id)
                throw new Error("chronovm: create response missing vm_id");
            return id;
        },
        connect: async (_c, id) => {
            let info;
            try {
                info = await client().request("GET", `/edge/v1/sandboxes/${encodeURIComponent(id)}`);
            }
            catch (err) {
                if (err instanceof ChronoVMHttpError && err.status === 404) {
                    return undefined;
                }
                throw err;
            }
            const status = String(info.status ?? "").toLowerCase();
            if (status === "stopped" || status === "destroyed" || status === "deleted") {
                return undefined;
            }
            if (status === "sleeping" || status === "paused" || status === "suspended") {
                try {
                    await client().request("POST", `/edge/v1/sandboxes/${encodeURIComponent(id)}/wake`, {});
                }
                catch (err) {
                    if (err instanceof ChronoVMHttpError && err.status === 404) {
                        return undefined;
                    }
                    throw err;
                }
            }
            const sbx = createChronoVMSandbox(client(), id, cwd);
            await sbx.mkdir(cwd);
            return sbx;
        },
        suspend: async (_c, id) => {
            try {
                await client().request("POST", `/edge/v1/sandboxes/${encodeURIComponent(id)}/sleep`, {});
            }
            catch (err) {
                if (err instanceof ChronoVMHttpError && err.status === 404)
                    return;
                throw err;
            }
        },
        destroy: async (_c, id) => {
            try {
                await client().request("DELETE", `/edge/v1/sandboxes/${encodeURIComponent(id)}`);
            }
            catch (err) {
                if (err instanceof ChronoVMHttpError && err.status === 404)
                    return;
                throw err;
            }
        },
    };
}
