# open-webui-chronovm

**Run code & shell commands inside ChronoVM bare-metal microVMs, directly from Open WebUI.**

`open-webui-chronovm` is an Open WebUI **Tool** (and code-execution) integration backed by
**ChronoVM** — bare-metal **AMD Zen 5**, **Linux 6.12**, **KVM microVMs** that boot in
milliseconds and can be paused, checkpointed, and forked.

- **Zero required runtime dependencies** — Python standard library only (`urllib`).
- **Strictly typed** — `from __future__ import annotations`, full annotations, ships `py.typed`,
  verified with `mypy --strict`.
- **Opportunistic Pydantic** — uses Pydantic's `BaseModel` for `Valves` when present (the Open
  WebUI runtime ships it) and falls back to an identical `dataclass` otherwise. Neither is
  required for tests or type-checking.
- **Secret-safe** — API key and per-command env vars are injected via base64-wrapped shell
  scripts and never written to disk.

---

## Three ways to connect ChronoVM to Open WebUI

### 1. One-click: paste `chronovm_openwebui_tool.py` (recommended)

`chronovm_openwebui_tool.py` is a **single, self-contained file** that follows the Open WebUI
community **Tool** standard exactly. Drop it straight into the editor:

1. Open WebUI → **Workspace → Tools → + New Tool** (or Functions → Tools).
2. Paste the entire contents of [`chronovm_openwebui_tool.py`](./chronovm_openwebui_tool.py).
3. Set the **Valves** (API key, template, vCPUs, memory) in the tool's settings panel.
4. Save. The tool exposes `create_sandbox`, `exec_command`, `run_code`, and `manage_sandbox`
   as model-callable functions.

The file begins with the Open WebUI frontmatter docstring the loader parses:

```python
"""
title: ChronoVM Code Execution & Tools
author: ChronoVM Contributors
version: 0.1.0
license: Apache-2.0
description: Run code & shell commands in ChronoVM bare-metal AMD Zen 5 Linux 6.12 KVM microVMs...
openapi: https://chronovm.com/openapi.json
mcp: https://chronovm.com/mcp
"""
```

### 2. Native Streamable HTTP MCP server

ChronoVM exposes a native **Streamable HTTP MCP** endpoint that Open WebUI can mount as an
MCP tool server:

- **Endpoint:** <https://chronovm.com/mcp>

Add it under **Admin Panel → Settings → External Tools / MCP** (or per-tool MCP config) and
point Open WebUI at the Streamable HTTP URL above. Authenticate with your ChronoVM API key via
the server's `Authorization: Bearer <key>` header.

### 3. OpenAPI Tool Server

ChronoVM also publishes an OpenAPI schema for its Edge REST API, which Open WebUI can import
as a generic Tool Server:

- **OpenAPI spec:** <https://chronovm.com/openapi.json>

Import the spec in the Open WebUI Tools editor; each `POST /edge/v1/sandboxes/*` operation
becomes a callable tool.

---

## Install as a package

```bash
pip install open-webui-chronovm     # zero deps
```

```python
from open_webui_chronovm import ChronoVMBackend, Tools

# Direct backend usage (no Open WebUI required):
backend = ChronoVMBackend(api_key="...")            # or reads CHRONOVM_API_KEY
sandbox = backend.create_sandbox(template="coding-agent", vcpus=2, memory_mb=1024)
result = backend.exec_command(sandbox.id, "uname -a")
print(result.exit_code, result.stdout)
backend.delete_sandbox(sandbox.id)                   # idempotent (404 is OK)

# Open WebUI Tool usage: instantiate Tools() and call the async methods,
# optionally passing __event_emitter__ for live status streaming.
```

---

## The `Tools` interface

| Method | Purpose |
| --- | --- |
| `create_sandbox(template, vcpus, memory_mb)` | Provision a microVM; returns `{id, status, ...}`. |
| `exec_command(sandbox_id, command, args)` | Run a shell command in an existing VM. |
| `run_code(code, language, sandbox_id)` | Run Python (default) or Bash; auto-creates + cleans a VM when `sandbox_id` is blank. |
| `manage_sandbox(sandbox_id, action)` | `sleep` \| `wake` \| `checkpoint` \| `fork` \| `delete` \| `get`. |

Each method accepts an optional `__event_emitter__` callback (injected by Open WebUI) and emits
`{"type": "status", "data": {"description": ...}}` progress events. A failing emitter never
breaks the tool call.

## Valves (configuration)

| Valve | Default | Description |
| --- | --- | --- |
| `CHRONOVM_API_KEY` | `""` | API key; blank reads the `CHRONOVM_API_KEY` env var. Never persisted. |
| `CHRONOVM_BASE_URL` | `https://chronovm.com` | ChronoVM Edge base URL. |
| `TEMPLATE` | `coding-agent` | Default microVM template. |
| `VCPUS` | `1` | vCPUs (1–32). |
| `MEMORY_MB` | `512` | Memory in MB (≥ 128). |
| `EXEC_TIMEOUT_SECS` | `300` | Per-command timeout. |
| `PYTHON_VERSION` | `3` | Python major version for `run_code`. |

---

## ChronoVM Edge REST mapping

| Operation | Endpoint |
| --- | --- |
| Create | `POST /edge/v1/sandboxes` |
| Fork (from checkpoint) | `POST /edge/v1/sandboxes` with `template=<ckpt_id>` |
| Get | `GET /edge/v1/sandboxes/{id}` |
| List | `GET /edge/v1/sandboxes` |
| Exec | `POST /edge/v1/sandboxes/{id}/exec` |
| Sleep | `POST /edge/v1/sandboxes/{id}/sleep` |
| Wake | `POST /edge/v1/sandboxes/{id}/wake` |
| Checkpoint | `POST /edge/v1/sandboxes/{id}/checkpoint` |
| Delete (idempotent) | `DELETE /edge/v1/sandboxes/{id}` |

Response parsing tolerates the real Edge wire format: the sandbox id may arrive as `id`,
`vm_id`, `sandbox_id`, or nested under `daemon`; command output may arrive as `stdout`,
`daemon.stdout`, `daemon.clean_stdout`, or `daemon.output`; a trailing
`__CMD_DONE__:<code>` marker is stripped from stdout and used to recover the exit code when
the daemon omits an explicit one; checkpoints may report `checkpoint_id` / `ckpt_id` at the top
level or under `daemon`.

---

## Development

```bash
# Type-check (strict) and test — no live API calls, no network.
MYPYPATH=src mypy --strict src tests
PYTHONPATH=src python3 -m unittest discover -s tests -v
```

## License

Apache-2.0. See [`LICENSE`](./pyproject.toml) metadata (`license = { text = "Apache-2.0" }`).