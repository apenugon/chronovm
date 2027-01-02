# ChronoVM × OpenClaw Integration Guide


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_openclaw) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_openclaw) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_openclaw) · [Cost Calculator](https://chronovm.com/?view=calculator)

Run [OpenClaw](https://github.com/openclaw/openclaw) (`★397k+`) agent tool executions inside hardware-isolated **bare-metal AMD Zen 5 Linux 6.12 KVM microVMs** using the live npm plugin **`npm install openclaw-sandbox-chronovm`** ([source](https://github.com/apenugon/chronovm/tree/main/packages/openclaw-sandbox-chronovm), `openclaw/plugin-sdk/sandbox` `registerSandboxBackend`).

## Why ChronoVM for OpenClaw Agents
- **True KVM hardware isolation per agent session:** dedicated Linux 6.12 kernel + seccomp/namespace containment, replacing local Docker sockets with zero host exposure.
- **Sub-20 ms warm boot & 32-vCPU elastic burst:** 1–2 vCPU sandboxes burst up to 32 physical AMD EPYC 9R45 Zen 5 cores during builds and test suites.
- **Live Merkle CoW `checkpoint()` & `$0/hr` `sleep()`/`wake()`:** freeze idle OpenClaw sessions at `$0/hr` during LLM or human-in-the-loop waits and resume in milliseconds.
- **Zero runtime dependencies:** Web-standard `fetch` + `Uint8Array`, `tsc --strict` verified, `340 ms` live E2E lifecycle pass over public HTTPS.

## 1. Claim a Free `$5` Starter API Key (No Credit Card)

- **Humans (1-click GitHub OAuth):** [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_openclaw&utm_medium=guide) — `$0/mo`, `$5` starter credit, 2 concurrent 4-vCPU sandboxes, `$0/hr` idle sleep.
- **Autonomous Agents (Zero Browser):** call `POST https://chronovm.com/edge/v1/agent/trial` (or zero-auth MCP tool `mint_agent_trial_key` at `https://chronovm.com/mcp`) for an instant `$0.25` 24h `cvm_trk_*` trial key.

## 2. Register the ChronoVM Sandbox Backend in OpenClaw

```ts
import { registerSandboxBackend } from "openclaw/plugin-sdk/sandbox";
import { createChronoVMSandboxRegistration } from "openclaw-sandbox-chronovm";

registerSandboxBackend(
  "chronovm",
  createChronoVMSandboxRegistration({
    apiKey: process.env.CHRONOVM_API_KEY,
    image: "ubuntu:24.04",
    vcpus: 2,
    memoryMb: 512,
    workdir: "/workspace",
  }),
);
```

## 3. Or Connect via Remote Streamable HTTP MCP (Zero Plugin Install)

OpenClaw also supports ChronoVM's remote Streamable HTTP MCP server directly (`16` tools, `7` prompts, `39` live resources):

```json
{
  "mcpServers": {
    "chronovm": {
      "type": "http",
      "url": "https://chronovm.com/mcp",
      "headers": {
        "Authorization": "Bearer ${CHRONOVM_API_KEY}"
      }
    }
  }
}
```

## 4. Source & Verification
- Plugin source & manifest (`openclaw.plugin.json`): [`packages/openclaw-sandbox-chronovm`](https://github.com/apenugon/chronovm/tree/main/packages/openclaw-sandbox-chronovm)
- Live E2E verified on bare-metal AMD Zen 5 (`create` → `runShellCommand` w/ `stdin` + `args` + `nproc=32` → Merkle CoW `checkpoint` → `$0/hr` `sleep`/`wake` → `removeRuntime`): **`340 ms`** total.
- Scale up to **Builder (`$29/mo` w/ `$30` credit, 8 concurrent VMs)** at [chronovm.com/builder](https://chronovm.com/builder?utm_source=docs_openclaw) or **Pro (`$149/mo` w/ `$150` credit, 32 concurrent VMs + Blackwell GPU teleport)** at [chronovm.com/pro](https://chronovm.com/pro?utm_source=docs_openclaw).
