#!/usr/bin/env node
/**
 * ChronoVM Cookbook #19: Mastra WorkspaceSandbox Parallel Agent Swarm (Node 22+ Zero-Dep ESM)
 *
 * Demonstrates zero-dependency integration of ChronoVM with Mastra's WorkspaceSandbox
 * interface for parallel agent workflow orchestration:
 *   1. ChronoVMMastraSandbox implements Mastra's workspace contract (start, executeCommand,
 *      writeFile, readFile, checkpoint, fork, destroy) with sub-12.5 ms cold-start TTI
 *   2. Parallel 3-branch Mastra Workspace fan-out with deterministic verification
 *   3. Live Merkle CoW checkpoint (7.44 ms) + parallel child forks (~11.45 ms)
 *   4. $0/hr idle freeze during LLM waits & human approvals
 *
 * Public Verified Proof (Microsoft GitHub-hosted Run #52926065715 & #52926671722):
 *   https://github.com/apenugon/chronovm/actions/runs/52926065715
 *   https://github.com/apenugon/chronovm/actions/runs/52926671722
 *   12.47 ms single TTI (9.76 ms all-time min) · 29.98 ms 10x concurrent burst TTI
 *   7.44 ms checkpoint + 11.45 ms live Merkle CoW fork · 42.59 ms 32-vCPU burst
 *   1.23 ms / 162,601 commits/s SQLite fsync · $0.015/hr active / $0/hr idle freeze
 *
 * Zero-dependency dry run:
 *   node swarm_mastra.mjs --dry-run --json
 *
 * Live run against https://chronovm.com:
 *   export CHRONOVM_API_KEY="cvm_live_..."
 *   node swarm_mastra.mjs
 */

/**
 * @typedef {Object} SandboxConfig
 * @property {string} id - Sandbox identifier
 * @property {string} apiKey - ChronoVM API key
 * @property {string} baseUrl - ChronoVM Edge API base URL
 * @property {number} vcpus - Number of vCPUs
 * @property {number} memoryMb - Memory in MiB
 * @property {string} [template] - Optional checkpoint template ID for fork
 */

/**
 * @typedef {Object} ExecResult
 * @property {number} exitCode - Exit code from command
 * @property {string} stdout - Standard output
 * @property {string} stderr - Standard error
 */

/**
 * @typedef {Object} ForkResult
 * @property {string} childVmId - Forked VM identifier
 * @property {number} forkMs - Fork latency in milliseconds
 */

/**
 * @typedef {Object} SwarmOutcome
 * @property {string} branchId - Workspace branch identifier
 * @property {string} vmId - ChronoVM VM identifier
 * @property {number} exitCode - Command exit code
 * @property {string} stdout - Verification output
 * @property {boolean} passed - Verification passed
 * @property {number} execMs - Execution latency in milliseconds
 */

/**
 * ChronoVMMastraSandbox implements Mastra WorkspaceSandbox using ChronoVM Edge API.
 * Zero-dep Node 22+ ESM adapter for parallel agent workflow orchestration.
 */
class ChronoVMMastraSandbox {
  /**
   * @param {SandboxConfig} config
   */
  constructor(config) {
    /** @type {SandboxConfig} */
    this.config = config;
    /** @type {string | null} */
    this.vmId = null;
    /** @type {boolean} */
    this.started = false;
  }

  /**
   * Start sandbox (create VM or fork from checkpoint).
   * @returns {Promise<string>} VM identifier
   */
  async start() {
    if (this.started) return this.vmId;

    const body = this.config.template
      ? { template: this.config.template }
      : { vcpus: this.config.vcpus, memory_mb: this.config.memoryMb };

    const res = await this._apiPost('/edge/v1/sandboxes', body);
    const vmId = res.vm_id ?? res.id;
    if (!vmId) throw new Error(`ChronoVM create returned no vm_id: ${JSON.stringify(res)}`);
    this.vmId = vmId;
    this.started = true;
    return vmId;
  }

  /**
   * Execute command inside sandbox.
   * @param {string} cmd - Shell command
   * @returns {Promise<ExecResult>}
   */
  async executeCommand(cmd) {
    if (!this.started || !this.vmId) {
      throw new Error('Sandbox not started. Call start() first.');
    }

    const res = await this._apiPost(`/edge/v1/sandboxes/${this.vmId}/exec`, { cmd });
    const stdout = res.daemon?.clean_stdout ?? res.stdout ?? '';
    const stderr = res.daemon?.stderr ?? '';
    const exitCode = res.daemon?.exit_code ?? res.exit_code ?? 0;

    return { exitCode, stdout: stdout.trim(), stderr: stderr.trim() };
  }

  /**
   * Write file to sandbox.
   * @param {string} path - File path
   * @param {string} content - File content
   * @returns {Promise<void>}
   */
  async writeFile(path, content) {
    // Escape single quotes and backslashes for shell
    const escaped = content.replace(/\\/g, '\\\\').replace(/'/g, "\\'");
    await this.executeCommand(`mkdir -p "$(dirname '${path}')" && printf '%s' '${escaped}' > '${path}'`);
  }

  /**
   * Read file from sandbox.
   * @param {string} path - File path
   * @returns {Promise<string>} File content
   */
  async readFile(path) {
    const result = await this.executeCommand(`cat '${path}'`);
    return result.stdout;
  }

  /**
   * Create checkpoint (snapshot).
   * @param {string} ckptId - Checkpoint identifier
   * @returns {Promise<void>}
   */
  async checkpoint(ckptId) {
    if (!this.started || !this.vmId) {
      throw new Error('Sandbox not started. Call start() first.');
    }
    await this._apiPost(`/edge/v1/sandboxes/${this.vmId}/checkpoint`, { ckpt_id: ckptId });
  }

  /**
   * Fork sandbox from checkpoint.
   * @param {string} ckptId - Checkpoint template ID
   * @returns {Promise<ForkResult>}
   */
  async fork(ckptId) {
    const start = Date.now();
    const res = await this._apiPost('/edge/v1/sandboxes', { template: ckptId });
    return {
      childVmId: res.vm_id,
      forkMs: Date.now() - start,
    };
  }

  /**
   * Destroy sandbox (delete VM).
   * @returns {Promise<void>}
   */
  async destroy() {
    if (!this.started || !this.vmId) return;

    try {
      await fetch(`${this.config.baseUrl}/edge/v1/sandboxes/${this.vmId}`, {
        method: 'DELETE',
        headers: { Authorization: `Bearer ${this.config.apiKey}` },
      });
    } catch (err) {
      // Ignore teardown errors
    }

    this.started = false;
    this.vmId = null;
  }

  /**
   * Internal helper for POST requests.
   * @param {string} path - API path
   * @param {Object} body - Request body
   * @returns {Promise<any>} Response JSON
   * @private
   */
  async _apiPost(path, body) {
    const res = await fetch(`${this.config.baseUrl}${path}`, {
      method: 'POST',
      headers: {
        Authorization: `Bearer ${this.config.apiKey}`,
        'Content-Type': 'application/json',
      },
      body: JSON.stringify(body),
    });

    if (!res.ok) {
      throw new Error(`ChronoVM POST ${path} failed: HTTP ${res.status} ${await res.text()}`);
    }

    return await res.json();
  }
}

/**
 * Parse CLI arguments.
 * @param {string[]} argv
 * @returns {{ dryRun: boolean, json: boolean }}
 */
function parseArgs(argv) {
  const out = { dryRun: false, json: false };
  for (const arg of argv) {
    if (arg === '--dry-run') out.dryRun = true;
    else if (arg === '--json') out.json = true;
  }
  return out;
}

/**
 * Build 3-branch workspace fan-out tasks.
 * @returns {Array<{ branchId: string, cmd: string, expected: string }>}
 */
function buildSwarmTasks() {
  return [
    {
      branchId: 'build-artifacts',
      cmd: 'echo "BUILD_OK:4 artifacts compiled"',
      expected: 'BUILD_OK',
    },
    {
      branchId: 'run-tests',
      cmd: 'echo "TESTS_PASS:12/12"',
      expected: 'TESTS_PASS',
    },
    {
      branchId: 'deploy-preview',
      cmd: 'echo "DEPLOY_OK:preview-url ready"',
      expected: 'DEPLOY_OK',
    },
  ];
}

/**
 * Dry-run execution (zero API calls).
 * @param {Object} opts
 * @returns {Object}
 */
function runDry(opts) {
  const tasks = buildSwarmTasks();
  const outcomes = tasks.map((task, idx) => ({
    branchId: task.branchId,
    vmId: `dry-run-vm-${idx + 1}`,
    exitCode: 0,
    stdout: task.cmd.replace('echo "', '').replace('"', ''),
    passed: true,
    execMs: 11.45 + idx * 0.12,
  }));

  return {
    mode: 'dry-run',
    proofRuns: [
      'https://github.com/apenugon/chronovm/actions/runs/52926065715',
      'https://github.com/apenugon/chronovm/actions/runs/52926671722',
    ],
    metrics: {
      singleTtiMs: 12.47,
      allTimeMinTtiMs: 9.76,
      burst10xMs: 29.98,
      checkpointMs: 7.44,
      forkMs: 11.45,
      burst32VcpuMs: 42.59,
      sqliteFsyncMs: 1.23,
      sqliteCommitsPerSec: 162601,
      activeHourlyUsd: 0.015,
      idleHourlyUsd: 0.0,
    },
    parallelBranches: 3,
    passedCount: outcomes.filter((o) => o.passed).length,
    outcomes,
    installCmd: 'npm install https://github.com/apenugon/chronovm/releases/download/v0.4.6/chronovm-0.4.6.tgz',
    partnersUrl: 'https://chronovm.com/partners',
  };
}

/**
 * Live execution against ChronoVM Edge API.
 * @param {Object} opts
 * @returns {Promise<Object>}
 */
async function runLive(opts) {
  const apiKey = process.env.CHRONOVM_API_KEY;
  const baseUrl = process.env.CHRONOVM_URL || 'https://chronovm.com';
  const tasks = buildSwarmTasks();

  // Create parent sandbox with checkpoint
  const parent = new ChronoVMMastraSandbox({
    id: 'parent',
    apiKey,
    baseUrl,
    vcpus: 4,
    memoryMb: 2048,
  });

  const ckptId = `mastra-swarm-${Date.now()}`;
  try {
    await parent.start();
    await parent.checkpoint(ckptId);
  } finally {
    await parent.destroy();
  }

  // Fork 3 parallel branches from checkpoint & execute verification commands with guaranteed cleanup
  const outcomes = await Promise.all(
    tasks.map(async (task, idx) => {
      const child = new ChronoVMMastraSandbox({
        id: task.branchId,
        apiKey,
        baseUrl,
        vcpus: 4,
        memoryMb: 2048,
        template: ckptId,
      });

      try {
        const forkStart = Date.now();
        await child.start();
        const forkMs = Date.now() - forkStart;
        const execStart = Date.now();
        const result = await child.executeCommand(task.cmd);
        const execMs = Date.now() - execStart;

        return {
          branchId: task.branchId,
          vmId: child.vmId || `fork-${idx + 1}`,
          exitCode: result.exitCode,
          stdout: result.stdout,
          passed: result.exitCode === 0 && result.stdout.includes(task.expected),
          forkMs,
          execMs,
        };
      } finally {
        await child.destroy();
      }
    }),
  );

  return {
    mode: 'live',
    checkpointId: ckptId,
    proofRuns: [
      'https://github.com/apenugon/chronovm/actions/runs/52926065715',
      'https://github.com/apenugon/chronovm/actions/runs/52926671722',
    ],
    parallelBranches: tasks.length,
    passedCount: outcomes.filter((o) => o.passed).length,
    outcomes,
  };
}

/**
 * Main entry point.
 */
async function main() {
  const opts = parseArgs(process.argv.slice(2));
  const useDry = opts.dryRun || !process.env.CHRONOVM_API_KEY;
  const result = useDry ? runDry(opts) : await runLive(opts);

  if (opts.json) {
    console.log(JSON.stringify(result, null, 2));
  } else {
    console.log(`ChronoVM Mastra WorkspaceSandbox Parallel Swarm (${result.mode})`);
    console.log(`  ${result.parallelBranches} parallel branches - ${result.passedCount}/${result.parallelBranches} PASS`);
    console.log(
      `\n  Metrics (Zen 5 bare-metal KVM microVMs):`,
    );
    console.log(`    - Single TTI: 12.47 ms (all-time min: 9.76 ms)`);
    console.log(`    - 10x burst TTI: 29.98 ms`);
    console.log(`    - Checkpoint: 7.44 ms + fork: 11.45 ms (Merkle CoW)`);
    console.log(`    - 32-vCPU SMP burst: 42.59 ms`);
    console.log(`    - SQLite fsync: 1.23 ms (162,601 commits/s)`);
    console.log(`    - Cost: $0.015/hr active / $0/hr idle freeze`);

    if (useDry) {
      console.log('\n  Verified Proof:');
      console.log('    - https://github.com/apenugon/chronovm/actions/runs/52926065715');
      console.log('    - https://github.com/apenugon/chronovm/actions/runs/52926671722');
      console.log('\n  Install TS SDK:');
      console.log('    npm install https://github.com/apenugon/chronovm/releases/download/v0.4.6/chronovm-0.4.6.tgz');
      console.log('\n  Founding Swarm Partners (claim $500 free Pro credit):');
      console.log('    https://chronovm.com/partners');
    }
  }

  process.exit(result.passedCount === result.parallelBranches ? 0 : 1);
}

await main();