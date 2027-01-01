/**
 * Structural TypeScript contracts matching `@tanstack/ai-sandbox` v1.x
 * (`packages/ai-sandbox/src/contracts.ts`).
 */
export interface SandboxCapabilities {
    fs: boolean;
    exec: boolean;
    env: boolean;
    ports: boolean;
    backgroundProcesses: boolean;
    writableStdin: boolean;
    killableProcesses: boolean;
    snapshots: boolean;
    networkPolicy: boolean;
    durableFilesystem: boolean;
    fork: boolean;
}
export interface ExecResult {
    stdout: string;
    stderr: string;
    exitCode: number;
}
export interface ProcessOptions {
    cwd?: string;
    env?: Record<string, string>;
    signal?: AbortSignal;
}
export interface SpawnHandle {
    readonly pid: number;
    readonly stdout: AsyncIterable<string>;
    readonly stderr: AsyncIterable<string>;
    readonly stdin: {
        write: (data: string) => Promise<void>;
        end: () => Promise<void>;
    };
    wait: () => Promise<number>;
    kill: (signal?: string | number) => Promise<void>;
}
export interface SandboxProcess {
    exec: (command: string, options?: ProcessOptions) => Promise<ExecResult>;
    spawn: (command: string, options?: ProcessOptions) => Promise<SpawnHandle>;
}
export interface SandboxFsOptions {
    signal?: AbortSignal;
}
export interface SandboxFs {
    read: (path: string, options?: SandboxFsOptions) => Promise<string>;
    readBytes: (path: string, options?: SandboxFsOptions) => Promise<Uint8Array>;
    write: (path: string, data: string | Uint8Array, options?: SandboxFsOptions) => Promise<void>;
    list: (path: string, options?: SandboxFsOptions) => Promise<Array<{
        name: string;
        path: string;
        type: "file" | "dir";
    }>>;
    mkdir: (path: string, options?: SandboxFsOptions) => Promise<void>;
    remove: (path: string, options?: SandboxFsOptions) => Promise<void>;
    rename: (from: string, to: string, options?: SandboxFsOptions) => Promise<void>;
    exists: (path: string, options?: SandboxFsOptions) => Promise<boolean>;
}
export interface SandboxGit {
    clone: (input: {
        url: string;
        dir?: string;
        ref?: string;
        auth?: {
            username?: string;
            token: string;
        };
        depth?: number | "full";
        signal?: AbortSignal;
    }) => Promise<void>;
    status: (dir?: string) => Promise<string>;
    add: (paths: Array<string>, dir?: string) => Promise<void>;
    commit: (message: string, dir?: string) => Promise<void>;
    push: (dir?: string, options?: {
        signal?: AbortSignal;
    }) => Promise<void>;
    pull: (dir?: string, options?: {
        signal?: AbortSignal;
    }) => Promise<void>;
    branch: (dir?: string) => Promise<string>;
}
export interface SandboxChannel {
    url: string;
    token?: string;
    headers?: Record<string, string>;
}
export interface SandboxPorts {
    expose: (port: number, options?: {
        signal?: AbortSignal;
    }) => Promise<SandboxChannel>;
    connect: (port: number, options?: {
        signal?: AbortSignal;
    }) => Promise<SandboxChannel>;
}
export interface SandboxEnv {
    set: (vars: Record<string, string>) => Promise<void>;
}
export interface SnapshotRef {
    id: string;
    label?: string;
}
export interface SandboxHandle {
    readonly id: string;
    readonly provider: string;
    readonly workspaceRoot?: string;
    readonly capabilities: SandboxCapabilities;
    readonly fs: SandboxFs;
    readonly git: SandboxGit;
    readonly process: SandboxProcess;
    readonly ports: SandboxPorts;
    readonly env: SandboxEnv;
    snapshot?: (label?: string, options?: {
        signal?: AbortSignal;
    }) => Promise<SnapshotRef>;
    fork?: (options?: {
        signal?: AbortSignal;
    }) => Promise<SandboxHandle>;
    destroy: () => Promise<void>;
}
export interface SandboxCreateInput {
    id?: string;
    workspace?: unknown;
    policy?: unknown;
    env?: Record<string, string>;
    signal?: AbortSignal;
    adapterName?: string;
}
export interface SandboxResumeInput {
    id: string;
    signal?: AbortSignal;
}
export interface SandboxDestroyInput {
    id: string;
    signal?: AbortSignal;
}
export interface SandboxProvider {
    readonly name: string;
    capabilities: () => SandboxCapabilities;
    create: (input: SandboxCreateInput) => Promise<SandboxHandle>;
    resume: (input: SandboxResumeInput) => Promise<SandboxHandle | null>;
    destroy: (input: SandboxDestroyInput) => Promise<void>;
}
