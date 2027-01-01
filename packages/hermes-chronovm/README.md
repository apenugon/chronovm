# `hermes-chronovm`

ChronoVM bare-metal AMD Zen 5 KVM microVM `TerminalEnvironmentProvider` plugin for [NousResearch Hermes Agent](https://github.com/NousResearch/hermes-agent) (`TERMINAL_ENV=chronovm`).

## Install

```bash
pip install "git+https://github.com/apenugon/chronovm.git#subdirectory=packages/hermes-chronovm"
```

## Usage in Hermes Agent

Register the plugin via `PluginContext.register_terminal_environment_provider` (called by `hermes_chronovm.register(ctx)`), set `CHRONOVM_API_KEY`, and select:

```bash
export TERMINAL_ENV=chronovm
```

- Strips `CHRONOVM_API_KEY` from all agent-spawned subprocesses (`strip_env_keys`).
- Supports `container_cpu`, `container_memory` (GiB or MiB), and `persistent=True` (`$0.00/hr` Merkle `/sleep` on `cleanup()`).

## Free API Keys

- **$5 Free Starter Credit (no card):** https://chronovm.com/studio?tab=billing&mode=register&utm_source=hermes_chronovm
- **Zero-browser $0.25 Agent Trial Key:** `POST https://chronovm.com/edge/v1/agent/trial`
