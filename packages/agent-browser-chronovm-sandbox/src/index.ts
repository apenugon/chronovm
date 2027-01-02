/**
 * agent-browser-chronovm-sandbox — Adapter #72.
 *
 * Zero-dependency strict TypeScript microVM sandbox adapter for
 * vercel-labs/agent-browser (`@agent-browser/sandbox` contract), backed by
 * ChronoVM bare-metal AMD Zen 5 Linux 6.12 KVM microVMs running the
 * `desktop-agent` template with Chromium pre-installed.
 *
 * Each session is a hardware-isolated microVM: warm browser states are
 * captured via Merkle CoW `snapshot()` and forked via `ChronoVmAgentBrowserSandbox.fork()`
 * (~10 ms); idle sessions hibernate at $0/hr via `sleep()`/`wake()`.
 */

import {
  ChronoVmAgentBrowserError,
  ChronoVmEdgeClient,
  shellQuote
} from './client.js';
import type { ChronoVmAgentBrowserOptions } from './client.js';

export {
  ChronoVmAgentBrowserError,
  ChronoVmEdgeClient,
  shellQuote,
  utf8ToBase64,
  base64ToUtf8
} from './client.js';
export type {
  ChronoVmAgentBrowserOptions,
  ExecResult,
  CreateVmResult
} from './client.js';

// ---------------------------------------------------------------------------
// @agent-browser/sandbox contract (verbatim upstream interface shapes)
// ---------------------------------------------------------------------------

export interface SandboxCommand {
  readonly exitCode: number;
  stderr(): Promise<string>;
  stdout(): Promise<string>;
}

export interface SandboxSession {
  readonly sandboxId: string;
  runCommand(command: string, args?: readonly string[]): Promise<SandboxCommand>;
  snapshot(): Promise<{ readonly snapshotId: string }>;
  stop(): Promise<void>;
}

export interface SnapshotResult {
  readonly snapshotId: string;
}

/** Result of a structured `runAgentBrowser` invocation. */
export interface AgentBrowserCommandResult {
  readonly exitCode: number;
  readonly stdout: string;
  readonly stderr: string;
  readonly command: string;
  /** Parsed JSON payload when `opts.json` was set and stdout was valid JSON. */
  readonly json?: unknown;
}

export interface RunAgentBrowserOptions {
  /** Named agent-browser daemon session to attach to. */
  readonly session?: string;
  /** Emit machine-readable JSON output. */
  readonly json?: boolean;
  /** Extra environment variables for the invocation. */
  readonly env?: Record<string, string>;
  /** Working directory inside the microVM. */
  readonly cwd?: string;
}

const utf8Encoder = new TextEncoder();

/**
 * ChronoVM-native `SandboxSession` implementation for vercel-labs/agent-browser.
 *
 * Use `ChronoVmAgentBrowserSandbox.create()` to boot a fresh
 * `desktop-agent` microVM, or `ChronoVmAgentBrowserSandbox.fork(snapshotId)`
 * to warm-start from a Merkle CoW snapshot.
 */
export class ChronoVmAgentBrowserSandbox implements SandboxSession {
  private readonly client: ChronoVmEdgeClient;
  private readonly vmId: string;
  private stopped = false;

  private constructor(client: ChronoVmEdgeClient, vmId: string) {
    this.client = client;
    this.vmId = vmId;
  }

  /** Public ChronoVM sandbox id (`sbx-...`). */
  get sandboxId(): string {
    return this.vmId;
  }

  /**
   * Boot a fresh hardware-isolated microVM. Defaults: `desktop-agent`
   * template (Chromium pre-installed), 4 vCPUs, 4096 MiB, chronovm.com.
   */
  static async create(
    options: ChronoVmAgentBrowserOptions = {}
  ): Promise<ChronoVmAgentBrowserSandbox> {
    const client = new ChronoVmEdgeClient(options);
    const res = await client.create();
    return new ChronoVmAgentBrowserSandbox(client, res.vmId);
  }

  /**
   * Fork a fresh microVM from a Merkle CoW snapshot by passing
   * `template: snapshotId` to `POST /edge/v1/sandboxes` (warm Chromium,
   * logged-in state preserved).
   */
  static async fork(
    snapshotId: string,
    options: ChronoVmAgentBrowserOptions = {}
  ): Promise<ChronoVmAgentBrowserSandbox> {
    if (!snapshotId.trim()) {
      throw new ChronoVmAgentBrowserError('snapshotId is required for fork()', 400);
    }
    const client = new ChronoVmEdgeClient(options);
    const res = await client.fork(snapshotId);
    return new ChronoVmAgentBrowserSandbox(client, res.vmId);
  }

  private requireAlive(): void {
    if (this.stopped) {
      throw new ChronoVmAgentBrowserError(
        `sandbox ${this.vmId} is stopped`,
        409
      );
    }
  }

  // -------------------------------------------------------------------------
  // @agent-browser/sandbox contract
  // -------------------------------------------------------------------------

  /**
   * Run a shell command inside the microVM. `command` + `args` are each
   * POSIX single-quoted, so arguments round-trip with spaces/globs intact.
   */
  async runCommand(
    command: string,
    args?: readonly string[]
  ): Promise<SandboxCommand> {
    this.requireAlive();
    const parts = [command, ...(args ?? [])].map(shellQuote);
    const result = await this.client.exec(this.vmId, parts.join(' '));
    const stdout = result.stdout;
    const stderr = result.stderr;
    return {
      exitCode: result.exitCode,
      stdout: async () => stdout,
      stderr: async () => stderr
    };
  }

  /**
   * Capture a live RAM+disk Merkle CoW checkpoint (`POST .../checkpoint`).
   * Feed the id to `ChronoVmAgentBrowserSandbox.fork()` for ~10 ms warm forks.
   */
  async snapshot(): Promise<SnapshotResult> {
    this.requireAlive();
    const snapshotId = await this.client.checkpoint(this.vmId);
    return { snapshotId };
  }

  /** Destroy the microVM. Idempotent: 404 counts as success. */
  async stop(): Promise<void> {
    if (this.stopped) return;
    this.stopped = true;
    try {
      await this.client.destroy(this.vmId);
    } catch (err) {
      if (err instanceof ChronoVmAgentBrowserError && err.status === 404) {
        return;
      }
      throw err;
    }
  }

  // -------------------------------------------------------------------------
  // ChronoVM-native extensions
  // -------------------------------------------------------------------------

  /**
   * Build a safely shell-quoted `agent-browser` invocation and run it.
   * Handles `--session <name>`, `--json`, `env` (exported before the call),
   * and `cwd` (`cd ... || exit $?`).
   */
  async runAgentBrowser(
    args: readonly string[],
    opts: RunAgentBrowserOptions = {}
  ): Promise<AgentBrowserCommandResult> {
    this.requireAlive();
    if (args.length === 0) {
      throw new ChronoVmAgentBrowserError('runAgentBrowser requires at least one argument', 400);
    }

    const argv: string[] = ['agent-browser'];
    if (opts.session) {
      argv.push('--session', opts.session);
    }
    if (opts.json) {
      argv.push('--json');
    }
    argv.push(...args);

    const scriptParts: string[] = [];
    if (opts.cwd) {
      scriptParts.push(`cd ${shellQuote(opts.cwd)} || exit $?`);
    }
    if (opts.env) {
      for (const [k, v] of Object.entries(opts.env)) {
        scriptParts.push(`export ${k}=${shellQuote(v)}`);
      }
    }
    scriptParts.push(argv.map(shellQuote).join(' '));

    const result = await this.client.exec(this.vmId, scriptParts.join('\n'));
    let json: unknown;
    if (opts.json) {
      const trimmed = result.stdout.trim();
      if (trimmed) {
        try {
          json = JSON.parse(trimmed);
        } catch {
          json = undefined;
        }
      }
    }
    return {
      exitCode: result.exitCode,
      stdout: result.stdout,
      stderr: result.stderr,
      command: argv.map(shellQuote).join(' '),
      ...(json !== undefined ? { json } : {})
    };
  }

  /**
   * Write a file inside the microVM. ALWAYS base64 round-trip on the wire
   * with POSIX single-quoted paths and `mkdir -p "$(dirname ...)"`, so binary
   * content, tabs and non-ASCII UTF-8 survive verbatim.
   */
  async writeFile(path: string, content: string | Uint8Array): Promise<void> {
    this.requireAlive();
    const bytes =
      typeof content === 'string' ? utf8Encoder.encode(content) : content;
    await this.client.writeFile(this.vmId, path, bytes);
  }

  /** Read a file from the microVM as raw bytes (base64 round-trip on the wire). */
  async readFile(path: string): Promise<Uint8Array> {
    this.requireAlive();
    return this.client.readFileBytes(this.vmId, path);
  }

  /** Read a file from the microVM as a UTF-8 string (whitespace-stripped base64 decode). */
  async readFileText(path: string): Promise<string> {
    const bytes = await this.readFile(path);
    return new TextDecoder().decode(bytes);
  }

  /** Hibernate the microVM at $0/hr while the agent swarm waits. */
  async sleep(): Promise<void> {
    this.requireAlive();
    await this.client.sleep(this.vmId);
  }

  /** Resume a hibernated microVM. */
  async wake(): Promise<void> {
    this.requireAlive();
    await this.client.wake(this.vmId);
  }
}

export default ChronoVmAgentBrowserSandbox;