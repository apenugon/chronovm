# agent-framework-chronovm

CodeAct provider & `execute_code` tool for [Microsoft Agent
Framework](https://github.com/microsoft/agent-framework), backed by
**ChronoVM** bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

- **Zero third-party runtime dependencies** — Python stdlib only (`urllib`,
  `json`, `base64`, `asyncio`).
- **Strictly typed** — `py.typed` marker, `from __future__ import annotations`
  everywhere, complete annotations, verified with `mypy --strict`.
- **No secrets on disk** — the API key is read from memory or the
  `CHRONOVM_API_KEY` environment variable; env secrets are injected into the
  microVM through base64-wrapped payloads only.

## Installation

```bash
pip install agent-framework-chronovm          # from source: pip install .
# Optional: only needed to attach the provider to a real Agent
pip install "agent-framework-chronovm[agent-framework]"
```

Requires Python ≥ 3.10.

## Quick start (standalone `execute_code` tool)

Mirrors the `HyperlightExecuteCodeTool` sample
(`python/samples/02-agents/tools/local_code_interpreter/`):

```python
from agent_framework_chronovm import ChronoVMExecuteCodeTool

async with ChronoVMExecuteCodeTool() as execute_code:  # deletes the VM on exit
    outputs = await execute_code(code="print(6 * 7)")
    print(outputs)  # [{"type": "text", "text": "42"}]
```

The tool's own `description` advertises `call_tool(...)` and any registered
host tools, so no extra agent instructions are required:

```python
tool = ChronoVMExecuteCodeTool(tools=[compute, fetch_data])
agent = Agent(client=..., tools=[tool])  # AF integration (optional dep)
```

## Quick start (CodeAct provider)

Structural mirror of `HyperlightCodeActProvider`:

```python
from agent_framework_chronovm import ChronoVMCodeActProvider, ChronoVMConfig

codeact = ChronoVMCodeActProvider(
    config=ChronoVMConfig(),  # base_url="https://chronovm.com", CHRONOVM_API_KEY fallback
    tools=[fetch_docs, query_data],
)

agent = Agent(client=..., context_providers=[codeact])  # AF integration
```

`before_run(*, agent, session, context, state)` snapshots the tool registry,
computes the effective approval mode, injects the CodeAct guidance block via
`context.extend_instructions(source_id, ...)`, and registers a run-scoped
`execute_code` tool via `context.extend_tools(source_id, [run_tool])` — the
same lifecycle contract as the Hyperlight provider.

## ChronoVM microVM features

| Feature | API call | Notes |
| --- | --- | --- |
| Persistent session VM | `POST /edge/v1/sandboxes` | Lazy on first `execute_code`; interpreter state persists across calls |
| Fork from snapshot | `POST /edge/v1/sandboxes` with `template=<ckpt_id>` | `provider.snapshot()` → `provider.fork()` |
| Checkpoint | `POST /edge/v1/sandboxes/{id}/checkpoint` | Id read from `daemon.ckpt_id` / `checkpoint_id` |
| Hibernate / resume | `POST .../sleep`, `POST .../wake` | `provider.sleep()` / `provider.wake()` |
| Idempotent cleanup | `DELETE /edge/v1/sandboxes/{id}` | 404 treated as success; sync/async context managers |
| Secret-safe env | base64-wrapped `sh -c` script | Keys validated against `^[A-Za-z_][A-Za-z0-9_]*$` |
| Output parsing | `daemon.clean_stdout` / `daemon.stdout` / `daemon.output` | `__CMD_DONE__:<exit>` sentinel stripped; exit code falls back to sentinel |

## Verification

```bash
MYPYPATH=src mypy --strict src tests
PYTHONPATH=src python3 -m unittest discover -s tests -v
```

## License

Apache-2.0