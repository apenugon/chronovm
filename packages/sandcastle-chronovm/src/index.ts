// Copyright 2026 ChronoVM Contributors
// SPDX-License-Identifier: MIT

import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { dirname, posix as posixPath } from "node:path";
import { randomBytes } from "node:crypto";
import {
  createIsolatedSandboxProvider,
  type ExecResult,
  type IsolatedCreateOptions,
  type IsolatedSandboxHandle,
  type IsolatedSandboxProvider,
} from "@ai-hero/sandcastle";
import { ChronoVMClient } from "chronovm";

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
  }): Promise<{ vmId: string }>;
  exec(
    vmId: string,
    cmd: string,
    opts?: { timeoutSecs?: number; signal?: AbortSignal },
  ): Promise<ChronoVMExecResponse>;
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

function shellQuote(value: string): string {
  return `'${value.replace(/'/g, "'\\''")}'`;
}

function parseExitAndOutput(raw: Record<string, unknown>): ChronoVMExecResponse {
  const daemon =
    raw.daemon && typeof raw.daemon === "object"
      ? (raw.daemon as Record<string, unknown>)
      : undefined;
  const rawStdout =
    typeof raw.stdout === "string"
      ? raw.stdout
      : typeof daemon?.stdout === "string"
        ? daemon.stdout
        : "";
  const rawStderr =
    typeof raw.stderr === "string"
      ? raw.stderr
      : typeof daemon?.stderr === "string"
        ? daemon.stderr
        : "";

  let exitCode: number | undefined;
  if (typeof raw.exit_code === "number") exitCode = raw.exit_code;
  else if (typeof daemon?.exit_code === "number") exitCode = daemon.exit_code;

  // Strip ChronoVM's trailing __CMD_DONE__:<rc> sentinel if present in stdout.
  let stdout = rawStdout;
  const sentinelMatch = stdout.match(/(?:^|\r?\n)__CMD_DONE__:(-?\d+)\r?\n?$/);
  if (sentinelMatch) {
    if (exitCode === undefined) {
      exitCode = Number.parseInt(sentinelMatch[1], 10);
    }
    stdout = stdout.slice(0, sentinelMatch.index);
    if (rawStdout.endsWith("\n") && stdout.length > 0 && !stdout.endsWith("\n")) {
      stdout += "\n";
    }
  }

  return {
    stdout,
    stderr: rawStderr,
    exitCode: exitCode ?? (raw.ok === false ? 1 : 0),
  };
}

class DefaultChronoVMTransport implements ChronoVMTransport {
  private readonly baseUrl: string;
  private readonly apiKey: string;
  private readonly sdkClient: ChronoVMClient;

  constructor(baseUrl: string, apiKey: string) {
    this.baseUrl = baseUrl.replace(/\/+$/, "");
    this.apiKey = apiKey;
    this.sdkClient = new ChronoVMClient({
      edgeBaseUrl: this.baseUrl,
      apiKey: this.apiKey,
    });
  }

  async createSandbox(opts: {
    template: string;
    vcpus: number;
    memMib: number;
  }): Promise<{ vmId: string }> {
    // Use ChronoVMClient from `chronovm` package to create a live bare-metal KVM microVM.
    const sb = await this.sdkClient.edge.sandbox(undefined, {
      template: opts.template,
      vcpus: opts.vcpus,
      memMib: opts.memMib,
    });
    const vmId = sb.vmId;
    if (!vmId) {
      throw new Error("ChronoVM did not return a vm_id when creating sandbox");
    }
    return { vmId };
  }

  async exec(
    vmId: string,
    cmd: string,
    opts?: { timeoutSecs?: number; signal?: AbortSignal },
  ): Promise<ChronoVMExecResponse> {
    const res = await fetch(
      `${this.baseUrl}/edge/v1/sandboxes/${encodeURIComponent(vmId)}/exec`,
      {
        method: "POST",
        headers: {
          Authorization: `Bearer ${this.apiKey}`,
          "Content-Type": "application/json",
        },
        body: JSON.stringify({
          cmd,
          timeout_secs: opts?.timeoutSecs ?? 120,
        }),
        signal: opts?.signal,
      },
    );
    const text = await res.text();
    let data: Record<string, unknown> = {};
    try {
      data = JSON.parse(text) as Record<string, unknown>;
    } catch {
      data = { ok: res.ok, stdout: text, stderr: res.ok ? "" : text };
    }
    if (!res.ok) {
      const msg =
        typeof data.error === "string"
          ? data.error
          : `ChronoVM exec failed with HTTP ${res.status}: ${text}`;
      throw new Error(msg);
    }
    return parseExitAndOutput(data);
  }

  async deleteSandbox(vmId: string): Promise<void> {
    const res = await fetch(
      `${this.baseUrl}/edge/v1/sandboxes/${encodeURIComponent(vmId)}`,
      {
        method: "DELETE",
        headers: {
          Authorization: `Bearer ${this.apiKey}`,
        },
      },
    );
    if (!res.ok && res.status !== 404) {
      const body = await res.text();
      throw new Error(`ChronoVM deleteSandbox failed (${res.status}): ${body}`);
    }
  }
}

function makeAbortError(signal: AbortSignal): unknown {
  if (signal.reason !== undefined) {
    return signal.reason;
  }
  const err = new Error("The operation was aborted");
  err.name = "AbortError";
  return err;
}

function buildWrappedCommand(
  command: string,
  env: Record<string, string>,
  cwd: string,
  marker: string,
  stdin?: string,
): string {
  const envExports = Object.entries(env)
    .filter(([k]) => /^[A-Za-z_][A-Za-z0-9_]*$/.test(k))
    .map(([k, v]) => `export ${k}=${shellQuote(v)}`)
    .join("; ");

  const prefixParts = [
    `export CHRONOVM_SC_MARK=${shellQuote(marker)}`,
    envExports,
    `mkdir -p ${shellQuote(cwd)} && cd ${shellQuote(cwd)}`,
  ].filter((p) => p.length > 0);

  const prefix = prefixParts.join(" && ");

  if (stdin !== undefined) {
    const b64 = Buffer.from(stdin, "utf8").toString("base64");
    const tmpFile = `/tmp/.sc_stdin_${marker}`;
    return `${prefix} && printf '%s' ${shellQuote(b64)} | base64 -d > ${shellQuote(tmpFile)} && { ${command}; rc=$?; rm -f ${shellQuote(tmpFile)}; exit $rc; } < ${shellQuote(tmpFile)}`;
  }

  return `${prefix} && ${command}`;
}

function emitLines(stdout: string, onLine?: (line: string) => void): void {
  if (!onLine || stdout.length === 0) return;
  const lines = stdout.split(/\r?\n/);
  if (lines.length > 0 && lines[lines.length - 1] === "") {
    lines.pop();
  }
  for (const line of lines) {
    onLine(line);
  }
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
export function chronovm(
  options: ChronoVMSandcastleOptions = {},
): IsolatedSandboxProvider {
  const baseUrl =
    options.baseUrl ??
    process.env.CHRONOVM_EDGE_URL ??
    "https://chronovm.com";
  const template = options.template ?? "base";
  const vcpus = options.vcpus ?? 4;
  const memMib = options.memMib ?? 4096;
  const worktreePath = options.worktreePath ?? "/workspace/repo";
  const defaultTimeoutSecs = options.timeoutSecs ?? 120;

  return createIsolatedSandboxProvider({
    name: "chronovm",
    env: options.env,
    async create(createOpts: IsolatedCreateOptions): Promise<IsolatedSandboxHandle> {
      const apiKey = options.apiKey ?? process.env.CHRONOVM_API_KEY ?? "";
      if (!options.transport && !apiKey) {
        throw new Error(
          "CHRONOVM_API_KEY is required (get a free $5 starter key at https://chronovm.com/studio?tab=billing&mode=register&utm_source=sandcastle or mint a zero-browser $0.25 trial key via POST https://chronovm.com/edge/v1/agent/trial)",
        );
      }

      const transport: ChronoVMTransport =
        options.transport ?? new DefaultChronoVMTransport(baseUrl, apiKey);

      const { vmId } = await transport.createSandbox({
        template,
        vcpus,
        memMib,
      });

      const mergedEnv: Record<string, string> = {
        ...createOpts.env,
      };
      let closed = false;

      const handle: IsolatedSandboxHandle = {
        worktreePath,
        sandboxId: vmId,

        async exec(command, execOpts): Promise<ExecResult> {
          const signal = execOpts?.signal;
          if (signal?.aborted) {
            throw makeAbortError(signal);
          }

          const marker = randomBytes(6).toString("hex");
          const cwd = execOpts?.cwd ?? worktreePath;
          const wrapped = buildWrappedCommand(
            command,
            mergedEnv,
            cwd,
            marker,
            execOpts?.stdin,
          );

          const abortController = new AbortController();
          let aborted = false;

          const onAbort = () => {
            aborted = true;
            abortController.abort(makeAbortError(signal!));
            // Best-effort sweep inside the guest to kill the command and any descendants tagged with CHRONOVM_SC_MARK.
            const killCmd = `for p in /proc/[0-9]*/environ; do grep -qa ${shellQuote(`CHRONOVM_SC_MARK=${marker}`)} "$p" 2>/dev/null && kill -9 "\${p#/proc/}" 2>/dev/null || true; done`;
            void transport.exec(vmId, killCmd, { timeoutSecs: 10 }).catch(() => {});
          };

          if (signal) {
            signal.addEventListener("abort", onAbort, { once: true });
          }

          try {
            const res = await transport.exec(vmId, wrapped, {
              timeoutSecs: defaultTimeoutSecs,
              signal: abortController.signal,
            });
            if (aborted || signal?.aborted) {
              throw makeAbortError(signal!);
            }
            emitLines(res.stdout, execOpts?.onLine);
            return {
              stdout: res.stdout,
              stderr: res.stderr,
              exitCode: res.exitCode,
            };
          } catch (err) {
            if (aborted || signal?.aborted) {
              throw makeAbortError(signal!);
            }
            throw err;
          } finally {
            if (signal) {
              signal.removeEventListener("abort", onAbort);
            }
          }
        },

        async copyIn(hostPath: string, sandboxPath: string): Promise<void> {
          const st = statSync(hostPath);
          const CHUNK_CHARS = 48_000;

          if (st.isDirectory()) {
            // Pack directory (including .git, symlinks, executable bits) via tar and extract inside the microVM.
            const tarBuf = execFileSync("tar", ["-cf", "-", "-C", hostPath, "."], {
              maxBuffer: 256 * 1024 * 1024,
            });
            const b64 = tarBuf.toString("base64");
            const tmpB64 = `/tmp/.sc_tar_${randomBytes(6).toString("hex")}.b64`;

            const initRes = await transport.exec(
              vmId,
              `mkdir -p ${shellQuote(sandboxPath)} && : > ${shellQuote(tmpB64)}`,
            );
            if (initRes.exitCode !== 0) {
              throw new Error(`copyIn init failed: ${initRes.stderr || initRes.stdout}`);
            }

            for (let i = 0; i < b64.length; i += CHUNK_CHARS) {
              const chunk = b64.slice(i, i + CHUNK_CHARS);
              const appendRes = await transport.exec(
                vmId,
                `printf '%s' ${shellQuote(chunk)} >> ${shellQuote(tmpB64)}`,
              );
              if (appendRes.exitCode !== 0) {
                throw new Error(`copyIn chunk failed: ${appendRes.stderr || appendRes.stdout}`);
              }
            }

            const extractRes = await transport.exec(
              vmId,
              `base64 -d ${shellQuote(tmpB64)} | tar -xf - -C ${shellQuote(sandboxPath)}; rc=$?; rm -f ${shellQuote(tmpB64)}; exit $rc`,
            );
            if (extractRes.exitCode !== 0) {
              throw new Error(`copyIn extract failed: ${extractRes.stderr || extractRes.stdout}`);
            }
            return;
          }

          // Single file transfer (preserves exact bytes and mode bits).
          const fileBuf = readFileSync(hostPath);
          const b64 = fileBuf.toString("base64");
          const parentDir = posixPath.dirname(sandboxPath);
          const tmpB64 = `/tmp/.sc_file_${randomBytes(6).toString("hex")}.b64`;
          const modeOctal = (st.mode & 0o777).toString(8);

          const initRes = await transport.exec(
            vmId,
            `mkdir -p ${shellQuote(parentDir)} && : > ${shellQuote(tmpB64)}`,
          );
          if (initRes.exitCode !== 0) {
            throw new Error(`copyIn file init failed: ${initRes.stderr || initRes.stdout}`);
          }

          for (let i = 0; i < b64.length; i += CHUNK_CHARS) {
            const chunk = b64.slice(i, i + CHUNK_CHARS);
            const appendRes = await transport.exec(
              vmId,
              `printf '%s' ${shellQuote(chunk)} >> ${shellQuote(tmpB64)}`,
            );
            if (appendRes.exitCode !== 0) {
              throw new Error(`copyIn file chunk failed: ${appendRes.stderr || appendRes.stdout}`);
            }
          }

          const writeRes = await transport.exec(
            vmId,
            `base64 -d ${shellQuote(tmpB64)} > ${shellQuote(sandboxPath)} && chmod ${modeOctal} ${shellQuote(sandboxPath)}; rc=$?; rm -f ${shellQuote(tmpB64)}; exit $rc`,
          );
          if (writeRes.exitCode !== 0) {
            throw new Error(`copyIn file write failed: ${writeRes.stderr || writeRes.stdout}`);
          }
        },

        async copyFileOut(sandboxPath: string, hostPath: string): Promise<void> {
          const res = await transport.exec(
            vmId,
            `base64 ${shellQuote(sandboxPath)} | tr -d '\\r\\n'`,
          );
          if (res.exitCode !== 0) {
            throw new Error(
              `copyFileOut failed for ${sandboxPath}: ${res.stderr || res.stdout}`,
            );
          }
          const raw = Buffer.from(res.stdout.trim(), "base64");
          mkdirSync(dirname(hostPath), { recursive: true });
          writeFileSync(hostPath, raw);
        },

        async close(): Promise<void> {
          if (closed) return;
          closed = true;
          await transport.deleteSandbox(vmId);
        },
      };

      return handle;
    },
  });
}

export default chronovm;
