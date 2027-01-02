# OpenAI Codex CLI + ChronoVM Bare-Metal Zen 5 KVM MicroVMs


**Start in 10 seconds:** [Get Free $5 API Key (1-Click GitHub →)](https://chronovm.com/edge/auth/github/start?utm_source=docs_codex) · [Open Studio](https://chronovm.com/studio) · [Builder $29/mo (8 VMs · $30 credit)](https://chronovm.com/builder?utm_source=docs_codex) · [Pro $149/mo (32 VMs · $150 credit · GPU)](https://chronovm.com/pro?utm_source=docs_codex) · [Cost Calculator](https://chronovm.com/?view=calculator)

Give [OpenAI Codex CLI (`openai/codex`)](https://github.com/openai/codex) isolated **bare-metal AMD Zen 5 Linux 6.12 KVM microVMs** (`~80 ms` cold create, `~12 ms` Merkle CoW forks, 32-vCPU burst SMP, `$0/hr` auto-sleep, and conflict-free 3-way `chronofs_merge`) via Codex's native Streamable HTTP MCP client.

## 1-Line Setup

### Zero-Auth Quickstart (Codex self-mints a trial key)

```bash
codex mcp add chronovm --url https://chronovm.com/mcp
```

ChronoVM exposes 5 zero-auth tools — including `mint_agent_trial_key` — so Codex can run live sandbox benchmarks or mint an instant trial key without leaving the terminal.

### Authenticated Setup (Free $5 Credit, Persistent Sandboxes)

1. Get a free API key ($5 starter credit, no card required for Hobby tier, `$0/hr` auto-sleep):
   **https://chronovm.com/studio?tab=billing&mode=register&utm_source=codex**
2. Register the Streamable HTTP MCP server with `bearer_token_env_var`:

```bash
export CHRONOVM_API_KEY="cvm_..."
codex mcp add chronovm --url https://chronovm.com/mcp --bearer-token-env-var CHRONOVM_API_KEY
```

Or add directly to `~/.codex/config.toml`:

```toml
[mcp_servers.chronovm]
url = "https://chronovm.com/mcp"
bearer_token_env_var = "CHRONOVM_API_KEY"
```

Verify registration:

```bash
codex mcp get chronovm
```

## Available MCP Tools (16)

| Category | Tools |
|---|---|
| MicroVM Lifecycle & Merkle CoW | `vm_fork`, `vm_exec`, `vm_checkpoint`, `vm_stop`, `sandbox_scale` |
| Parallel Branch Diff & Merge | `chronofs_diff`, `chronofs_merge`, `simulation_run`, `rl_rollout` |
| Tier-0 Wasm & GPU | `wasm_run`, `gpu_status` |
| Zero-Auth Discovery & Trial | `mint_agent_trial_key`, `playground_wasm_erp`, `playground_swarm_merge`, `agent_swarm_cost_calculator`, `get_pricing_and_pro_upgrade` |

## Example Codex Prompt

> "Use `chronovm` to fork two bare-metal Zen 5 sandboxes (`vm_fork`), test Refactor A and Refactor B in parallel with `vm_exec`, inspect changes with `chronofs_diff`, and merge the winning branch."

## Pure-Rust `EnvironmentProvider` Crate (`codex-chronovm-exec-provider`)

Building directly on [`openai/codex`](https://github.com/openai/codex) (`codex-rs/exec-server/src/environment_provider.rs`)? Use our zero-OpenSSL (`rustls-tls`, `#![forbid(unsafe_code)]`, `40/40` unit tests + live E2E PASS: `149.7 ms` first exec, `61.0 ms` Merkle CoW checkpoint, `63.3 ms` fork, `166.4 ms` `$0/hr` sleep+wake) pure-Rust crate:

- **Source:** [`packages/codex-chronovm-exec-provider`](https://github.com/apenugon/chronovm/tree/main/packages/codex-chronovm-exec-provider)
- **Public Live Benchmark Proof:** [Microsoft GitHub-Hosted Run #53216232929](https://github.com/apenugon/chronovm/actions/runs/53216232929)
