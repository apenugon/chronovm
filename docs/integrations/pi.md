# Pi Coding Agent (`earendil-works/pi`) + ChronoVM Bare-Metal KVM MicroVMs


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_pi) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_pi) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_pi) · [Cost Calculator](https://chronovm.com/?view=calculator)

Run [Pi Coding Agent (`earendil-works/pi`)](https://github.com/earendil-works/pi) file and shell tools (`read`, `write`, `edit`, `bash`, and `!` user bash) inside hardware-isolated **bare-metal AMD Zen 5 Linux 6.12 KVM microVMs** (`~80–115 ms` boot, **`~31 ms` HTTPS Merkle CoW fork**, `$0/hr` auto-sleep) via the live npm package **`npm install pi-chronovm-sandbox`** ([source](https://github.com/apenugon/chronovm/tree/main/packages/pi-chronovm-sandbox)).

## 1-Minute Setup

1. Claim a free Starter API key (**$5 credit (~330 active VM hours), no card required**, `$0/hr` auto-sleep) at [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=pi).
2. Export `CHRONOVM_API_KEY` and launch Pi with the ChronoVM extension:

```bash
export CHRONOVM_API_KEY="cvm_..."

# Boot a fresh Zen 5 KVM microVM for this Pi session
pi -e ./packages/pi-chronovm-sandbox/extensions/chronovm.ts --chronovm new

# Or attach to an existing sandbox ID
pi -e ./packages/pi-chronovm-sandbox/extensions/chronovm.ts --chronovm sbx-1234abcd
```

## What the Extension Overrides

Modeled on Pi's official `examples/extensions/ssh.ts`, `pi-chronovm-sandbox` transparently delegates tool operations to your KVM microVM while keeping the Pi TUI local:

- **`ReadOperations` / `WriteOperations` / `EditOperations`** — reads and writes files directly inside `/workspace` on the microVM.
- **`BashOperations` & `user_bash`** — executes both agent shell calls and interactive `!` commands inside the isolated guest Linux 6.12 kernel.
- **System prompt `cwd`** — rewrites the working directory context so Pi reasons accurately about the remote microVM filesystem.

## Interactive TUI Slash Commands

| Command | Action |
|---|---|
| `/chronovm-checkpoint [label]` | Save an instant Merkle copy-on-write snapshot of the current microVM workspace |
| `/chronovm-fork <checkpoint-id>` | Fork a fresh microVM branch (`~31 ms` measured over HTTPS) and re-target Pi to the fork |
| `/chronovm-sleep` | Hibernate the microVM to `$0/hr` idle storage while preserving `/workspace` |

## Links

- **Package source & unit tests:** [packages/pi-chronovm-sandbox](https://github.com/apenugon/chronovm/tree/main/packages/pi-chronovm-sandbox)
- **Free Starter ($5 credit, no card):** [chronovm.com/studio](https://chronovm.com/studio?tab=billing&mode=register&utm_source=pi)
- **Remote MCP Docs:** [chronovm.com/docs/mcp](https://chronovm.com/docs/mcp)
