/**
 * xmcp-aligned tool bundle for ChronoVM.
 *
 * Each export follows xmcp's file-based tool idiom (`metadata` + `schema` +
 * handler function) but as plain objects so the whole bundle ships with zero
 * runtime dependencies. Handlers receive validated args and return MCP-style
 * `{ content: [{ type: 'text', text }] }` results.
 */

import {
  ChronoVMClient,
  type ChronoVMClientOptions,
  type ExecResult
} from './client.js';
import {
  validateToolArgs,
  type ToolArgs,
  type ToolResult,
  type XmcpTool
} from './tool-types.js';

export interface ToolBundleOptions extends ChronoVMClientOptions {
  /** Optional pre-built client (tests). */
  readonly client?: ChronoVMClient;
}

/** Serialize an exec result as MCP text content. */
function formatExec(result: ExecResult): string {
  const lines = [
    `exit_code: ${result.exitCode}`,
    `stdout:\n${result.stdout.length > 0 ? result.stdout : '(empty)'}`
  ];
  if (result.stderr.length > 0) lines.push(`stderr:\n${result.stderr}`);
  if (result.timedOut) lines.push('(timed out)');
  return lines.join('\n');
}

/**
 * Build the full ChronoVM tool bundle bound to one client. All seven tools
 * share the client so sandboxes created by `createSandboxTool` can be used by
 * the other tools in the same MCP session.
 */
export function createChronoVMToolBundle(options: ToolBundleOptions = {}) {
  const client = options.client ?? new ChronoVMClient(options);

  const createSandboxTool: XmcpTool = {
    metadata: {
      name: 'chronovm_create_sandbox',
      description:
        'Create a ChronoVM bare-metal AMD Zen 5 KVM microVM sandbox. Pass checkpointId to FORK from a checkpoint instead of the base template.',
      annotations: {
        title: 'Create ChronoVM Sandbox',
        openWorldHint: true
      }
    },
    schema: {
      template: {
        type: 'string',
        description:
          'Template name (default "coding-agent") OR checkpoint id to fork from. FORK: the template field carries the checkpointId.',
        optional: true
      },
      vcpus: { type: 'number', description: 'vCPUs (1..32)', optional: true, minimum: 1, maximum: 32 },
      memory_mb: { type: 'number', description: 'Memory in MiB', optional: true, minimum: 256 }
    },
    async handler(raw: Readonly<Record<string, unknown>>): Promise<ToolResult> {
      const args = validateToolArgs(createSandboxTool.schema, raw);
      const template = typeof args.template === 'string' ? args.template : undefined;
      const result = await client.createSandbox(template);
      return {
        content: [
          {
            type: 'text',
            text: `Sandbox created.\nvm_id: ${result.vmId}\ntemplate: ${result.template}${
              template === result.template && template !== client.defaultTemplate
                ? '\n(forked from checkpoint)'
                : ''
            }`
          }
        ]
      };
    }
  };

  const execCommandTool: XmcpTool = {
    metadata: {
      name: 'chronovm_exec_command',
      description:
        'Execute a shell command inside a ChronoVM sandbox. Returns stdout, stderr and the true exit code (sentinel-stripped).',
      annotations: {
        title: 'Exec Command',
        openWorldHint: true
      }
    },
    schema: {
      vmId: { type: 'string', description: 'Sandbox id returned by chronovm_create_sandbox' },
      command: { type: 'string', description: 'Shell command to run' },
      timeout_ms: { type: 'number', description: 'Timeout in ms', optional: true, minimum: 1000 }
    },
    async handler(raw: Readonly<Record<string, unknown>>): Promise<ToolResult> {
      const args = validateToolArgs(execCommandTool.schema, raw);
      const result = await client.execCommand(String(args.vmId), String(args.command), {
        timeoutMs: typeof args.timeout_ms === 'number' ? args.timeout_ms : undefined
      });
      return { content: [{ type: 'text', text: formatExec(result) }] };
    }
  };

  const checkpointSandboxTool: XmcpTool = {
    metadata: {
      name: 'chronovm_checkpoint_sandbox',
      description:
        'Checkpoint a running ChronoVM sandbox. The returned checkpointId can later be passed to chronovm_create_sandbox to FORK a new VM from this exact state.',
      annotations: {
        title: 'Checkpoint Sandbox',
        idempotentHint: false,
        openWorldHint: true
      }
    },
    schema: {
      vmId: { type: 'string', description: 'Sandbox id to checkpoint' }
    },
    async handler(raw: Readonly<Record<string, unknown>>): Promise<ToolResult> {
      const args = validateToolArgs(checkpointSandboxTool.schema, raw);
      const ckptId = await client.checkpointSandbox(String(args.vmId));
      return { content: [{ type: 'text', text: `Checkpoint created.\ncheckpoint_id: ${ckptId}` }] };
    }
  };

  const forkSandboxTool: XmcpTool = {
    metadata: {
      name: 'chronovm_fork_sandbox',
      description:
        'FORK a new sandbox from an existing checkpoint. Equivalent to createSandbox with template = checkpointId, exposed as its own tool for clarity.',
      annotations: {
        title: 'Fork Sandbox',
        openWorldHint: true
      }
    },
    schema: {
      checkpointId: { type: 'string', description: 'Checkpoint id from chronovm_checkpoint_sandbox' },
      vcpus: { type: 'number', description: 'vCPUs (1..32)', optional: true, minimum: 1, maximum: 32 },
      memory_mb: { type: 'number', description: 'Memory in MiB', optional: true, minimum: 256 }
    },
    async handler(raw: Readonly<Record<string, unknown>>): Promise<ToolResult> {
      const args = validateToolArgs(forkSandboxTool.schema, raw);
      // FORK rule: the create call MUST pass template = checkpointId.
      const result = await client.createSandbox(String(args.checkpointId));
      return {
        content: [
          { type: 'text', text: `Sandbox forked.\nvm_id: ${result.vmId}\nforked_from: ${args.checkpointId}` }
        ]
      };
    }
  };

  const sleepWakeSandboxTool: XmcpTool = {
    metadata: {
      name: 'chronovm_sleep_wake_sandbox',
      description:
        'Sleep or wake a ChronoVM sandbox. Sleeping frees compute while preserving state; waking restores it.',
      annotations: {
        title: 'Sleep/Wake Sandbox',
        idempotentHint: true,
        openWorldHint: true
      }
    },
    schema: {
      vmId: { type: 'string', description: 'Sandbox id' },
      action: {
        type: 'string',
        description: 'Whether to sleep or wake the sandbox',
        enum: ['sleep', 'wake'] as const
      }
    },
    async handler(raw: Readonly<Record<string, unknown>>): Promise<ToolResult> {
      const args = validateToolArgs(sleepWakeSandboxTool.schema, raw);
      const vmId = String(args.vmId);
      const action = String(args.action);
      if (action === 'sleep') await client.sleepSandbox(vmId);
      else await client.wakeSandbox(vmId);
      return { content: [{ type: 'text', text: `Sandbox ${action} requested.\nvm_id: ${vmId}` }] };
    }
  };

  const destroySandboxTool: XmcpTool = {
    metadata: {
      name: 'chronovm_destroy_sandbox',
      description: 'Destroy a ChronoVM sandbox. Idempotent: an already-gone sandbox is success.',
      annotations: {
        title: 'Destroy Sandbox',
        destructiveHint: true,
        idempotentHint: true,
        openWorldHint: true
      }
    },
    schema: {
      vmId: { type: 'string', description: 'Sandbox id to destroy' }
    },
    async handler(raw: Readonly<Record<string, unknown>>): Promise<ToolResult> {
      const args = validateToolArgs(destroySandboxTool.schema, raw);
      const vmId = String(args.vmId);
      await client.deleteSandbox(vmId);
      return { content: [{ type: 'text', text: `Sandbox destroyed (or already gone).\nvm_id: ${vmId}` }] };
    }
  };

  /**
   * runCodeTool: convenience wrapper that creates (or reuses) a sandbox and
   * runs code inside it. When `vmId` is given, code runs there directly.
   */
  const runCodeTool: XmcpTool = {
    metadata: {
      name: 'chronovm_run_code',
      description:
        'Run code in a ChronoVM microVM. Creates a fresh sandbox when no vmId is supplied, executes the code via the shell, and reports output. Optionally destroys the sandbox afterwards.',
      annotations: {
        title: 'Run Code',
        openWorldHint: true
      }
    },
    schema: {
      code: { type: 'string', description: 'Shell snippet to execute' },
      language: {
        type: 'string',
        description: 'Hint for the runtime; informational only',
        enum: ['bash', 'node', 'python'] as const,
        optional: true
      },
      vmId: { type: 'string', description: 'Existing sandbox id; omit to create one', optional: true },
      destroy_after: { type: 'boolean', description: 'Destroy the sandbox after running', optional: true }
    },
    async handler(raw: Readonly<Record<string, unknown>>): Promise<ToolResult> {
      const args = validateToolArgs(runCodeTool.schema, raw);
      let vmId = typeof args.vmId === 'string' ? args.vmId : undefined;
      let created = false;

      if (vmId === undefined) {
        const sandbox = await client.createSandbox();
        vmId = sandbox.vmId;
        created = true;
      }

      const targetVmId = vmId;
      const code = String(args.code);
      const lang = typeof args.language === 'string' ? args.language : 'bash';
      const quoted = `'${code.replace(/'/g, `'\\''`)}'`;
      const cmd =
        lang === 'python'
          ? `python3 -c ${quoted}`
          : lang === 'node'
            ? `node -e ${quoted}`
            : code;
      try {
        const result = await client.execCommand(targetVmId, cmd, {});
        const lines = [
          created ? `(fresh sandbox ${targetVmId})` : `(sandbox ${targetVmId})`,
          formatExec(result)
        ];
        return { content: [{ type: 'text', text: lines.join('\n') }] };
      } finally {
        if (created && args.destroy_after === true) {
          await client.deleteSandbox(targetVmId);
        }
      }
    }
  };

  const tools: readonly XmcpTool[] = [
    runCodeTool,
    createSandboxTool,
    execCommandTool,
    checkpointSandboxTool,
    forkSandboxTool,
    sleepWakeSandboxTool,
    destroySandboxTool
  ];

  return {
    client,
    runCodeTool,
    createSandboxTool,
    execCommandTool,
    checkpointSandboxTool,
    forkSandboxTool,
    sleepWakeSandboxTool,
    destroySandboxTool,
    tools,
    /** Invoke any tool by its raw (unvalidated) MCP argument object. */
    async call(name: string, rawArgs: Readonly<Record<string, unknown>>): Promise<ToolResult> {
      const tool = tools.find((t) => t.metadata.name === name);
      if (!tool) throw new Error(`Unknown tool "${name}"`);
      // Validate here so `call` enforces the schema even for direct invocations.
      validateToolArgs(tool.schema, rawArgs);
      return tool.handler(rawArgs as ToolArgs);
    }
  };
}

export type ChronoVMToolBundle = ReturnType<typeof createChronoVMToolBundle>;
