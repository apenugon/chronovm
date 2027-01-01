export interface ChronoVMTaskOptions {
    /** ChronoVM API key (defaults to CHRONOVM_API_KEY env var). */
    apiKey?: string;
    /** ChronoVM Edge API base URL (defaults to https://chronovm.com). */
    baseUrl?: string;
    /** MicroVM template name (default: 'base'). */
    template?: string;
    /** Initial vCPUs (1..32, default: 2). */
    cpus?: number;
    /** Initial RAM in MiB (256..65536, default: 2048). */
    memMib?: number;
    /** Default execution timeout in seconds (default: 120). */
    timeoutSecs?: number;
    /** Optional custom fetch implementation (useful for tests). */
    fetchImpl?: typeof fetch;
}
export interface TaskExecResult {
    ok: boolean;
    vmId: string;
    exitCode: number;
    stdout: string;
    stderr: string;
    elapsedMs: number;
}
export declare class ChronoVMTaskSandbox {
    readonly vmId: string;
    private readonly baseUrl;
    private readonly apiKey;
    private readonly timeoutSecs;
    private readonly fetchImpl;
    private destroyed;
    constructor(vmId: string, opts: {
        baseUrl: string;
        apiKey: string;
        timeoutSecs: number;
        fetchImpl: typeof fetch;
    });
    static create(options?: ChronoVMTaskOptions): Promise<ChronoVMTaskSandbox>;
    static attach(vmId: string, options?: ChronoVMTaskOptions): ChronoVMTaskSandbox;
    exec(cmd: string, timeoutSecs?: number): Promise<TaskExecResult>;
    writeFile(filePath: string, content: string): Promise<void>;
    readFile(filePath: string): Promise<string>;
    scale(opts: {
        cpus?: number;
        memMib?: number;
    }): Promise<Record<string, unknown>>;
    sleep(): Promise<void>;
    wake(): Promise<void>;
    destroy(): Promise<void>;
}
export declare function runInChronoVM(cmd: string, options?: ChronoVMTaskOptions): Promise<TaskExecResult>;
