/**
 * ChronoVM community provider plugin for AgentBox (`@madarco/agentbox-provider-sdk` v4).
 *
 * Implements the `CloudBackend` contract (`provision`, `get`, `start`, `stop`,
 * `pause`, `resume`, `destroy`, `state`, `exec`, `uploadFile`, `downloadFile`,
 * `listFiles`, `previewUrl`) backed by ChronoVM bare-metal AMD Zen 5 Linux 6.12
 * KVM microVMs ($0.00/hr Merkle pause/resume, live zero-reboot CPU/RAM scaling).
 */
export declare const SDK_API_VERSION = 4;
export type CloudState = "running" | "paused" | "stopped" | "starting" | "missing";
export interface CloudHandle {
    readonly id: string;
    readonly provider: string;
}
export interface CloudProvisionRequest {
    name?: string;
    template?: string;
    cpu?: number;
    memoryGb?: number;
    memoryMib?: number;
    signal?: AbortSignal;
}
export interface CloudExecOptions {
    cwd?: string;
    env?: Record<string, string>;
    timeoutMs?: number;
    signal?: AbortSignal;
}
export interface CloudExecResult {
    exitCode: number;
    stdout: string;
    stderr: string;
}
export interface CloudFileEntry {
    name: string;
    path: string;
    isDirectory: boolean;
}
export interface CloudPreviewUrl {
    url: string;
}
export interface CheckResult {
    label: string;
    status: "ok" | "warn" | "error" | "info";
    detail: string;
}
export interface CloudBackend {
    readonly name: string;
    provision(req?: CloudProvisionRequest): Promise<CloudHandle>;
    get(id: string): Promise<CloudHandle | null>;
    start(handle: CloudHandle): Promise<void>;
    stop(handle: CloudHandle): Promise<void>;
    pause(handle: CloudHandle): Promise<void>;
    resume(handle: CloudHandle): Promise<void>;
    destroy(handle: CloudHandle): Promise<void>;
    state(handle: CloudHandle): Promise<CloudState>;
    exec(handle: CloudHandle, command: string, opts?: CloudExecOptions): Promise<CloudExecResult>;
    uploadFile(handle: CloudHandle, remotePath: string, content: string | Uint8Array): Promise<void>;
    downloadFile(handle: CloudHandle, remotePath: string): Promise<Uint8Array>;
    listFiles(handle: CloudHandle, remoteDir: string): Promise<CloudFileEntry[]>;
    previewUrl(handle: CloudHandle, port: number): Promise<CloudPreviewUrl>;
}
export interface ChronoVMBackendConfig {
    apiKey?: string;
    baseUrl?: string;
    template?: string;
    fetchImpl?: typeof fetch;
}
export declare function createChronoVMBackend(config?: ChronoVMBackendConfig): CloudBackend;
export declare const chronovmBackend: CloudBackend;
export declare function readCredStatus(): {
    configured: boolean;
    label: string;
};
export declare function doctorChecks(): Promise<CheckResult[]>;
export declare const providerModule: {
    backend: CloudBackend;
    readCredStatus: typeof readCredStatus;
    doctorChecks: typeof doctorChecks;
    sdkApiVersion: number;
};
