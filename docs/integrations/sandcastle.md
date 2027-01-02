# Using ChronoVM with Sandcastle (`@ai-hero/sandcastle`) — Bare-Metal KVM MicroVMs


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_sandcastle) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_sandcastle) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_sandcastle) · [Cost Calculator](https://chronovm.com/?view=calculator)

Run every **Sandcastle** (`@ai-hero/sandcastle`) coding or research agent inside a hardware-isolated **bare-metal AMD Zen 5 Linux 6.12 KVM microVM** via the published **`sandcastle-chronovm`** community sandbox provider (`npm install sandcastle-chronovm`).

> **Live End-to-End Proof (`@ai-hero/sandcastle@0.21.0` + `sandcastle-chronovm@0.1.0`):** `549.5 ms` end-to-end `createSandbox()` (provision KVM microVM → clone git repo into `/workspace/repo` → `execCommand` with `ENV` forwarding → clean destroy) on live `https://chronovm.com` bare-metal Zen 5 (`32` host threads, Linux `6.12.20`). See [`mattpocock/sandcastle#1980`](https://github.com/mattpocock/sandcastle/issues/1980).

---

## 1. Install `sandcastle-chronovm` from npm

```bash
npm install sandcastle-chronovm @ai-hero/sandcastle
```

Mint a free **`$5.00` starter API key** in 1 click (no credit card required):
**[https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_sandcastle](https://chronovm.com/studio?tab=billing&mode=register&utm_source=docs_sandcastle)**

**Autonomous AI agents (zero browser):** Call `POST https://chronovm.com/edge/v1/agent/trial` or the zero-auth MCP tool `mint_agent_trial_key` on `https://chronovm.com/mcp` for an instant `$0.25` 24-hour trial key.

---

## 2. Pass `chronovm()` to Sandcastle `run()`

`sandcastle-chronovm` is built directly on `createIsolatedSandboxProvider()` from `@ai-hero/sandcastle`, implementing `create`, `exec` (with `env`, `cwd`, base64 `stdin`, streaming `onLine`, and `AbortSignal` guest-process kill), `copyIn` (single files & `.git` directories via chunked tar+base64), `copyFileOut`, and idempotent `close`:

```ts
import { run } from "@ai-hero/sandcastle";
import { chronovm } from "sandcastle-chronovm";

const result = await run({
  sandbox: chronovm({
    // Defaults to process.env.CHRONOVM_API_KEY (`cvm_org_*` or `cvm_trk_*`)
    template: "base", // or "coding-agent", "smp-4vcpu"
    vcpus: 4,         // scale live up to 32 vCPU / 64 GiB on Pro
    memMib: 4096,
    timeoutSecs: 120,
    env: { NODE_ENV: "test" },
  }),
  agent,
  prompt: "Fix the failing unit tests, verify with npm test, and commit the patch.",
});
```

Set your API key and run:

```bash
export CHRONOVM_API_KEY="cvm_..."
npx tsx run-sandcastle.ts
```

---

## 3. Why Bare-Metal KVM MicroVMs for Sandcastle Swarms?

| Capability | Docker / Local Container | ChronoVM (`sandcastle-chronovm`) |
| --- | --- | --- |
| **Isolation boundary** | Shared host kernel | **Hardware KVM EPT + dedicated Linux 6.12 kernel** + SSRF egress firewall |
| **Public boot TTI** | `1–5 s` | **`12.47 ms` median (`9.76 ms` min)** verified on GitHub `ubuntu-latest` CI |
| **Parallel swarm burst (`10×`)** | Host CPU contention | **`29.98 ms` median (`144.5 ms` wall)** on bare-metal AMD Zen 5 |
| **Idle cost between agent steps** | Keeps billing or loses RAM | **`$0.00/hr`** memory-preserving sleep (`POST /edge/v1/sandboxes/{id}/sleep`) |
| **Peak burst compute** | Host laptop limits | **Up to `32 vCPU / 64 GiB` live scaling** without reboot + optional RTX PRO 6000 Blackwell GPU |

---

## 4. Pair with MCP & Parallel Swarms

- **Zero-install Remote MCP (Claude Code / Cursor / Codex):**
  ```bash
  claude mcp add --transport http chronovm https://chronovm.com/mcp
  # or stdio via npm:
  npx -y chronovm-mcp
  ```
- **TypeScript SDK (`chronovm` on npm):** `npm install chronovm`
- **Python SDK (`chronovm` on PyPI):** `pip install chronovm`
- **Source & Examples:** [github.com/apenugon/chronovm/tree/main/packages/sandcastle-chronovm](https://github.com/apenugon/chronovm/tree/main/packages/sandcastle-chronovm)
- **Upgrade for Parallel Sandcastle Swarms:** [Builder `$29/mo` (`8` concurrent VMs, `$30` credit)](https://chronovm.com/builder?utm_source=docs_sandcastle) · [Pro `$149/mo` (`32` concurrent VMs, `32 vCPU / 64 GiB`, `$150` credit)](https://chronovm.com/pro?utm_source=docs_sandcastle) · [Founding Swarm Partners (`/partners`)](https://chronovm.com/partners?utm_source=docs_sandcastle)
