import type { SandboxCapabilities, SandboxCreateInput, SandboxDestroyInput, SandboxEnv, SandboxFs, SandboxGit, SandboxHandle, SandboxPorts, SandboxProcess, SandboxProvider, SandboxResumeInput } from "./types.js";
export type { ExecResult, ProcessOptions, SandboxCapabilities, SandboxChannel, SandboxCreateInput, SandboxDestroyInput, SandboxEnv, SandboxFs, SandboxFsOptions, SandboxGit, SandboxHandle, SandboxPorts, SandboxProcess, SandboxProvider, SandboxResumeInput, SpawnHandle, } from "./types.js";
export interface ChronoVMSandboxConfig {
    /** ChronoVM API key. Falls back to `process.env.CHRONOVM_API_KEY`. */
    apiKey?: string;
    /** ChronoVM Edge base URL. Defaults to `https://chronovm.com`. */
    baseUrl?: string;
    /** MicroVM template name. Defaults to `"base"`. */
    template?: string;
    /** vCPU count (1–32 on bare-metal AMD Zen 5). Defaults to `2`. */
    vcpus?: number;
    /** Memory in MiB. Defaults to `1024`. */
    memMib?: number;
    /** Workspace root inside the microVM. Defaults to `"/workspace"`. */
    workspaceRoot?: string;
    /** Optional custom `fetch` implementation (for tests or proxies). */
    fetchImpl?: typeof fetch;
}
export declare const DEFAULT_BASE_URL = "https://chronovm.com";
export declare const DEFAULT_WORKSPACE_ROOT = "/workspace";
export declare const CHRONOVM_CAPS: SandboxCapabilities;
declare class ChronoVMEdgeHttp {
    readonly baseUrl: string;
    private readonly apiKey;
    private readonly fetchImpl;
    constructor(config: ChronoVMSandboxConfig);
    request<T>(method: string, path: string, body?: unknown, signal?: AbortSignal): Promise<T>;
}
export declare class ChronoVMHandle implements SandboxHandle {
    readonly id: string;
    readonly provider = "chronovm";
    readonly workspaceRoot: string;
    readonly capabilities: SandboxCapabilities;
    readonly fs: SandboxFs;
    readonly git: SandboxGit;
    readonly process: SandboxProcess;
    readonly ports: SandboxPorts;
    readonly env: SandboxEnv;
    private readonly http;
    private readonly envVars;
    private readonly template;
    private readonly vcpus;
    private readonly memMib;
    constructor(opts: {
        id: string;
        http: ChronoVMEdgeHttp;
        workspaceRoot: string;
        envVars?: Record<string, string>;
        template: string;
        vcpus: number;
        memMib: number;
    });
    private resolvePath;
    private execCommand;
    fork: (options?: {
        signal?: AbortSignal;
    }) => Promise<SandboxHandle>;
    destroy(): Promise<void>;
}
export declare class ChronoVMSandboxProvider implements SandboxProvider {
    readonly name = "chronovm";
    private readonly http;
    private readonly template;
    private readonly vcpus;
    private readonly memMib;
    private readonly workspaceRoot;
    constructor(config?: ChronoVMSandboxConfig);
    capabilities(): SandboxCapabilities;
    create(input?: SandboxCreateInput): Promise<SandboxHandle>;
    resume(input: SandboxResumeInput): Promise<SandboxHandle | null>;
    destroy(input: SandboxDestroyInput): Promise<void>;
}
export declare function chronovmSandbox(config?: ChronoVMSandboxConfig): SandboxProvider;
