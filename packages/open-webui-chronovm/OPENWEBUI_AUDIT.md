# Open WebUI Upstream Audit

Audit of `open-webui/open-webui` (★162.6k) for the eligibility of an upstream
**Tool & Code Execution** integration backed by ChronoVM microVMs — specifically the
`CODE_EXECUTION_ENGINE` / Tool Valves surface.

> [!IMPORTANT] Verdict
> **Eligible as a community Tool (paste-in), not as an unsolicited core PR.**
> Open WebUI's contributing policy accepts **code PRs only on explicit maintainer request**
> (the sole standing exception is i18n/localization). ChronoVM's integration therefore lands
> best as a **community Tool** — a single self-contained Python file pasted into
> *Workspace → Tools* — which requires no core change, no CLA-gated PR review cycle, and no
> new dependency. A core `CODE_EXECUTION_ENGINE` backend would only be welcome if a maintainer
> explicitly requests it.

---

## 1. Where the contribution guide lives

| Location | Exists? | Notes |
| --- | --- | --- |
| `CONTRIBUTING.md` (repo root) | ❌ 404 | No root-level contributing file. |
| `.github/CONTRIBUTING.md` | ❌ 404 | — |
| `docs.openwebui.com/contributing/` | ✅ 200 | **The canonical guide.** Docusaurus page under the docs site. |
| `README.md` "License" section | ✅ | Points to `LICENSE` + `LICENSE_HISTORY`; links docs, Discord, sponsors. |

The README carries **no contributing pointer**; contributions are directed to the docs site,
Discord, and GitHub Discussions/Issues.

## 2. The code-PR policy (the decisive constraint)

From `docs.openwebui.com/contributing/` ("Submit code"):

- *"We accept code PRs only when we have explicitly requested them, or when the changes are
  limited to i18n/localization."*
- The requirement *"covers bug fixes, features, refactors, dependency changes, UI changes, and
  test-only changes, regardless of patch size, passing checks, or whether the code was written
  by hand or with AI assistance."*
- *"An acknowledged bug or a positive response to an idea is not a request for an implementation."*
- *"PRs opened outside this process are generally closed without review."*
- Requested PRs must follow the PR template, **target `dev`**, complete the **CLA**, and link the
  maintainer's request in a "Maintainer Request" section.

> [!WARNING] Unsolicited core PRs are closed
> Because a ChronoVM `CODE_EXECUTION_ENGINE` backend would be a **feature + dependency change**
> in the core, it falls squarely under the explicit-request rule. Opening it unprompted would
> likely be closed without review. This is why the package ships as a **paste-in community Tool**
> (no PR required) and only *documents* a possible core path.

## 3. What "welcome without a PR" looks like

These channels need **no** maintainer request and are the recommended route for ChronoVM:

| Route | Mechanism | Core change? |
| --- | --- | --- |
| **Community Tool** | Paste `chronovm_openwebui_tool.py` into *Workspace → Tools* | ❌ None |
| **MCP tool server** | Mount `https://chronovm.com/mcp` (Streamable HTTP) | ❌ None |
| **OpenAPI tool server** | Import `https://chronovm.com/openapi.json` | ❌ None |
| Docs / tutorials | Improve the docs repository | ❌ None |
| Discord / Discussions | Propose a `CODE_EXECUTION_ENGINE` backend to maintainers | ❌ None |

The Tool Valves standard is a **first-class, stable extension point** — a pasted tool needs no
core edit, no dependency, and no review, which is exactly the shape Open WebUI prefers for
third-party integrations.

## 4. The `CODE_EXECUTION_ENGINE` surface

Inspected in current `main`:

- **`backend/open_webui/utils/code_interpreter.py`** — a `JupyterCodeExecuter` (aiohttp +
  websockets) with a `ResultModel(BaseModel)` (`stdout` / `stderr` / `result`) and a
  `execute_code_jupyter(...)` entrypoint. This is the **Jupyter** code-execution path.
- **`backend/open_webui/env.py`** — no `CODE_EXECUTION_ENGINE` env var exists in current `main`;
  `ENABLE_TOOLS = ENABLE_PLUGINS and os.getenv('ENABLE_TOOLS', 'True')...` is the relevant flag.
  Code execution is selected via the built-in engine, not an env-switched pluggable registry.

> [!NOTE] Implication for a core PR
> There is **no existing `CODE_EXECUTION_ENGINE` plugin registry** to slot into. A ChronoVM
> backend as a *core* engine would require adding that indirection (a new env var + engine
> dispatch alongside the Jupyter path) — a structural change maintainers would want to own,
> reinforcing the explicit-request rule. As a **Tool**, ChronoVM needs none of that: it uses the
> existing Tool Valves + `__event_emitter__` contract.

## 5. The Tool contract this package conforms to

Verified against `backend/open_webui/utils/plugin.py` and `.../utils/tools.py`:

- **Frontmatter** — `extract_frontmatter()` reads a module docstring that *starts* with `"""`
  and contains `key: value` lines (`title`, `author`, `version`, `license`, `description`,
  `requirements`, and arbitrary keys such as `openapi` / `mcp`). ✅ Our file's docstring matches.
- **`Tools` class** — `load_tool_module_by_id()` `exec`s the content, requires a `Tools` class,
  instantiates it, and calls `require_async_methods(get_functions_from_tool(...))`. Public,
  non-`_`-prefixed callable methods become tools. ✅ Ours are all `async def`.
- **Valves** — the loader does `module.valves = module.Valves(**valves)` when both `valves` and
  `Valves` exist on the module; `Valves.schema()` drives the settings UI. ✅ We expose a nested
  `Valves` (Pydantic `BaseModel` when available, dataclass fallback otherwise) and a `valves`
  instance attribute.
- **`__event_emitter__`** — injected via `extra_params['__event_emitter__']` as an async callback.
  ✅ Each tool method accepts it as an optional kwarg and swallows emitter failures.

## 6. Dependency posture

Open WebUI's runtime ships **Pydantic v2** (used by `ResultModel`, `Valves`, etc.). Our package
uses Pydantic **opportunistically** for `Valves` and never requires it: the dataclass fallback
means the package imports, type-checks (`mypy --strict`), and tests pass with **stdlib only**.
This avoids the "dependency change" clause of the PR policy entirely for the paste-in path.

---

## Summary

| Question | Answer |
| --- | --- |
| Is there a root `CONTRIBUTING.md`? | No — the guide is at `docs.openwebui.com/contributing/`. |
| Are `CODE_EXECUTION_ENGINE` PRs welcome? | Only on **explicit maintainer request**; unsolicited core PRs are closed. i18n is the only standing exception. |
| Is a **community Tool** welcome? | **Yes** — paste-in, no core change, no review, no new dependency. |
| Does a `CODE_EXECUTION_ENGINE` registry exist to plug into? | No — the current engine is Jupyter-only in `code_interpreter.py`. |
| Recommended upstream path | Ship `chronovm_openwebui_tool.py` as a community Tool + the MCP/OpenAPI servers; propose a core engine via Discussions/Discord. |