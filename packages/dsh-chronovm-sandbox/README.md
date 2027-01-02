# dsh-chronovm-sandbox

ChronoVM bare-metal Linux microVM sandbox plugin for **DeepSeek Harness
(`dsh`)**: a streamable-HTTP MCP integration to the ChronoVM execution cloud
plus two bundled microVM swarm skills.

## What it does

The plugin ships as a `dsh` **bundle** (a `cordis.patch.yml` patch, no build
step, zero external dependencies) that registers two Cordis services:

1. **`chronovm-mcp`** — an `@deepseek-ai/dsh-mcp-client` service speaking the
   Streamable HTTP MCP protocol against the ChronoVM endpoint
   `https://chronovm.com/mcp` (overridable with `CHRONOVM_MCP_URL`), with
   startup/reconnect resilience and 120 s tool-call timeouts.
2. **`chronovm-skills`** — an `@deepseek-ai/dsh-skill-filesystem` service
   serving the two skills in `skills/` from this package (override with
   `CHRONOVM_SKILL_ROOT`):
   - `chronovm-microvm-sandbox` — isolated microVM execution, checkpointing,
     idle sleep, and mandatory teardown.
   - `chronovm-parallel-swarm` — checkpoint-once / fork-N parallel evaluation
     and test swarms with guaranteed teardown of every fork.

## Install

```bash
dsh plugin add dsh-chronovm-sandbox
```

The package has **zero runtime dependencies, zero build scripts, and zero
native addons**, so installation is instant and never triggers
`ERR_PNPM_IGNORED_BUILDS`. Requires Node >= 20.

## Authentication

ChronoVM is a **hosted service at `https://chronovm.com`** — the plugin talks
to the public cloud over HTTPS; nothing runs locally.

- **Zero signup:** with no key configured, the zero-auth MCP tool
  `mint_agent_trial_key` provisions a live 24h trial key (`$0.25` credit,
  ~30+ real KVM microVM runs, 1 concurrent 2-vCPU/2-GiB VM, one mint per IP
  per 24h). The skills instruct the agent to call it automatically.
- **Higher limits:** export a ChronoVM API key and the plugin attaches it as a
  `Bearer` header automatically:

  ```bash
  export CHRONOVM_API_KEY="<your-chronovm-api-key>"
  ```

## Environment variables

| Variable | Default | Purpose |
| --- | --- | --- |
| `CHRONOVM_MCP_URL` | `https://chronovm.com/mcp` | Override the MCP endpoint |
| `CHRONOVM_API_KEY` | _(unset)_ | Bearer key for authenticated/higher-limit sandboxes |
| `CHRONOVM_SKILL_ROOT` | package `skills/` dir | Override the bundled skills directory |

## License

MIT — see [LICENSE](./LICENSE). ChronoVM service plans and pricing:
<https://chronovm.com>