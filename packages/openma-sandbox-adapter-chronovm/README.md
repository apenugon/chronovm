# `openma-sandbox-adapter-chronovm`

ChronoVM bare-metal AMD Zen 5 Linux 6.12 KVM microVM `SandboxPort` adapter for [Open Managed Agents (`openma-ai/open-managed-agents`)](https://github.com/openma-ai/open-managed-agents).

- Implements `SandboxPort`: `exec`, `resolveWorkspaceRoot`, `setEnvVars`, `registerCommandSecrets` (prefix-scoped secret injection), `readFile`, binary-safe `readFileBytes`, `writeFile`, binary-safe `writeFileBytes`, `$0/hr` Merkle `pause()` / `resume()`, and `destroy()`.
- **Free starter credit ($5, no card):** https://chronovm.com/studio?tab=billing&mode=register&utm_source=openma_chronovm
- **Zero-browser $0.25 agent trial key:** `POST https://chronovm.com/edge/v1/agent/trial`
