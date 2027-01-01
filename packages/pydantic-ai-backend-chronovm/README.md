# pydantic-ai-backend-chronovm

`ChronoVMSandbox`: a **zero-extra-dependency**, **strictly typed** (`mypy --strict`) backend
adapter that matches [`vstorm-co/pydantic-ai-backend`](https://github.com/vstorm-co/pydantic-ai-backend)'s
sandbox contract (`CommandRunner`/`BaseSandbox` surface from
[`protocol.py`](https://github.com/vstorm-co/pydantic-ai-backend/blob/main/src/pydantic_ai_backends/protocol.py)
and the `execute`/`read`/`write`/`edit`/`glob_info`/`grep_raw`/`ls_info`/`start`/`stop`
shape its `DockerSandbox` and `KubernetesPodSandbox` expose), plus ChronoVM-native
`checkpoint`/`fork`/`sleep`/`wake`.

Backs issue [vstorm-co/pydantic-ai-backend#201](https://github.com/vstorm-co/pydantic-ai-backend/issues/201)
(ChronoVMSandbox as a bare-metal Linux KVM microVM backend alongside `DaytonaSandbox`),
powering `pydantic-deepagents` and Pydantic AI agent runs.

- **Zero runtime dependencies** — stdlib `urllib`/`json`/`base64` only.
- **Strictly typed** — `from __future__ import annotations`, full annotations on every
  function/method/dataclass, ships a `py.typed` marker, verified with `mypy --strict`.
- **No live calls in tests** — the whole `unittest` suite mocks `urllib.request.urlopen`.
- **Secret-safe** — API key read from `api_key=` or the `CHRONOVM_API_KEY` env var only;
  never written to disk. Per-command `env=` is validated and injected via a
  base64-wrapped `sh -c` script, never interpolated raw into the command string.

## Install

```bash
pip install pydantic-ai-backend-chronovm
```

Set your key once:

```bash
export CHRONOVM_API_KEY=your_key_here
```

## Usage

```python
from pydantic_ai_backend_chronovm import ChronoVMSandbox

with ChronoVMSandbox() as sandbox:  # POST /edge/v1/sandboxes
    result = sandbox.execute("echo hello")
    print(result.output, result.exit_code)

    sandbox.write("/workspace/notes.txt", "hello world")
    edit = sandbox.edit("/workspace/notes.txt", "hello", "hi")
    print(edit.occurrences)  # 1

    files = sandbox.ls_info("/workspace")
    matches = sandbox.grep_raw("hi", path="/workspace")

    # ChronoVM-native: checkpoint -> fork a fresh sandbox from it
    ckpt_id = sandbox.checkpoint()
    forked = sandbox.fork(checkpoint_id=ckpt_id)

    # $0/hr pause/resume between agent turns
    sandbox.sleep()
    sandbox.wake()
```

Every method is `mypy --strict` clean; `ChronoVMSandbox` implements the same lifecycle
shape (`start()`/`stop()`/context manager) as `KubernetesPodSandbox` rather than the
async `CommandRunner.run_command` coroutine, so it drops into synchronous orchestration
code and can be wrapped in an async adapter by callers that need `anyio`-based
concurrency.

### `execute` / `read` / `write` / `edit` / `glob_info` / `grep_raw` / `ls_info`

| Method | Returns | Notes |
| --- | --- | --- |
| `execute(command, *, env=None, timeout_secs=None, work_dir=None)` | `ExecuteResponse` (`output`, `exit_code`, `truncated`) | Wraps the command in `cd <work_dir> && { ...; }`; strips ChronoVM's `__CMD_DONE__:<code>` sentinel from stdout and adopts it as `exit_code` when the API omits one. |
| `read(path)` | `str` | Base64-decodes inside the sandbox, so binary-safe. |
| `write(path, content, *, mode="overwrite"\|"append")` | `WriteResult` (`path`, `error`) | Base64-encodes client-side before sending. |
| `edit(path, old_text, new_text, *, count=-1)` | `EditResult` (`path`, `error`, `occurrences`) | Exact-match replace via a small in-sandbox `python3` script; `count=-1` replaces all occurrences. |
| `glob_info(pattern, *, path=".")` | `list[FileInfo]` | Backed by `find -printf`, parsed into `{name, path, is_dir, size}` dicts matching `pydantic_ai_backends.types.FileInfo`. |
| `grep_raw(pattern, *, path=".", glob=None)` | `list[GrepMatch]` | `{path, line_number, line}`; `grep`'s exit code `1` (no matches) is not treated as an error. |
| `ls_info(path=".")` | `list[FileInfo]` | Single directory level. |

### ChronoVM-native extras

| Method | Returns | Notes |
| --- | --- | --- |
| `checkpoint()` | `str` (checkpoint id) | Snapshots the sandbox; also cached as `sandbox.last_checkpoint_id`. |
| `fork(*, checkpoint_id=None, vcpus=None, memory_mb=None)` | `ChronoVMSandbox` | A **new, already-started** instance, forked from the given (or last) checkpoint id via `POST /edge/v1/sandboxes` with `template=checkpoint_id`. Falls back to this instance's `template` if it has never checkpointed. |
| `sleep()` | `None` | `POST .../sleep`, `$0/hr` while paused. |
| `wake()` | `None` | `POST .../wake`, resumes to `running`. |
| `stop(purge=False)` | `None` | `DELETE .../sandboxes/{id}`; **idempotent** — a `404` is treated as success. |

## Configuration

```python
ChronoVMSandbox(
    api_base="https://chronovm.com",   # ChronoVM Edge REST base URL
    api_key=None,                       # falls back to $CHRONOVM_API_KEY
    template="coding-agent",            # default ChronoVM template
    vcpus=1,                            # 1-32
    memory_mb=512,                       # >= 128
    timeout_secs=60,                     # HTTP request timeout
    work_dir="/workspace",               # default cwd for execute()
)
```

## Contract alignment with `vstorm-co/pydantic-ai-backend`

`ChronoVMSandbox` deliberately mirrors, name for name, the sandbox backend surface used
by `pydantic-ai-backend`'s existing backends (see
[`backends/kubernetes.py`](https://github.com/vstorm-co/pydantic-ai-backend/blob/main/src/pydantic_ai_backends/backends/kubernetes.py),
[`backends/docker/sandbox.py`](https://github.com/vstorm-co/pydantic-ai-backend/blob/main/src/pydantic_ai_backends/backends/docker/sandbox.py),
and [`types.py`](https://github.com/vstorm-co/pydantic-ai-backend/blob/main/src/pydantic_ai_backends/types.py)):

| pydantic-ai-backend | ChronoVMSandbox | Match |
| --- | --- | --- |
| `ExecuteResponse(output, exit_code, truncated)` | same dataclass, same field names/order | exact |
| `EditResult(path, error, occurrences)` | same dataclass | exact |
| `WriteResult(path, error)` | same dataclass | exact |
| `FileInfo` (`name`/`path`/`is_dir`/`size`/`modified_at`, `TypedDict, total=False`) | same `TypedDict` shape | exact |
| `GrepMatch(path, line_number, line)` | same `TypedDict` | exact |
| `start()` / `stop(purge=False)` / `__enter__`/`__exit__` | same lifecycle shape as `KubernetesPodSandbox` | exact |
| `id` / `work_dir` properties | `id`, `work_dir` | exact |
| ChronoVM-native (issue #201's ask, not in upstream yet) | `checkpoint()`, `fork()`, `sleep()`, `wake()` | ChronoVM addition |

`ExecuteResponse`/`EditResult`/`WriteResult`/`FileInfo`/`GrepMatch` are re-implemented
locally (rather than imported from `pydantic-ai-backend`) so this package keeps **zero**
runtime dependencies — the field names and shapes are identical, so a caller can swap
them in without touching call sites.

## Development

```bash
python -m venv .venv && source .venv/bin/activate
pip install -e ".[dev]"

MYPYPATH=src mypy --strict src tests
PYTHONPATH=src python3 -m unittest discover -s tests -v
```

## License

Apache-2.0. See `LICENSE` (or the SPDX header on every source file).