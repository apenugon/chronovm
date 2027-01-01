/**
 * Zero-dependency `SandboxProvider` adapter for Sim Studio backed by ChronoVM
 * bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.
 *
 * Implements the full Sim Studio provider surface (`create`, `runCommand`,
 * `writeFile`, `readFile`, `removeFile`, `listFiles`, `kill`, `extendLifetime`)
 * plus ChronoVM stateful hooks (`snapshot`, `fork`) using standard Web `fetch`.
 */
export interface RunCommandOptions {
    readonly envs?: Readonly<Record<string, string>>;
    readonly timeoutMs: number;
    readonly maxOutputBytes?: number;
    readonly signal?: AbortSignal;
}
export interface SandboxCommandResult {
    readonly stdout: string;
    readonly stderr: string;
    readonly exitCode: number;
    readonly timedOut?: boolean;
}
export interface SandboxDirectoryEntry {
    readonly path: string;
    readonly relativePath: string;
    readonly kind: 'file' | 'directory';
    readonly size: number;
}
export interface CreateSandboxOptions {
    readonly lifetimeMs?: number;
    readonly sessionKey?: string;
    readonly imageRef?: string;
}
export interface SandboxHandle {
    readonly sandboxId: string;
    readonly podAddress?: string;
    runCommand(command: string, options: RunCommandOptions): Promise<SandboxCommandResult>;
    readFile(path: string): Promise<string>;
    readFileWithLimit(path: string, options: {
        readonly maxBytes: number;
        readonly encoding: 'utf8' | 'base64';
        readonly signal?: AbortSignal;
    }): Promise<{
        readonly content: string;
        readonly byteLength: number;
    }>;
    writeFile(path: string, content: string | ArrayBuffer): Promise<void>;
    removeFile(path: string): Promise<void>;
    listFiles(path: string, options?: {
        readonly depth?: number;
    }): Promise<readonly SandboxDirectoryEntry[]>;
    kill(): Promise<void>;
    extendLifetime?(lifetimeMs: number): Promise<void>;
}
export interface SandboxProvider {
    readonly id: string;
    readonly dependencyStrategy: 'prebuilt' | 'runtime';
    resolveLifetimeMs(lifetimeMs: number): number;
    create(kind: 'code' | 'shell' | 'mothership' | 'doc' | 'pi', options?: CreateSandboxOptions): Promise<SandboxHandle>;
}
export interface ChronoVMOptions {
    /** ChronoVM API key (`cvm_...`). Defaults to `CHRONOVM_API_KEY`. */
    readonly apiKey?: string;
    /** ChronoVM Edge base URL. Defaults to `https://chronovm.com`. */
    readonly baseUrl?: string;
    /** Template name. Defaults to 'base'. */
    readonly template?: string;
    /** vCPUs (1..32). Defaults to 1. */
    readonly vcpus?: number;
    /** Memory in MiB (256..65536). Defaults to 2048. */
    readonly memoryMb?: number;
    /** Optional OCI image ref. */
    readonly ociImage?: string;
    /** Default HTTP timeout in ms. Defaults to 30000. */
    readonly timeoutMs?: number;
    /** Optional custom `fetch` implementation for tests/edge runtimes. */
    readonly fetchImpl?: typeof fetch;
}
export declare class ChronoVMError extends Error {
    readonly status: number;
    constructor(message: string, status: number);
}
export declare function createChronoVMSimProvider(options?: ChronoVMOptions): SandboxProvider;
export declare const chronovmProvider: SandboxProvider;
