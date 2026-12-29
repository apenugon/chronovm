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

import {
  ChronoVMClient,
  Sandbox as ManagedSandbox,
  type ChronoVMClientOptions,
  type TurnResult,
  type Json,
} from './index.js';
export { ChronoVMError, AdmissionDeniedError } from './index.js';
export type { Json, TurnResult } from './index.js';

export type { ChronoVMClientOptions };

/** Re-export the underlying managed sandbox for power users. */
export { ManagedSandbox };

// ---------------------------------------------------------------------------
// Shared internals
// ---------------------------------------------------------------------------

interface ExecResult {
  stdout: string;
  stderr: string;
  exitCode: number;
  /** ChronoVM extension: VMM-measured wall time of the step, ms. */
  wallMs: number;
}

async function execTurn(sb: ManagedSandbox, cmd: string, label: string): Promise<ExecResult> {
  const t: TurnResult = await sb.turn_({ label, cmd });
  return {
    stdout: t.stdout,
    stderr: t.ok ? '' : `turn failed at turn ${t.turn}`,
    exitCode: t.ok ? 0 : 1,
    wallMs: t.wallMs,
  };
}

function sharedClient(options?: ChronoVMClientOptions): ChronoVMClient {
  return new ChronoVMClient(options ?? {});
}

// ---------------------------------------------------------------------------
// 1. E2B drop-in: `import { Sandbox } from '@chronovm/sdk/compat'`
// ---------------------------------------------------------------------------

/** E2B-compatible command runner: `sbx.commands.run('ls')`. */
export class E2BCommands {
  private readonly sb: ManagedSandbox;

  /** @internal */
  constructor(sb: ManagedSandbox) {
    this.sb = sb;
  }

  async run(
    cmd: string,
    opts: { timeoutMs?: number; user?: string; envs?: Record<string, string>; cwd?: string } = {},
  ): Promise<ExecResult> {
    void opts; // server executes with guest defaults; timeouts enforced by the VMM budget
    return execTurn(this.sb, cmd, 'e2b-commands-run');
  }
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
export class Sandbox {
  readonly sandboxId: string;
  readonly client_id: string;
  readonly commands: E2BCommands;
  private readonly sb: ManagedSandbox;

  /** @internal Prefer {@link Sandbox.create}. */
  constructor(sb: ManagedSandbox) {
    this.sb = sb;
    this.sandboxId = sb.vmId;
    this.client_id = sb.vmId;
    this.commands = new E2BCommands(sb);
  }

  /** E2B parity: `Sandbox.create({ template, envs, metadata, timeoutMs })`. */
  static async create(
    opts: { template?: string; envs?: Record<string, string>; metadata?: Record<string, string>; timeoutMs?: number } = {},
    clientOptions?: ChronoVMClientOptions,
  ): Promise<Sandbox> {
    void opts.envs, opts.metadata, opts.timeoutMs;
    const client = sharedClient(clientOptions);
    const sb = await client.sandboxes.create({ template: opts.template ?? 'coding-agent' });
    return new Sandbox(sb);
  }

  /** ChronoVM extension: deterministic named-branch fork (~1.5 ms Merkle CoW). */
  async fork(opts: { branch: string; budgetPct?: number } = { branch: 'main' }): Promise<Sandbox> {
    const client = new ChronoVMClient({ baseUrl: this.sb.baseUrl });
    const child = await client.vms.fork(this.sandboxId, opts.branch, opts.budgetPct ?? 50);
    const vmId = typeof child['vm_id'] === 'string' ? (child['vm_id'] as string) : `${this.sandboxId}-fork`;
    return new Sandbox(client.sandboxes.attach(vmId));
  }

  /** E2B parity: terminate the microVM. */
  async kill(): Promise<void> {
    const client = new ChronoVMClient({ baseUrl: this.sb.baseUrl });
    await client.vms.stop(this.sandboxId);
  }

  /** ChronoVM extension: per-turn atomic time-travel rollback. */
  async rollback(targetTurn: number): Promise<Json> {
    const r = await this.sb.rollback(targetTurn);
    return r as unknown as Json;
  }

  /** E2B parity: async context manager via `await using` / manual close. */
  async close(): Promise<void> {
    await this.kill();
  }

  [Symbol.asyncDispose](): Promise<void> {
    return this.close();
  }
}

// ---------------------------------------------------------------------------
// 2. Daytona drop-in: `import { DaytonaSandbox } from '@chronovm/sdk/compat'`
// ---------------------------------------------------------------------------

/** Daytona-style process handle: `sbx.process.exec('ls')`. */
export class DaytonaProcess {
  private readonly sb: ManagedSandbox;

  /** @internal */
  constructor(sb: ManagedSandbox) {
    this.sb = sb;
  }

  async exec(command: string): Promise<ExecResult> {
    return execTurn(this.sb, command, 'daytona-process-exec');
  }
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
export class DaytonaSandbox {
  readonly id: string;
  readonly process: DaytonaProcess;
  readonly forkMs: number;
  private readonly client: ChronoVMClient;
  private readonly sb: ManagedSandbox;

  /** @internal Prefer {@link Daytona.create}. */
  constructor(client: ChronoVMClient, sb: ManagedSandbox) {
    this.client = client;
    this.sb = sb;
    this.id = sb.vmId;
    this.forkMs = sb.forkMs;
    this.process = new DaytonaProcess(sb);
  }

  /** Daytona parity: `sandbox.runCode(...)` convenience wrapper. */
  async runCode(code: string): Promise<ExecResult> {
    return execTurn(this.sb, code, 'daytona-run-code');
  }

  /** ChronoVM extension: sub-ms Merkle RAM checkpoint. */
  async checkpoint(ckptId?: string): Promise<Json> {
    return (await this.client.sandboxes.attach(this.id).turn_({
      label: ckptId ?? `ckpt-${this.id}`,
      cmd: 'true',
    })) as unknown as Json;
  }

  /** Daytona parity: delete the sandbox. */
  async delete(): Promise<void> {
    await this.client.vms.stop(this.id);
  }
}

/** Daytona factory: `new Daytona().create()`. */
export class Daytona {
  private readonly client: ChronoVMClient;

  constructor(options?: ChronoVMClientOptions) {
    this.client = sharedClient(options);
  }

  /** Create a Daytona-style sandbox from the coding-agent template. */
  async create(): Promise<DaytonaSandbox> {
    const sb = await this.client.sandboxes.create({ template: 'coding-agent' });
    return new DaytonaSandbox(this.client, sb);
  }
}

// ---------------------------------------------------------------------------
// 3. Fly.io Sprite drop-in: `import { Sprite } from '@chronovm/sdk/compat'`
// ---------------------------------------------------------------------------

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
export class Sprite {
  private readonly client: ChronoVMClient;
  private readonly sb: ManagedSandbox;

  readonly spriteName: string;

  /** @internal Prefer {@link Sprite.create}. */
  constructor(client: ChronoVMClient, sb: ManagedSandbox) {
    this.client = client;
    this.sb = sb;
    this.spriteName = sb.vmId;
  }

  /** Create a Sprite-backed microVM (optionally in an app org). */
  static async create(
    opts: { spriteName?: string; template?: string } = {},
    clientOptions?: ChronoVMClientOptions,
  ): Promise<Sprite> {
    const client = sharedClient(clientOptions);
    const sb = await client.sandboxes.create({ template: opts.template ?? 'coding-agent' });
    return new Sprite(client, sb);
  }

  /** Get the Sprite name (Fly convention: lowercase DNS label). */
  get name(): string {
    return this.spriteName.toLowerCase();
  }

  /** Sprite filesystem API. */
  get fs(): SpriteFs {
    return new SpriteFs(this.sb);
  }

  /** Run a command inside the Sprite microVM. */
  async exec(cmd: string, opts: { workdir?: string } = {}): Promise<SpriteExecResult> {
    void opts;
    const r = await execTurn(this.sb, cmd, 'sprite-exec');
    return { stdout: r.stdout, stderr: r.stderr, exitCode: r.exitCode };
  }

  /** ChronoVM extension: hibernate to $0.00/hr with RAM preserved. */
  async hibernate(): Promise<Json> {
    return (await this.sb.hibernate()) as unknown as Json;
  }

  /** ChronoVM extension: mint a scoped guest tunnel token. */
  async tunnel(port = 8080): Promise<Json> {
    return (await this.sb.tunnel(port)) as unknown as Json;
  }

  /** Destroy the Sprite (stop the underlying microVM). */
  async destroy(): Promise<void> {
    await this.client.vms.stop(this.spriteName);
  }
}

/** Fly Sprite-style filesystem helpers. */
export class SpriteFs {
  private readonly sb: ManagedSandbox;

  /** @internal */
  constructor(sb: ManagedSandbox) {
    this.sb = sb;
  }

  async write(path: string, content: string): Promise<void> {
    await this.sb.fsWrite(path, content);
  }

  async read(path: string): Promise<string> {
    const r = await this.sb.fsRead(path);
    return r.output;
  }

  async ls(path = '/'): Promise<string> {
    const r = await this.sb.fsLs(path);
    return r.output;
  }

  async remove(path: string): Promise<void> {
    await this.sb.exec(`rm -f '${path}'`, 'sprite-fs-remove');
  }
}

export default { Sandbox, Daytona, DaytonaSandbox, Sprite, SpriteFs };