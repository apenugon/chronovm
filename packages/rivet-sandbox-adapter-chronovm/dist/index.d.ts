/**
 * Structural TypeScript contracts matching `@rivet-dev/sandbox-adapter` v0.5.x
 * (`packages/sandbox-adapter/src/index.ts`).
 */
export interface SandboxActorContext {
    readonly actorId: string;
    client(): unknown;
}
export interface SandboxExecOptions {
    cwd: string;
    env?: Record<string, string>;
    timeoutMs?: number;
    signal?: AbortSignal;
    onData?: (chunk: Uint8Array) => void;
}
export interface SandboxExecResult {
    exitCode: number | null;
    timedOut: boolean;
    stdout: string;
    stderr: string;
}
export interface Sandbox {
    readonly cwd: string;
    exec(command: string, options: SandboxExecOptions): Promise<SandboxExecResult>;
    readFile(path: string): Promise<Uint8Array>;
    writeFile(path: string, content: string): Promise<void>;
    mkdir(path: string): Promise<void>;
    stat(path: string): Promise<{
        isDirectory: boolean;
    }>;
    readdir(path: string): Promise<string[]>;
    exists(path: string): Promise<boolean>;
}
export interface SandboxProvider {
    readonly name: string;
    readonly cwd?: string;
    create(c: SandboxActorContext): Promise<string>;
    connect(c: SandboxActorContext, id: string): Promise<Sandbox | undefined>;
    suspend?(c: SandboxActorContext, id: string): Promise<void>;
    destroy?(c: SandboxActorContext, id: string): Promise<void>;
}
export interface ChronoVMProviderOptions {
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
    /** Absolute working directory inside the microVM. Defaults to `"/workspace"`. */
    cwd?: string;
    /** Optional custom `fetch` implementation. */
    fetchImpl?: typeof fetch;
}
/**
 * Runs a Rivet Actor's file and shell tools in a ChronoVM bare-metal AMD Zen 5
 * Linux 6.12 KVM microVM. Freezes at $0.00/hr on `suspend()` and wakes in
 * milliseconds on `connect()`.
 */
export declare function chronovmProvider(options?: ChronoVMProviderOptions): SandboxProvider;
