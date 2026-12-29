/**
 * @chronovm/sdk/compat — 1-line drop-in compatibility shims.
 *
 * Replace your import and nothing else changes:
 *
 *   // E2B:       import { Sandbox } from 'e2b';
 *   import { Sandbox } from '@chronovm/sdk/compat';            // E2B drop-in
 *
 *   // Daytona:   import { Sandbox as DaytonaSandbox } from '@daytona/sdk';
 *   import { DaytonaSandbox } from '@chronovm/sdk/compat';     // Daytona drop-in
 *
 *   // Fly.io Sprites:
 *   import { Sprite } from '@chronovm/sdk/compat';             // Fly Sprite drop-in
 *
 * Zero runtime dependencies — native fetch on Node >= 22.
 */
import { ChronoVMClient, Sandbox as ManagedSandbox, type ChronoVMClientOptions, type Json } from './index.js';
export { ChronoVMError, AdmissionDeniedError } from './index.js';
export type { Json, TurnResult } from './index.js';
export type { ChronoVMClientOptions };
/** Re-export the underlying managed sandbox for power users. */
export { ManagedSandbox };
interface ExecResult {
    stdout: string;
    stderr: string;
    exitCode: number;
    /** ChronoVM extension: VMM-measured wall time of the step, ms. */
    wallMs: number;
}
/** E2B-compatible command runner: `sbx.commands.run('ls')`. */
export declare class E2BCommands {
    private readonly sb;
    /** @internal */
    constructor(sb: ManagedSandbox);
    run(cmd: string, opts?: {
        timeoutMs?: number;
        user?: string;
        envs?: Record<string, string>;
        cwd?: string;
    }): Promise<ExecResult>;
}
/**
 * Drop-in replacement for `e2b.Sandbox` backed by ChronoVM deterministic microVMs.
 *
 * ```ts
 * const sandbox = await Sandbox.create();
 * const res = await sandbox.commands.run('echo hello');
 * console.log(res.stdout);
 * const child = await sandbox.fork({ branch: 'explore' });
 * await sandbox.kill();
 * ```
 */
export declare class Sandbox {
    readonly sandboxId: string;
    readonly client_id: string;
    readonly commands: E2BCommands;
    private readonly sb;
    /** @internal Prefer {@link Sandbox.create}. */
    constructor(sb: ManagedSandbox);
    /** E2B parity: `Sandbox.create({ template, envs, metadata, timeoutMs })`. */
    static create(opts?: {
        template?: string;
        envs?: Record<string, string>;
        metadata?: Record<string, string>;
        timeoutMs?: number;
    }, clientOptions?: ChronoVMClientOptions): Promise<Sandbox>;
    /** ChronoVM extension: deterministic named-branch fork (~1.5 ms Merkle CoW). */
    fork(opts?: {
        branch: string;
        budgetPct?: number;
    }): Promise<Sandbox>;
    /** E2B parity: terminate the microVM. */
    kill(): Promise<void>;
    /** ChronoVM extension: per-turn atomic time-travel rollback. */
    rollback(targetTurn: number): Promise<Json>;
    /** E2B parity: async context manager via `await using` / manual close. */
    close(): Promise<void>;
    [Symbol.asyncDispose](): Promise<void>;
}
/** Daytona-style process handle: `sbx.process.exec('ls')`. */
export declare class DaytonaProcess {
    private readonly sb;
    /** @internal */
    constructor(sb: ManagedSandbox);
    exec(command: string): Promise<ExecResult>;
}
/**
 * Drop-in replacement for a Daytona sandbox.
 *
 * ```ts
 * const daytona = new Daytona();
 * const sbx = await daytona.create();
 * await sbx.process.exec('echo hello');
 * await sbx.delete();
 * ```
 */
export declare class DaytonaSandbox {
    readonly id: string;
    readonly process: DaytonaProcess;
    readonly forkMs: number;
    private readonly client;
    private readonly sb;
    /** @internal Prefer {@link Daytona.create}. */
    constructor(client: ChronoVMClient, sb: ManagedSandbox);
    /** Daytona parity: `sandbox.runCode(...)` convenience wrapper. */
    runCode(code: string): Promise<ExecResult>;
    /** ChronoVM extension: sub-ms Merkle RAM checkpoint. */
    checkpoint(ckptId?: string): Promise<Json>;
    /** Daytona parity: delete the sandbox. */
    delete(): Promise<void>;
}
/** Daytona factory: `new Daytona().create()`. */
export declare class Daytona {
    private readonly client;
    constructor(options?: ChronoVMClientOptions);
    /** Create a Daytona-style sandbox from the coding-agent template. */
    create(): Promise<DaytonaSandbox>;
}
/** Sprite-style exec handle with awaited result. */
export interface SpriteExecResult {
    stdout: string;
    stderr: string;
    exitCode: number;
}
/**
 * Drop-in replacement for a Fly.io Sprite (microVM with a filesystem + exec).
 *
 * ```ts
 * const sprite = await Sprite.create();
 * await sprite.fs.write('/workspace/app.py', 'print("hi")');
 * const out = await sprite.exec('python3 /workspace/app.py');
 * await sprite.destroy();
 * ```
 */
export declare class Sprite {
    private readonly client;
    private readonly sb;
    readonly spriteName: string;
    /** @internal Prefer {@link Sprite.create}. */
    constructor(client: ChronoVMClient, sb: ManagedSandbox);
    /** Create a Sprite-backed microVM (optionally in an app org). */
    static create(opts?: {
        spriteName?: string;
        template?: string;
    }, clientOptions?: ChronoVMClientOptions): Promise<Sprite>;
    /** Get the Sprite name (Fly convention: lowercase DNS label). */
    get name(): string;
    /** Sprite filesystem API. */
    get fs(): SpriteFs;
    /** Run a command inside the Sprite microVM. */
    exec(cmd: string, opts?: {
        workdir?: string;
    }): Promise<SpriteExecResult>;
    /** ChronoVM extension: hibernate to $0.00/hr with RAM preserved. */
    hibernate(): Promise<Json>;
    /** ChronoVM extension: mint a scoped guest tunnel token. */
    tunnel(port?: number): Promise<Json>;
    /** Destroy the Sprite (stop the underlying microVM). */
    destroy(): Promise<void>;
}
/** Fly Sprite-style filesystem helpers. */
export declare class SpriteFs {
    private readonly sb;
    /** @internal */
    constructor(sb: ManagedSandbox);
    write(path: string, content: string): Promise<void>;
    read(path: string): Promise<string>;
    ls(path?: string): Promise<string>;
    remove(path: string): Promise<void>;
}
declare const _default: {
    Sandbox: typeof Sandbox;
    Daytona: typeof Daytona;
    DaytonaSandbox: typeof DaytonaSandbox;
    Sprite: typeof Sprite;
    SpriteFs: typeof SpriteFs;
};
export default _default;
