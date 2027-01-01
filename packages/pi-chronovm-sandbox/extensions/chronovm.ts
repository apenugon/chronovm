/**
 * ChronoVM Bare-Metal Zen 5 KVM MicroVM Extension for Pi Coding Agent
 * (`earendil-works/pi`).
 *
 * Delegates Pi's built-in `read`, `write`, `edit`, `bash`, and `!` user bash
 * operations into an isolated Linux 6.12 KVM microVM on ChronoVM (~82 ms boot,
 * 32-vCPU burst SMP, ~12 ms Merkle CoW `/chronovm-fork`, $0/hr auto-sleep).
 *
 * Usage:
 *   export CHRONOVM_API_KEY="cvm_..."
 *   pi -e ./extensions/chronovm.ts --chronovm new
 *   pi -e ./extensions/chronovm.ts --chronovm sbx-1234abcd:/workspace
 */

import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import {
  createBashTool,
  createEditTool,
  createReadTool,
  createWriteTool,
} from "@earendil-works/pi-coding-agent";
import {
  ChronoVMPiClient,
  createChronoVMBashOps,
  createChronoVMEditOps,
  createChronoVMReadOps,
  createChronoVMWriteOps,
  parseChronoVMFlag,
  shQuote,
  type SandboxHandle,
} from "../src/client.ts";

export default function (pi: ExtensionAPI) {
  pi.registerFlag("chronovm", {
    description:
      "Run tools in a ChronoVM Zen 5 KVM microVM: `new`, `sbx-id`, or `sbx-id:/remote/path`",
    type: "string",
  });

  const localCwd = process.cwd();
  const localRead = createReadTool(localCwd);
  const localWrite = createWriteTool(localCwd);
  const localEdit = createEditTool(localCwd);
  const localBash = createBashTool(localCwd);

  let client: ChronoVMPiClient | null = null;
  let active: SandboxHandle | null = null;
  let lastCheckpoint: string | null = null;

  const getActive = () => (client && active ? { client, active } : null);

  pi.registerTool({
    ...localRead,
    async execute(id, params, signal, onUpdate, _ctx) {
      const state = getActive();
      if (state) {
        const ops = createChronoVMReadOps(
          state.client,
          state.active.vmId,
          state.active.remoteCwd,
          localCwd,
        );
        const tool = createReadTool(localCwd, {
          operations: {
            ...ops,
            readFile: async (p) => Buffer.from(await ops.readFile(p)),
          },
        });
        return tool.execute(id, params, signal, onUpdate);
      }
      return localRead.execute(id, params, signal, onUpdate);
    },
  });

  pi.registerTool({
    ...localWrite,
    async execute(id, params, signal, onUpdate, _ctx) {
      const state = getActive();
      if (state) {
        const tool = createWriteTool(localCwd, {
          operations: createChronoVMWriteOps(
            state.client,
            state.active.vmId,
            state.active.remoteCwd,
            localCwd,
          ),
        });
        return tool.execute(id, params, signal, onUpdate);
      }
      return localWrite.execute(id, params, signal, onUpdate);
    },
  });

  pi.registerTool({
    ...localEdit,
    async execute(id, params, signal, onUpdate, _ctx) {
      const state = getActive();
      if (state) {
        const ops = createChronoVMEditOps(
          state.client,
          state.active.vmId,
          state.active.remoteCwd,
          localCwd,
        );
        const tool = createEditTool(localCwd, {
          operations: {
            ...ops,
            readFile: async (p) => Buffer.from(await ops.readFile(p)),
          },
        });
        return tool.execute(id, params, signal, onUpdate);
      }
      return localEdit.execute(id, params, signal, onUpdate);
    },
  });

  pi.registerTool({
    ...localBash,
    async execute(id, params, signal, onUpdate, _ctx) {
      const state = getActive();
      if (state) {
        const ops = createChronoVMBashOps(
          state.client,
          state.active.vmId,
          state.active.remoteCwd,
          localCwd,
        );
        const tool = createBashTool(localCwd, {
          operations: {
            exec: (command, cwd, options) =>
              ops.exec(command, cwd, {
                ...options,
                onData: (chunk) => options.onData(Buffer.from(chunk)),
              }),
          },
        });
        return tool.execute(id, params, signal, onUpdate);
      }
      return localBash.execute(id, params, signal, onUpdate);
    },
  });

  pi.registerCommand("chronovm-checkpoint", {
    description: "Create a Merkle CoW memory+disk checkpoint of the active ChronoVM microVM",
    handler: async (_args, ctx) => {
      const state = getActive();
      if (!state) {
        ctx.ui.notify("ChronoVM is not active (start Pi with --chronovm new)", "warning");
        return;
      }
      lastCheckpoint = await state.client.checkpoint(state.active.vmId);
      ctx.ui.notify(`ChronoVM checkpoint created: ${lastCheckpoint}`, "info");
    },
  });

  pi.registerCommand("chronovm-fork", {
    description: "Merkle CoW fork (~12 ms) from the latest checkpoint and switch Pi to the new branch",
    handler: async (args, ctx) => {
      const state = getActive();
      if (!state) {
        ctx.ui.notify("ChronoVM is not active (start Pi with --chronovm new)", "warning");
        return;
      }
      const ckpt = args.trim() || lastCheckpoint || (await state.client.checkpoint(state.active.vmId));
      lastCheckpoint = ckpt;
      const forkedId = await state.client.forkFromCheckpoint(ckpt);
      active = { vmId: forkedId, remoteCwd: state.active.remoteCwd, ephemeral: true };
      ctx.ui.setStatus(
        "chronovm",
        ctx.ui.theme.fg("accent", `ChronoVM: ${active.vmId}:${active.remoteCwd}`),
      );
      ctx.ui.notify(`Forked ${ckpt} → ${forkedId} (active)`, "info");
    },
  });

  pi.registerCommand("chronovm-sleep", {
    description: "Pause the active ChronoVM microVM to $0/hr durable snapshot",
    handler: async (_args, ctx) => {
      const state = getActive();
      if (!state) return;
      await state.client.sleep(state.active.vmId);
      ctx.ui.notify(`ChronoVM ${state.active.vmId} sleeping ($0/hr)`, "info");
    },
  });

  pi.on("session_start", async (_event, ctx) => {
    const raw = pi.getFlag("chronovm") as string | undefined;
    if (!raw) return;
    const parsed = parseChronoVMFlag(raw);
    client = new ChronoVMPiClient();
    const vmId = parsed.vmId ?? (await client.createSandbox());
    await client.exec(vmId, `mkdir -p ${shQuote(parsed.remoteCwd)}`);
    active = {
      vmId,
      remoteCwd: parsed.remoteCwd,
      ephemeral: !parsed.vmId,
    };
    ctx.ui.setStatus(
      "chronovm",
      ctx.ui.theme.fg("accent", `ChronoVM: ${active.vmId}:${active.remoteCwd}`),
    );
    ctx.ui.notify(
      `ChronoVM Zen 5 KVM active: ${active.vmId}:${active.remoteCwd}`,
      "info",
    );
  });

  pi.on("user_bash", () => {
    const state = getActive();
    if (!state) return;
    const ops = createChronoVMBashOps(
      state.client,
      state.active.vmId,
      state.active.remoteCwd,
      localCwd,
    );
    return {
      operations: {
        exec: (command, cwd, options) =>
          ops.exec(command, cwd, {
            ...options,
            onData: (chunk) => options.onData(Buffer.from(chunk)),
          }),
      },
    };
  });

  pi.on("before_agent_start", async (event) => {
    const state = getActive();
    if (!state) return;
    return {
      systemPrompt: event.systemPrompt.replace(
        `Current working directory: ${localCwd}`,
        `Current working directory: ${state.active.remoteCwd} (ChronoVM Zen 5 KVM microVM: ${state.active.vmId})`,
      ),
    };
  });

  pi.on("session_shutdown", async () => {
    const state = getActive();
    if (!state) return;
    try {
      if (state.active.ephemeral) {
        await state.client.deleteSandbox(state.active.vmId);
      } else {
        await state.client.sleep(state.active.vmId);
      }
    } catch {
      // Best-effort cleanup on shutdown.
    }
  });
}
