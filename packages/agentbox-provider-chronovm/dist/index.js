/**
 * ChronoVM community provider plugin for AgentBox (`@madarco/agentbox-provider-sdk` v4).
 *
 * Implements the `CloudBackend` contract (`provision`, `get`, `start`, `stop`,
 * `pause`, `resume`, `destroy`, `state`, `exec`, `uploadFile`, `downloadFile`,
 * `listFiles`, `previewUrl`) backed by ChronoVM bare-metal AMD Zen 5 Linux 6.12
 * KVM microVMs ($0.00/hr Merkle pause/resume, live zero-reboot CPU/RAM scaling).
 */
export const SDK_API_VERSION = 4;
const DEFAULT_BASE_URL = "https://chronovm.com";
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
function createHttp(config) {
    const baseUrl = (config.baseUrl ??
        readEnv("CHRONOVM_URL") ??
        DEFAULT_BASE_URL).replace(/\/+$/, "");
    const fetchImpl = config.fetchImpl ?? globalThis.fetch;
    const getKey = () => {
        const key = config.apiKey ?? readEnv("CHRONOVM_API_KEY") ?? "";
        if (!key) {
            throw new Error("CHRONOVM_API_KEY is required. Mint a free $5 starter key at " +
                "https://chronovm.com/studio?tab=billing&mode=register&utm_source=agentbox_chronovm " +
                "or POST https://chronovm.com/edge/v1/agent/trial for a $0.25 trial key.");
        }
        return key;
    };
    return {
        baseUrl,
        hasKey: () => Boolean(config.apiKey ?? readEnv("CHRONOVM_API_KEY")),
        async request(method, path, body, signal) {
            const res = await fetchImpl(`${baseUrl}${path}`, {
                method,
                headers: {
                    Authorization: `Bearer ${getKey()}`,
                    "Content-Type": "application/json",
                    "User-Agent": "agentbox-provider-chronovm/0.1.0",
                },
                body: body !== undefined ? JSON.stringify(body) : undefined,
                signal,
            });
            if (!res.ok) {
                const detail = await res.text().catch(() => "");
                throw new ChronoVMHttpError(res.status, `chronovm: HTTP ${res.status} ${method} ${path}: ${detail}`);
            }
            return (await res.json());
        },
    };
}
export function createChronoVMBackend(config = {}) {
    const http = createHttp(config);
    const defaultTemplate = config.template ?? "base";
    const mapStatus = (raw) => {
        const s = String(raw ?? "").toLowerCase();
        if (s === "running" || s === "active" || s === "ready")
            return "running";
        if (s === "sleeping" || s === "paused" || s === "suspended")
            return "paused";
        if (s === "starting" || s === "provisioning")
            return "starting";
        if (s === "stopped" || s === "destroyed" || s === "deleted")
            return "stopped";
        return "missing";
    };
    const backend = {
        name: "chronovm",
        async provision(req = {}) {
            const vcpus = Math.max(1, Math.min(32, Math.round(req.cpu ?? 2)));
            const memMib = req.memoryMib ?? Math.round((req.memoryGb ?? 1) * 1024);
            const payload = {
                template: req.template ?? defaultTemplate,
                vcpus,
                mem_mib: Math.max(256, Math.min(65536, memMib)),
            };
            if (req.name) {
                payload["vm_id"] = req.name.replace(/[^a-zA-Z0-9_-]/g, "-").slice(0, 48);
            }
            const data = await http.request("POST", "/edge/v1/sandboxes", payload, req.signal);
            const id = data.vm_id ?? data.id;
            if (!id)
                throw new Error("chronovm: provision missing vm_id");
            return { id, provider: "chronovm" };
        },
        async get(id) {
            try {
                const info = await http.request("GET", `/edge/v1/sandboxes/${encodeURIComponent(id)}`);
                const st = mapStatus(info.status);
                if (st === "stopped" || st === "missing")
                    return null;
                return { id, provider: "chronovm" };
            }
            catch (err) {
                if (err instanceof ChronoVMHttpError && err.status === 404)
                    return null;
                throw err;
            }
        },
        async state(handle) {
            try {
                const info = await http.request("GET", `/edge/v1/sandboxes/${encodeURIComponent(handle.id)}`);
                return mapStatus(info.status);
            }
            catch (err) {
                if (err instanceof ChronoVMHttpError && err.status === 404) {
                    return "missing";
                }
                throw err;
            }
        },
        async start(handle) {
            const st = await backend.state(handle);
            if (st === "paused") {
                await http.request("POST", `/edge/v1/sandboxes/${encodeURIComponent(handle.id)}/wake`, {});
            }
        },
        async stop(handle) {
            await backend.pause(handle);
        },
        async pause(handle) {
            try {
                await http.request("POST", `/edge/v1/sandboxes/${encodeURIComponent(handle.id)}/sleep`, {});
            }
            catch (err) {
                if (err instanceof ChronoVMHttpError && err.status === 404)
                    return;
                throw err;
            }
        },
        async resume(handle) {
            await backend.start(handle);
        },
        async destroy(handle) {
            try {
                await http.request("DELETE", `/edge/v1/sandboxes/${encodeURIComponent(handle.id)}`);
            }
            catch (err) {
                if (err instanceof ChronoVMHttpError && err.status === 404)
                    return;
                throw err;
            }
        },
        async exec(handle, command, opts) {
            const envPrefix = opts?.env
                ? Object.entries(opts.env)
                    .map(([k, v]) => `export ${k}=${shellQuote(v)}`)
                    .join("; ")
                : "";
            const cwdPrefix = opts?.cwd ? `cd ${shellQuote(opts.cwd)}` : "";
            let inner = command;
            if (opts?.timeoutMs && opts.timeoutMs > 0) {
                const secs = Math.max(1, Math.ceil(opts.timeoutMs / 1000));
                inner = `timeout ${secs}s sh -c ${shellQuote(command)}`;
            }
            const fullCmd = [envPrefix, cwdPrefix, inner].filter(Boolean).join(" && ");
            const data = await http.request("POST", `/edge/v1/sandboxes/${encodeURIComponent(handle.id)}/exec`, { cmd: fullCmd }, opts?.signal);
            const daemon = data.daemon ?? {};
            const ok = Boolean(data.ok) && daemon.ok !== false;
            const stdout = String(daemon.clean_stdout ?? daemon.stdout ?? "");
            const stderr = String(daemon.stderr ?? "");
            const exitCode = ok ? 0 : Number(daemon.exit_code ?? 1) || 1;
            return { exitCode, stdout, stderr };
        },
        async uploadFile(handle, remotePath, content) {
            const bytes = typeof content === "string"
                ? new TextEncoder().encode(content)
                : content;
            const b64 = bytesToBase64(bytes);
            const res = await backend.exec(handle, `mkdir -p "$(dirname ${shellQuote(remotePath)})" && printf %s ${shellQuote(b64)} | base64 -d > ${shellQuote(remotePath)}`);
            if (res.exitCode !== 0) {
                throw new Error(`chronovm: uploadFile failed for ${remotePath}: ${res.stderr || res.stdout}`);
            }
        },
        async downloadFile(handle, remotePath) {
            const res = await backend.exec(handle, `base64 -w 0 ${shellQuote(remotePath)}`);
            if (res.exitCode !== 0) {
                throw new Error(`chronovm: downloadFile failed for ${remotePath}: ${res.stderr || res.stdout}`);
            }
            return base64ToBytes(res.stdout.trim());
        },
        async listFiles(handle, remoteDir) {
            const res = await backend.exec(handle, `ls -1Ap ${shellQuote(remoteDir)}`);
            if (res.exitCode !== 0) {
                throw new Error(`chronovm: listFiles failed for ${remoteDir}: ${res.stderr || res.stdout}`);
            }
            const cleanDir = remoteDir.replace(/\/+$/, "");
            const entries = [];
            for (const line of res.stdout.split("\n")) {
                const trimmed = line.trim();
                if (!trimmed)
                    continue;
                const isDirectory = trimmed.endsWith("/");
                const name = isDirectory ? trimmed.slice(0, -1) : trimmed;
                if (!name)
                    continue;
                entries.push({
                    name,
                    path: `${cleanDir}/${name}`,
                    isDirectory,
                });
            }
            return entries;
        },
        async previewUrl(handle, port) {
            return {
                url: `${http.baseUrl}/edge/v1/sandboxes/${encodeURIComponent(handle.id)}/proxy/${port}`,
            };
        },
    };
    return backend;
}
export const chronovmBackend = createChronoVMBackend();
export function readCredStatus() {
    const configured = Boolean(readEnv("CHRONOVM_API_KEY"));
    return {
        configured,
        label: configured ? "CHRONOVM_API_KEY" : "missing CHRONOVM_API_KEY",
    };
}
export async function doctorChecks() {
    const cred = readCredStatus();
    return [
        {
            label: "sdk",
            status: "ok",
            detail: `agentbox provider API v${String(SDK_API_VERSION)}`,
        },
        {
            label: "credentials",
            status: cred.configured ? "ok" : "warn",
            detail: cred.configured
                ? "CHRONOVM_API_KEY configured"
                : "Set CHRONOVM_API_KEY (free $5 starter at https://chronovm.com/studio?tab=billing&mode=register&utm_source=agentbox_chronovm)",
        },
    ];
}
export const providerModule = {
    backend: chronovmBackend,
    readCredStatus,
    doctorChecks,
    sdkApiVersion: SDK_API_VERSION,
};
