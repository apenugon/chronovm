/**
 * ChronoVM microVM browser-session pool for Browserless-style workloads.
 *
 * Each session is a hardware-isolated `desktop-agent` KVM microVM running
 * headless Chromium under Xvfb. Killer feature: snapshot a logged-in/warmed
 * browser with a checkpoint, then fork N fresh isolated VMs from it in ~30ms
 * via Merkle CoW — perfect for parallel logged-in browser swarms.
 */

import {
  ChronoVMClient,
  ChronoVMError,
  type ExecResult,
  shellQuote,
  utf8ToBase64
} from './client.js';

export interface ChronoVMBrowserPoolOptions {
  /** Pre-built client (recommended for tests). Defaults to a new ChronoVMClient. */
  readonly client?: ChronoVMClient;
  /** ChronoVMClientOptions, used only when `client` is not provided. */
  readonly clientOptions?: ConstructorParameters<typeof ChronoVMClient>[0];
  /** Max concurrent live sessions. 0 = unlimited. Defaults to 0. */
  readonly maxSessions?: number;
  /** Auto-release sessions idle longer than this (ms). 0 = disabled. */
  readonly idleTimeoutMs?: number;
}

export type SessionState = 'running' | 'sleeping' | 'released';

export interface AcquireSessionOptions {
  /** Fork from this checkpoint instead of booting a fresh desktop-agent VM. */
  readonly fromCheckpointId?: string;
  /** vCPUs override. Defaults to the client default (4). */
  readonly vcpu?: number;
  /** Memory MiB override. Defaults to the client default (4096). */
  readonly memoryMb?: number;
}

export interface NavigateAndEvalOptions {
  readonly url: string;
  /** JS expression evaluated after load. Result is JSON-serialized. */
  readonly expression?: string;
  /** Extra settle time after load, in ms. Defaults to 0. */
  readonly waitMs?: number;
  readonly timeoutMs?: number;
}

export interface NavigateAndEvalResult {
  readonly url: string;
  readonly title: string;
  readonly evalResult?: string;
  readonly exitCode: number;
  readonly stderr: string;
}

export interface ScreenshotOptions {
  readonly url: string;
  readonly width?: number;
  readonly height?: number;
  readonly timeoutMs?: number;
}

export interface ScreenshotResult {
  readonly url: string;
  /** PNG bytes, base64-encoded (safe across guest stdout). */
  readonly pngBase64: string;
  readonly width: number;
  readonly height: number;
}

export interface ChronoVMBrowserSession {
  readonly sessionId: string;
  readonly vmId: string;
  state(): SessionState;
  /** Last-known checkpoint id if this session was forked from one. */
  readonly originCheckpointId?: string;
}

/** Runs a JS snippet inside headless Chromium in the session's microVM. */
async function runBrowserScript(
  client: ChronoVMClient,
  vmId: string,
  script: string,
  timeoutMs: number
): Promise<ExecResult> {
  return client.exec(vmId, script, { timeoutMs });
}

/** Build the headless-Chromium evaluation script for a URL (base64-safe, injection-safe). */
function chromiumEvalScript(
  url: string,
  expression: string | undefined,
  waitMs: number
): string {
  const urlJson = JSON.stringify(url);
  const exprJson = expression !== undefined ? JSON.stringify(expression) : 'null';
  const settleMs = Math.max(0, Math.trunc(waitMs));
  const jsSource = [
    'const { chromium } = require("playwright");',
    '(async () => {',
    '  const browser = await chromium.launch({ headless: true, args: ["--no-sandbox"] });',
    '  const page = await browser.newPage();',
    `  await page.goto(${urlJson}, { waitUntil: "load", timeout: 25000 });`,
    `  if (${settleMs} > 0) await new Promise((r) => setTimeout(r, ${settleMs}));`,
    '  const title = await page.title();',
    `  const expr = ${exprJson};`,
    '  const out = { title };',
    '  if (expr !== null) {',
    '    out.evalResult = await page.evaluate((code) => {',
    '      const val = (0, eval)(code);',
    '      return typeof val === "string" ? val : JSON.stringify(val ?? null);',
    '    }, expr);',
    '  }',
    '  console.log(JSON.stringify(out));',
    '  await browser.close();',
    '})().catch((e) => { console.error(String(e && e.message ? e.message : e)); process.exit(1); });'
  ].join('\n');
  const b64 = utf8ToBase64(jsSource);
  return `printf '%s' ${shellQuote(b64)} | base64 -d > /tmp/bl_eval.js && node /tmp/bl_eval.js`;
}

/** Build the headless-Chromium screenshot script (PNG to /tmp, base64 out, injection-safe). */
function chromiumScreenshotScript(
  url: string,
  width: number,
  height: number
): string {
  const urlJson = JSON.stringify(url);
  const w = Math.max(1, Math.trunc(width));
  const h = Math.max(1, Math.trunc(height));
  const jsSource = [
    'const { chromium } = require("playwright");',
    '(async () => {',
    '  const browser = await chromium.launch({ headless: true, args: ["--no-sandbox"] });',
    `  const page = await browser.newPage({ viewport: { width: ${w}, height: ${h} } });`,
    `  await page.goto(${urlJson}, { waitUntil: "load", timeout: 25000 });`,
    '  await page.screenshot({ path: "/tmp/bl_shot.png" });',
    '  await browser.close();',
    '})().catch((e) => { console.error(String(e && e.message ? e.message : e)); process.exit(1); });'
  ].join('\n');
  const b64 = utf8ToBase64(jsSource);
  return (
    `printf '%s' ${shellQuote(b64)} | base64 -d > /tmp/bl_shot.js && node /tmp/bl_shot.js && ` +
    `printf '__SHOT_B64__:' && (base64 -w0 /tmp/bl_shot.png || base64 /tmp/bl_shot.png | tr -d '\\n')`
  );
}

interface PoolEntry {
  readonly sessionId: string;
  readonly vmId: string;
  state: SessionState;
  originCheckpointId?: string;
  lastUsedAt: number;
}

/**
 * High-level session manager tailored to Browserless-style headless browser
 * workloads on ChronoVM microVMs.
 */
export class ChronoVMBrowserPool {
  private readonly client: ChronoVMClient;
  private readonly maxSessions: number;
  private readonly idleTimeoutMs: number;
  private readonly entries = new Map<string, PoolEntry>();
  private sessionCounter = 0;

  constructor(options: ChronoVMBrowserPoolOptions = {}) {
    this.client = options.client ?? new ChronoVMClient(options.clientOptions ?? {});
    this.maxSessions = options.maxSessions ?? 0;
    this.idleTimeoutMs = options.idleTimeoutMs ?? 0;
  }

  /** Number of non-released sessions. */
  get activeCount(): number {
    let n = 0;
    for (const e of this.entries.values()) {
      if (e.state !== 'released') n += 1;
    }
    return n;
  }

  /** Session ids currently held (running or sleeping). */
  sessionIds(): string[] {
    return [...this.entries.values()]
      .filter((e) => e.state !== 'released')
      .map((e) => e.sessionId);
  }

  private now(): number {
    const hr = (globalThis as { performance?: { now(): number } }).performance;
    return hr ? hr.now() : Date.now();
  }

  private assertCapacity(): void {
    if (this.maxSessions > 0 && this.activeCount >= this.maxSessions) {
      throw new ChronoVMError(
        `ChronoVMBrowserPool at maxSessions=${this.maxSessions}`,
        429
      );
    }
  }

  private assertActive(sessionId: string): PoolEntry {
    const entry = this.entries.get(sessionId);
    if (!entry || entry.state === 'released') {
      throw new ChronoVMError(`Unknown or released session '${sessionId}'`, 404);
    }
    return entry;
  }

  private touch(entry: PoolEntry): void {
    entry.lastUsedAt = this.now();
  }

  /**
   * Boot a hardware-isolated `desktop-agent` KVM microVM (or fork a warmed
   * browser checkpoint in ~30ms via Merkle CoW) and register it as a session.
   */
  async acquireSession(opts: AcquireSessionOptions = {}): Promise<ChronoVMBrowserSession> {
    this.assertCapacity();

    const overrides = {
      ...(opts.vcpu !== undefined ? { vcpus: opts.vcpu } : {}),
      ...(opts.memoryMb !== undefined ? { memMib: opts.memoryMb } : {})
    };
    const created = opts.fromCheckpointId
      ? await this.client.fork(opts.fromCheckpointId, overrides)
      : await this.client.create(undefined, overrides);

    this.sessionCounter += 1;
    const sessionId = `bl-${created.vmId}-${this.sessionCounter}`;
    const entry: PoolEntry = {
      sessionId,
      vmId: created.vmId,
      state: 'running',
      originCheckpointId: opts.fromCheckpointId,
      lastUsedAt: this.now()
    };
    this.entries.set(sessionId, entry);

    return {
      sessionId,
      vmId: created.vmId,
      state: (): SessionState => {
        const live = this.entries.get(sessionId);
        return live ? live.state : 'released';
      },
      get originCheckpointId(): string | undefined {
        return entry.originCheckpointId;
      }
    };
  }

  /**
   * Navigate to `url` in headless Chromium inside the session's microVM and
   * optionally evaluate a JS expression. Returns clean structured results.
   */
  async navigateAndEval(
    sessionId: string,
    opts: NavigateAndEvalOptions
  ): Promise<NavigateAndEvalResult> {
    const entry = this.assertActive(sessionId);
    if (entry.state === 'sleeping') await this.resumeSession(entry);

    const timeoutMs = opts.timeoutMs ?? 60_000;
    const script = chromiumEvalScript(opts.url, opts.expression, opts.waitMs ?? 0);
    const result = await runBrowserScript(this.client, entry.vmId, script, timeoutMs);
    this.touch(entry);

    if (result.exitCode !== 0) {
      throw new ChronoVMError(
        `navigateAndEval(${opts.url}) exited with ${result.exitCode}: ${result.stderr.trim()}`,
        502
      );
    }

    const line = result.stdout.trim().split('\n').filter(Boolean).pop() ?? '';
    let parsed: { title?: string; evalResult?: string } = {};
    try {
      parsed = JSON.parse(line) as { title?: string; evalResult?: string };
    } catch {
      parsed = {};
    }

    return {
      url: opts.url,
      title: parsed.title ?? '',
      ...(parsed.evalResult !== undefined ? { evalResult: parsed.evalResult } : {}),
      exitCode: result.exitCode,
      stderr: result.stderr
    };
  }

  /**
   * Screenshot a URL in headless Chromium inside the session's microVM. PNG
   * bytes are base64-encoded safely across guest stdout.
   */
  async screenshotBase64(
    sessionId: string,
    opts: ScreenshotOptions
  ): Promise<ScreenshotResult> {
    const entry = this.assertActive(sessionId);
    if (entry.state === 'sleeping') await this.resumeSession(entry);

    const timeoutMs = opts.timeoutMs ?? 60_000;
    const width = opts.width ?? 1280;
    const height = opts.height ?? 720;
    const script = chromiumScreenshotScript(opts.url, width, height);
    const result = await runBrowserScript(this.client, entry.vmId, script, timeoutMs);
    this.touch(entry);

    if (result.exitCode !== 0) {
      throw new ChronoVMError(
        `screenshotBase64(${opts.url}) exited with ${result.exitCode}: ${result.stderr.trim()}`,
        502
      );
    }

    const marker = '__SHOT_B64__:';
    const idx = result.stdout.indexOf(marker);
    if (idx === -1) {
      throw new ChronoVMError('screenshotBase64 returned no image data', 502);
    }
    return {
      url: opts.url,
      pngBase64: result.stdout.slice(idx + marker.length).replace(/\s+/g, ''),
      width,
      height
    };
  }

  /**
   * Run an arbitrary Playwright (or plain Node) script inside the session's
   * microVM. The script is written base64-safe to /tmp and executed with node.
   */
  async runPlaywrightScript(
    sessionId: string,
    script: string,
    timeoutMs = 60_000
  ): Promise<ExecResult> {
    const entry = this.assertActive(sessionId);
    if (entry.state === 'sleeping') await this.resumeSession(entry);

    const b64 = utf8ToBase64(script);
    const full =
      `printf '%s' ${shellQuote(b64)} | base64 -d > /tmp/bl_script.js && ` +
      `node /tmp/bl_script.js`;
    const result = await this.client.exec(entry.vmId, full, { timeoutMs });
    this.touch(entry);
    return result;
  }

  /**
   * Checkpoint the session's browser/auth state and return the checkpoint id.
   * Pass it to `forkFromAuthState` for a warm, logged-in clone.
   */
  async snapshotAuthState(sessionId: string): Promise<string> {
    const entry = this.assertActive(sessionId);
    if (entry.state === 'sleeping') await this.resumeSession(entry);
    const checkpointId = await this.client.checkpoint(entry.vmId);
    this.touch(entry);
    entry.originCheckpointId = checkpointId;
    return checkpointId;
  }

  /**
   * Fork a new isolated session from an auth-state checkpoint (~30ms Merkle
   * CoW warm start) — the killer feature for parallel logged-in swarms.
   */
  async forkFromAuthState(checkpointId: string): Promise<ChronoVMBrowserSession> {
    return this.acquireSession({ fromCheckpointId: checkpointId });
  }

  /** Hibernate a session ($0/hr idle billing). */
  async hibernate(sessionId: string): Promise<void> {
    const entry = this.assertActive(sessionId);
    if (entry.state === 'sleeping') return;
    await this.client.sleep(entry.vmId);
    entry.state = 'sleeping';
  }

  /** Resume a hibernated session (~80ms wake). */
  async resume(sessionId: string): Promise<void> {
    const entry = this.assertActive(sessionId);
    if (entry.state === 'running') return;
    await this.resumeSession(entry);
  }

  private async resumeSession(entry: PoolEntry): Promise<void> {
    await this.client.wake(entry.vmId);
    entry.state = 'running';
    entry.lastUsedAt = this.now();
  }

  /** Release (destroy) a single session. Idempotent for unknown ids. */
  async release(sessionId: string): Promise<void> {
    const entry = this.entries.get(sessionId);
    this.entries.delete(sessionId);
    if (!entry || entry.state === 'released') return;
    entry.state = 'released';
    await this.client.destroy(entry.vmId);
  }

  /** Release all sessions. Swallows individual destroy failures. */
  async releaseAll(): Promise<void> {
    const ids = [...this.entries.keys()];
    const results = await Promise.allSettled(ids.map((id) => this.release(id)));
    const failed = results.filter((r) => r.status === 'rejected');
    if (failed.length > 0) {
      const first = failed[0] as PromiseRejectedResult;
      const reason: unknown = first.reason;
      const msg = reason instanceof Error ? reason.message : String(reason);
      throw new ChronoVMError(`releaseAll: ${failed.length} destroy failure(s): ${msg}`, 502);
    }
  }

  /** Release sessions idle longer than idleTimeoutMs (0 disables). */
  async reapIdleSessions(): Promise<string[]> {
    if (this.idleTimeoutMs <= 0) return [];
    const cutoff = this.now() - this.idleTimeoutMs;
    const reaped: string[] = [];
    for (const entry of this.entries.values()) {
      if (entry.state !== 'released' && entry.lastUsedAt < cutoff) {
        reaped.push(entry.sessionId);
      }
    }
    for (const id of reaped) {
      await this.release(id);
    }
    return reaped;
  }
}

/** Browserless-style lifecycle hook handlers. */
export interface BrowserlessLifecycleHooks {
  onSessionStart(session: ChronoVMBrowserSession): void | Promise<void>;
  onSessionIdle?(session: ChronoVMBrowserSession): void | Promise<void>;
  onSessionEnd(session: ChronoVMBrowserSession): void | Promise<void>;
}

export interface BrowserlessHookAdapter {
  /** Fire onSessionStart after acquire. */
  afterAcquire(session: ChronoVMBrowserSession): Promise<void>;
  /** Fire onSessionIdle when a session is hibernated. */
  afterHibernate(session: ChronoVMBrowserSession): Promise<void>;
  /** Fire onSessionEnd before release. */
  beforeRelease(session: ChronoVMBrowserSession): Promise<void>;
  /** Wrap pool acquire/hibernate/release so hooks fire automatically. */
  wrapPool(pool: ChronoVMBrowserPool): {
    acquire(opts?: AcquireSessionOptions): Promise<ChronoVMBrowserSession>;
    hibernate(sessionId: string): Promise<void>;
    release(sessionId: string): Promise<void>;
    releaseAll(): Promise<void>;
  };
}

/**
 * Optional Browserless before/after hook adapter helpers: `onSessionStart`,
 * `onSessionIdle`, `onSessionEnd`. Wire them into the pool via wrapPool.
 */
export function createBrowserlessLifecycleHooks(
  _pool: ChronoVMBrowserPool,
  hooks: BrowserlessLifecycleHooks
): BrowserlessHookAdapter {
  const tracked = new Map<string, ChronoVMBrowserSession>();

  function resolveSession(sessionId: string): ChronoVMBrowserSession {
    return (
      tracked.get(sessionId) ?? {
        sessionId,
        vmId: sessionId,
        state: () => 'running'
      }
    );
  }

  async function afterAcquire(session: ChronoVMBrowserSession): Promise<void> {
    tracked.set(session.sessionId, session);
    await hooks.onSessionStart(session);
  }

  async function afterHibernate(session: ChronoVMBrowserSession): Promise<void> {
    if (hooks.onSessionIdle) {
      await hooks.onSessionIdle(session);
    }
  }

  async function beforeRelease(session: ChronoVMBrowserSession): Promise<void> {
    await hooks.onSessionEnd(session);
  }

  return {
    afterAcquire,
    afterHibernate,
    beforeRelease,
    wrapPool(p: ChronoVMBrowserPool): BrowserlessHookAdapter['wrapPool'] extends
      (pool: ChronoVMBrowserPool) => infer R ? R : never {
      return {
        async acquire(opts?: AcquireSessionOptions): Promise<ChronoVMBrowserSession> {
          const session = await p.acquireSession(opts);
          await afterAcquire(session);
          return session;
        },
        async hibernate(sessionId: string): Promise<void> {
          await p.hibernate(sessionId);
          await afterHibernate(resolveSession(sessionId));
        },
        async release(sessionId: string): Promise<void> {
          const session = resolveSession(sessionId);
          await beforeRelease(session);
          tracked.delete(sessionId);
          await p.release(sessionId);
        },
        async releaseAll(): Promise<void> {
          for (const id of p.sessionIds()) {
            await beforeRelease(resolveSession(id));
            tracked.delete(id);
          }
          await p.releaseAll();
        }
      };
    }
  };
}