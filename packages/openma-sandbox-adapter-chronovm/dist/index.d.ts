/**
 * ChronoVM bare-metal AMD Zen 5 Linux 6.12 KVM microVM implementation of
 * Open Managed Agents' `SandboxPort` (`packages/sandbox/src/ports.ts`).
 */
export interface SandboxPort {
    exec(command: string, timeout?: number): Promise<string>;
    resolveWorkspaceRoot?(): Promise<string>;
    setEnvVars?(envVars: Record<string, string>): Promise<void>;
    registerCommandSecrets?(commandPrefix: string, secrets: Record<string, string>): void;
    setOutboundContext?(opts: {
        tenantId: string;
        sessionId: string;
    }): Promise<void>;
    readFile(path: string): Promise<string>;
    readFileBytes?(path: string): Promise<Uint8Array>;
    writeFile(path: string, content: string): Promise<string>;
    writeFileBytes?(path: string, bytes: Uint8Array): Promise<string>;
    destroy?(): Promise<void>;
    renewActivityTimeout?(): Promise<void>;
}
export interface ChronoVMOpenMAConfig {
    apiKey?: string;
    baseUrl?: string;
    template?: string;
    vcpus?: number;
    memMib?: number;
    workspaceRoot?: string;
    vmId?: string;
    fetchImpl?: typeof fetch;
}
export declare class ChronoVMSandboxExecutor implements SandboxPort {
    private readonly baseUrl;
    private readonly apiKey;
    private readonly template;
    private readonly vcpus;
    private readonly memMib;
    private readonly workspaceRoot;
    private readonly fetchImpl;
    private readonly envVars;
    private readonly commandSecrets;
    private vmId;
    constructor(config?: ChronoVMOpenMAConfig);
    get id(): string | null;
    private request;
    private ensureSandbox;
    private resolvePath;
    resolveWorkspaceRoot(): Promise<string>;
    setEnvVars(envVars: Record<string, string>): Promise<void>;
    registerCommandSecrets(commandPrefix: string, secrets: Record<string, string>): void;
    setOutboundContext(): Promise<void>;
    renewActivityTimeout(): Promise<void>;
    pause(): Promise<void>;
    resume(): Promise<void>;
    exec(command: string, timeoutMs?: number): Promise<string>;
    readFileBytes(path: string): Promise<Uint8Array>;
    readFile(path: string): Promise<string>;
    writeFileBytes(path: string, bytes: Uint8Array): Promise<string>;
    writeFile(path: string, content: string): Promise<string>;
    destroy(): Promise<void>;
}
export declare function createChronoVMSandbox(config?: ChronoVMOpenMAConfig): ChronoVMSandboxExecutor;
