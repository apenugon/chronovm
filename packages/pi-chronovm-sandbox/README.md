# `pi-chronovm-sandbox`

Zero-dependency **Pi Coding Agent (`earendil-works/pi`)** extension & Pi Package that delegates `read`, `write`, `edit`, `bash`, and `!` user commands into an isolated **bare-metal AMD Zen 5 Linux 6.12 KVM microVM** on ChronoVM.

## Features

- **Zero Core Patches:** Implements Pi's official `ReadOperations`, `WriteOperations`, `EditOperations`, and `BashOperations` (modeled directly on `examples/extensions/ssh.ts`).
- **Bare-Metal Zen 5 KVM Speed:** ~82 ms cold boot, 32-vCPU burst SMP, ~12 ms Merkle CoW forks.
- **Built-in TUI Commands:**
  - `/chronovm-checkpoint` — snapshot live VM RAM + disk state (`ck-...`)
  - `/chronovm-fork` — Merkle CoW fork from checkpoint (~12 ms) and switch Pi to the new branch
  - `/chronovm-sleep` — pause sandbox to `$0/hr` durable snapshot
- **Free $5 Starter Credit:** [Get your ChronoVM API key](https://chronovm.com/studio?tab=billing&mode=register&utm_source=pi) (`$0/hr` auto-sleep, instant wake).

## Usage

```bash
export CHRONOVM_API_KEY="cvm_..."

# Try for one session (boots a fresh ephemeral Zen 5 KVM microVM):
pi -e ./packages/pi-chronovm-sandbox/extensions/chronovm.ts --chronovm new

# Or attach to an existing ChronoVM sandbox at a custom workspace path:
pi -e ./packages/pi-chronovm-sandbox/extensions/chronovm.ts --chronovm sbx-1234abcd:/workspace

# Or install as a local Pi package:
pi install ./packages/pi-chronovm-sandbox
```
