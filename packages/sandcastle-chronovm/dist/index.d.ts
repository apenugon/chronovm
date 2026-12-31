import { type IsolatedSandboxProvider } from "@ai-hero/sandcastle";
export interface ChronoVMExecResponse {
    readonly stdout: string;
    readonly stderr: string;
    readonly exitCode: number;
}
export interface ChronoVMTransport {
    createSandbox(opts: {
        template: string;
        vcpus: number;
        memMib: number;
    }): Promise<{
        vmId: string;
    }>;
    exec(vmId: string, cmd: string, opts?: {
        timeoutSecs?: number;
        signal?: AbortSignal;
    }): Promise<ChronoVMExecResponse>;
    deleteSandbox(vmId: string): Promise<void>;
}
export interface ChronoVMSandcastleOptions {
    /** ChronoVM API key (`cvm_org_*` or `cvm_trk_*`). Defaults to `process.env.CHRONOVM_API_KEY`. */
    readonly apiKey?: string;
    /** ChronoVM Edge base URL. Defaults to `process.env.CHRONOVM_EDGE_URL || "https://chronovm.com"`. */
    readonly baseUrl?: string;
    /** MicroVM template name (e.g. `"base"`, `"coding-agent"`, `"smp-4vcpu"`). Defaults to `"base"`. */
    readonly template?: string;
    /** vCPU count (1..32). Defaults to `4`. */
    readonly vcpus?: number;
    /** RAM in MiB (256..65536). Defaults to `4096`. */
    readonly memMib?: number;
    /** Worktree mount directory inside the microVM. Defaults to `"/workspace"`. */
    readonly worktreePath?: string;
    /** Default command timeout in seconds. Defaults to `120`. */
    readonly timeoutSecs?: number;
    /** Static environment variables injected into every sandbox created by this provider. */
    readonly env?: Record<string, string>;
    /** Optional custom transport for unit testing or custom routing. */
    readonly transport?: ChronoVMTransport;
}
/**
 * Create a Sandcastle `IsolatedSandboxProvider` backed by ChronoVM bare-metal
 * AMD Zen 5 Linux 6.12 KVM microVMs.
 *
 * @example
 * ```ts
 * import { run } from "@ai-hero/sandcastle";
 * import { chronovm } from "sandcastle-chronovm";
 *
 * await run({
 *   sandbox: chronovm({ template: "base", vcpus: 4, memMib: 4096 }),
 *   agent,
 *   prompt: "Fix failing tests",
 * });
 * ```
 */
export declare function chronovm(options?: ChronoVMSandcastleOptions): IsolatedSandboxProvider;
export default chronovm;
