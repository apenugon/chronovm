"""DSPy ``CodeInterpreter`` adapter for ChronoVM (zero-dependency, stdlib-only).

Implements ``dspy.primitives.code_interpreter.CodeInterpreter`` backed by
bare-metal AMD Zen 5 Linux 6.12 KVM microVMs, enabling stateful Python code
execution with persistent variables across multiple ``execute()`` calls.

Imports ``dspy`` lazily so ``chronovm`` retains zero runtime dependencies when
DSPy is not installed. Falls back to lightweight compatible classes.

Usage::

    from chronovm.adapters.dspy_interpreter import ChronoVMDSPyInterpreter
    import dspy

    dspy.configure(
        interpreter_factory=lambda: ChronoVMDSPyInterpreter(
            base_url="https://chronovm.com",
            api_key="cvm_...",
            vcpus=4,
            memory_mb=4096,
        )
    )

    # DSPy modules now use ChronoVM microVMs for code execution
    # Variables persist across execute() calls within one session

The adapter implements:

- **ChronoVMDSPyInterpreter**: sync DSPy CodeInterpreter protocol
  - ``tools`` property: registered callable tools (default empty)
  - ``start()``: idempotent; creates microVM + state file
  - ``execute(code, variables)``: stateful code execution with SUBMIT support
  - ``shutdown()``: idempotent; deletes sandbox (404-safe)
  - ``__enter__``/``__exit__``: context manager
  - ``checkpoint(ckpt_id)``: create CoW snapshot for parallel rollouts
  - ``fork(ckpt_id)``: branch to new interpreter from checkpoint

All HTTP calls use the ChronoVM Edge REST API verbatim:
- Create: POST /edge/v1/sandboxes {"vcpus": 4, "memory_mb": 2048, "template": "base"}
- Exec: POST /edge/v1/sandboxes/{vm_id}/exec {"cmd": "python3 -c '...'"}
- Checkpoint: POST /edge/v1/sandboxes/{vm_id}/checkpoint {"ckpt_id": "..."}
- Fork: POST /edge/v1/sandboxes {"template": ckpt_id}
- Delete: DELETE /edge/v1/sandboxes/{vm_id}
"""

from __future__ import annotations

import base64
import json
import os
import shlex
import uuid
from collections.abc import Callable
from types import TracebackType
from typing import Any

from chronovm.client import ChronoVMClient, ChronoVMHTTPError

__all__: list[str] = [
    "ChronoVMDSPyInterpreter",
    "FinalOutput",
    "CodeExecutionError",
    "CodeInterpreterError",
]


# ---------------------------------------------------------------------------
# DSPy-compatible base classes (fallback when DSPy is not installed)
# ---------------------------------------------------------------------------


class CodeInterpreterError(Exception):
    """Fallback for ``dspy.primitives.code_interpreter.CodeInterpreterError``."""

    pass


class CodeExecutionError(CodeInterpreterError):
    """Fallback for ``dspy.primitives.code_interpreter.CodeExecutionError``."""

    pass


class FinalOutput:
    """Fallback for ``dspy.primitives.code_interpreter.FinalOutput``."""

    def __init__(self, output: Any) -> None:
        self.output = output

    def __repr__(self) -> str:
        return f"FinalOutput({self.output!r})"

    def __eq__(self, other: object) -> bool:
        if not isinstance(other, FinalOutput):
            return NotImplemented
        return bool(self.output == other.output)


# Try to import real DSPy classes (lazy, zero deps when absent)
try:
    from dspy.primitives.code_interpreter import (  # type: ignore[import-not-found,no-redef]
        CodeExecutionError,
        CodeInterpreterError,
        FinalOutput,
    )
except (ImportError, ModuleNotFoundError, AttributeError):
    pass


# ---------------------------------------------------------------------------
# Guest runner script (base64-encoded, self-contained)
# ---------------------------------------------------------------------------

_STATE_PATH = "/tmp/cvm_dspy_state.pkl"

_RUNNER_SRC = (
    "import base64,io,json,os,pickle,sys,traceback\n"
    "spec=json.loads(base64.b64decode(sys.argv[1]).decode('utf-8'))\n"
    "code=spec['code']\n"
    "variables=spec.get('variables') or {}\n"
    f"state_path={repr(_STATE_PATH)}\n"
    # Load persisted state
    "globals_dict={}\n"
    "if os.path.exists(state_path):\n"
    "    try:\n"
    "        with open(state_path,'rb') as f:\n"
    "            globals_dict=pickle.load(f)\n"
    "    except Exception:\n"
    "        globals_dict={}\n"
    # Merge caller-provided variables
    "globals_dict.update(variables)\n"
    # Define SUBMIT sentinel
    "class _SubmitSignal(BaseException):\n"
    "    def __init__(self,value,*args,**kwargs):\n"
    "        self.value=value\n"
    "        self.args=args\n"
    "        self.kwargs=kwargs\n"
    "def SUBMIT(*args,**kwargs):\n"
    "    if len(args)==1 and not kwargs:\n"
    "        raise _SubmitSignal(args[0])\n"
    "    if not args and kwargs:\n"
    "        raise _SubmitSignal(dict(kwargs))\n"
    "    raise _SubmitSignal({'args':list(args),'kwargs':dict(kwargs)})\n"
    "globals_dict['SUBMIT']=SUBMIT\n"
    "globals_dict['_SubmitSignal']=_SubmitSignal\n"
    # Capture stdout
    "stdout_buf=io.StringIO()\n"
    "old_stdout=sys.stdout\n"
    "sys.stdout=stdout_buf\n"
    "kind='ok'\n"
    "value=None\n"
    "msg=None\n"
    "try:\n"
    "    compiled=compile(code,'<dspy>','exec')\n"
    "    exec(compiled,globals_dict)\n"
    "except SyntaxError as e:\n"
    "    kind='syntax_error'\n"
    "    msg=str(e)\n"
    "except _SubmitSignal as sig:\n"
    "    kind='submit'\n"
    "    value=sig.value\n"
    "except Exception as e:\n"
    "    kind='runtime_error'\n"
    "    msg=traceback.format_exc()\n"
    "finally:\n"
    "    sys.stdout=old_stdout\n"
    "    stdout_str=stdout_buf.getvalue()\n"
    # Persist only picklable user state (exclude SUBMIT, _SubmitSignal, __builtins__)
    "if kind!='submit':\n"
    "    persist={}\n"
    "    for k,v in list(globals_dict.items()):\n"
    "        if k in ('SUBMIT','_SubmitSignal','__builtins__'): continue\n"
    "        try:\n"
    "            pickle.dumps(v)\n"
    "            persist[k]=v\n"
    "        except Exception:\n"
    "            pass\n"
    "    try:\n"
    "        with open(state_path,'wb') as f:\n"
    "            pickle.dump(persist,f)\n"
    "    except Exception:\n"
    "        pass\n"
    # Emit marker to original stdout
    "result={'kind':kind,'stdout':stdout_str}\n"
    "if kind=='submit':\n"
    "    result['value']=value\n"
    "if msg is not None:\n"
    "    result['msg']=msg\n"
    "result_b64=base64.b64encode(json.dumps(result).encode('utf-8')).decode('ascii')\n"
    "sys.stdout.write(f'__CVM_DSPY__{result_b64}__END__')\n"
)


def _make_runner_cmd(code: str, variables: dict[str, Any] | None) -> str:
    """Build shell command to execute code in the microVM.

    Args:
        code: Python code to execute.
        variables: Optional variables to inject into guest namespace.

    Returns:
        Shell command string.
    """
    spec = {"code": code, "variables": variables or {}}
    spec_b64 = base64.b64encode(json.dumps(spec).encode("utf-8")).decode("ascii")
    return f"python3 -c {shlex.quote(_RUNNER_SRC)} {shlex.quote(spec_b64)}"


def _extract_guest_result(resp: dict[str, Any]) -> dict[str, Any]:
    """Extract structured result from ChronoVM exec daemon response.

    Args:
        resp: Response dict from POST /edge/v1/sandboxes/{vm_id}/exec.

    Returns:
        Parsed result dict with 'kind' and payload fields.

    Raises:
        CodeInterpreterError: If marker not found in output.
    """
    daemon = resp.get("daemon", {})
    if not isinstance(daemon, dict):
        daemon = resp

    stdout = str(daemon.get("clean_stdout", daemon.get("stdout", "")))
    stderr = str(daemon.get("stderr", ""))

    # Look for __CVM_DSPY__...__END__ marker
    start = stdout.find("__CVM_DSPY__")
    end = stdout.find("__END__", start)
    if start == -1 or end == -1:
        raise CodeInterpreterError(
            f"Guest runner did not emit result marker. stdout={stdout!r}, stderr={stderr!r}"
        )

    b64_payload = stdout[start + len("__CVM_DSPY__") : end]
    try:
        result_json = base64.b64decode(b64_payload).decode("utf-8")
        result: dict[str, Any] = json.loads(result_json)
    except Exception as exc:
        raise CodeInterpreterError(f"Failed to parse guest result: {exc}") from exc

    return result


# ---------------------------------------------------------------------------
# Main DSPy CodeInterpreter adapter
# ---------------------------------------------------------------------------


class ChronoVMDSPyInterpreter:
    """DSPy ``CodeInterpreter`` implementation backed by ChronoVM microVMs.

    Executes Python code inside bare-metal Linux 6.12 KVM microVMs with
    persistent state (variables defined in one ``execute()`` survive to the
    next call). Supports ``SUBMIT()`` for final output, checkpoint/fork for
    parallel DSPy optimizer rollouts, and idempotent lifecycle management.

    Attributes:
        _base_url: ChronoVM Edge API base URL.
        _api_key: API key for authentication.
        _vcpus: Virtual CPU count.
        _memory_mb: Memory allocation in MB.
        _template: VM template name (default "base").
        _oci_image: Optional OCI image.
        _snapshot_id: Optional snapshot ID.
        _region: Deployment region (default "us-east-1").
        _timeout: Command timeout in seconds (default 30.0).
        _vm_id: Current VM ID (None if not started).
        _shut_down: True if shutdown() was called.
        _tools: Registered callable tools.
    """

    def __init__(
        self,
        base_url: str = "https://chronovm.com",
        api_key: str = "",
        vcpus: int = 4,
        memory_mb: int = 4096,
        region: str = "us-east-1",
        template: str = "base",
        oci_image: str | None = None,
        snapshot_id: str | None = None,
        timeout: float = 30.0,
        tools: dict[str, Callable[..., Any]] | None = None,
    ) -> None:
        """Initialize ChronoVM DSPy interpreter configuration.

        Args:
            base_url: ChronoVM Edge API base URL.
            api_key: API key (empty string if not using auth).
            vcpus: Virtual CPU count (default 4).
            memory_mb: Memory allocation in MB (default 4096).
            region: Deployment region (default "us-east-1").
            template: VM template name (default "base").
            oci_image: Optional OCI image (overrides template).
            snapshot_id: Optional snapshot ID (overrides template).
            timeout: Command timeout in seconds (default 30.0).
            tools: Optional dict of callable tools for DSPy.
        """
        self._base_url = os.environ.get("CHRONOVM_URL", base_url).rstrip("/")
        self._api_key = api_key or os.environ.get("CHRONOVM_API_KEY", "")
        self._vcpus = vcpus
        self._memory_mb = memory_mb
        self._region = region
        self._template = template
        self._oci_image = oci_image
        self._snapshot_id = snapshot_id
        self._timeout = timeout
        self._client = ChronoVMClient(
            base_url=self._base_url,
            api_key=self._api_key,
            timeout=int(max(1, round(timeout))),
        )
        self._vm_id: str | None = None
        self._shut_down = False
        self._tools = tools or {}

    @property
    def tools(self) -> dict[str, Callable[..., Any]]:
        """Return the registered callable tools."""
        return self._tools

    def _post(self, path: str, body: dict[str, Any], timeout: float | None = None) -> dict[str, Any]:
        """Make synchronous POST request via ChronoVMClient (inherits zero-config TLS)."""
        _ = timeout
        return self._client._post(path, body)

    def _delete(self, path: str, timeout: float | None = None) -> None:
        """Make idempotent DELETE request (treats 404 as already deleted)."""
        _ = timeout
        try:
            self._client._delete(path)
        except ChronoVMHTTPError as exc:
            if exc.status != 404:
                raise

    def _require_vm_id(self) -> str:
        """Return current VM ID or raise if not initialized.

        Returns:
            VM ID string.

        Raises:
            CodeInterpreterError: If not started or shut down.
        """
        if self._shut_down:
            raise CodeInterpreterError("Interpreter has been shut down")
        if self._vm_id is None:
            raise CodeInterpreterError("Interpreter has not been started yet")
        return self._vm_id

    def start(self) -> None:
        """Start the ChronoVM microVM (idempotent).

        Creates a new sandbox via POST /edge/v1/sandboxes and initializes
        the persistent state file. If already started, this is a no-op.

        Raises:
            CodeInterpreterError: If sandbox creation fails.
        """
        if self._shut_down:
            raise CodeInterpreterError("Interpreter has been shut down")
        if self._vm_id is not None:
            return  # Already started, idempotent

        payload: dict[str, Any] = {
            "region": self._region,
            "vcpus": self._vcpus,
            "memory_mb": self._memory_mb,
        }
        if self._snapshot_id:
            payload["template"] = self._snapshot_id
        elif self._oci_image:
            payload["oci_image"] = self._oci_image
        else:
            payload["template"] = self._template

        resp = self._post("/edge/v1/sandboxes", payload)
        vm_id = str(resp.get("vm_id", ""))
        if not vm_id:
            raise CodeInterpreterError(f"ChronoVM create returned no vm_id: {resp!r}")

        self._vm_id = vm_id
        self._shut_down = False

    def execute(self, code: str, variables: dict[str, Any] | None = None) -> Any:
        """Execute Python code in the microVM (stateful, lazy start).

        Lazily calls ``start()`` if not already started. Injects ``variables``
        into the guest namespace, executes ``code``, and returns the result.
        State persists across calls: variables defined in one ``execute()``
        survive to subsequent calls.

        If code calls ``SUBMIT(value)``, returns ``FinalOutput(value)``.

        Args:
            code: Python code to execute.
            variables: Optional dict of variables to inject into guest namespace.

        Returns:
            - ``FinalOutput(value)`` if code calls ``SUBMIT(value)``
            - Captured stdout (string) if code executes successfully and prints
            - ``None`` if code executes successfully without output

        Raises:
            CodeInterpreterError: If interpreter is shut down or not started.
            SyntaxError: If code has syntax error.
            CodeExecutionError: If code raises an exception at runtime.
        """
        if not self._shut_down and self._vm_id is None:
            self.start()

        vm_id = self._require_vm_id()

        cmd = _make_runner_cmd(code, variables)
        resp = self._post(
            f"/edge/v1/sandboxes/{vm_id}/exec",
            {"cmd": cmd},
            timeout=self._timeout + 5.0,
        )

        result = _extract_guest_result(resp)
        kind = result["kind"]

        if kind == "submit":
            value = result.get("value")
            return FinalOutput(value)
        elif kind == "ok":
            stdout = result.get("stdout", "")
            return stdout if stdout else None
        elif kind == "syntax_error":
            msg = result.get("msg", "Unknown syntax error")
            raise SyntaxError(msg)
        elif kind == "runtime_error":
            msg = result.get("msg", "Unknown runtime error")
            raise CodeExecutionError(msg)
        else:
            raise CodeInterpreterError(f"Unexpected guest result kind: {kind}")

    def shutdown(self) -> None:
        """Shutdown the interpreter and delete the sandbox (idempotent).

        Deletes the sandbox via DELETE /edge/v1/sandboxes/{vm_id} (treats
        404 as already deleted). Safe to call multiple times.

        After shutdown, ``execute()`` raises ``CodeInterpreterError``.
        """
        if self._shut_down:
            return  # Already shut down, idempotent

        if self._vm_id is not None:
            self._delete(f"/edge/v1/sandboxes/{self._vm_id}")

        self._vm_id = None
        self._shut_down = True

    def checkpoint(self, ckpt_id: str | None = None) -> str:
        """Create Merkle CoW checkpoint for parallel DSPy rollouts.

        If ``ckpt_id`` is None, generates an auto-incrementing ID.

        Args:
            ckpt_id: Optional checkpoint ID (auto-generated if None).

        Returns:
            Checkpoint ID string.

        Raises:
            CodeInterpreterError: If interpreter not started or checkpoint fails.
        """
        vm_id = self._require_vm_id()

        if ckpt_id is None:
            ckpt_id = f"dspy-{uuid.uuid4().hex[:12]}"

        resp = self._post(
            f"/edge/v1/sandboxes/{vm_id}/checkpoint",
            {"ckpt_id": ckpt_id},
            timeout=self._timeout,
        )

        if not resp.get("ok"):
            raise CodeInterpreterError(f"ChronoVM checkpoint failed: {resp!r}")

        return ckpt_id

    def fork(self, ckpt_id: str | None = None) -> "ChronoVMDSPyInterpreter":
        """Fork a new interpreter from checkpoint for parallel rollouts.

        If ``ckpt_id`` is None, creates a checkpoint first.

        Args:
            ckpt_id: Optional checkpoint ID (auto-generated if None).

        Returns:
            New ``ChronoVMDSPyInterpreter`` for the forked sandbox.

        Raises:
            CodeInterpreterError: If interpreter not started or fork fails.
        """
        vm_id = self._require_vm_id()

        if ckpt_id is None:
            ckpt_id = self.checkpoint()

        resp = self._post(
            "/edge/v1/sandboxes",
            {"template": ckpt_id, "region": self._region},
            timeout=self._timeout,
        )

        child_vm_id = str(resp.get("vm_id", ""))
        if not child_vm_id:
            raise CodeInterpreterError(f"ChronoVM fork returned no vm_id: {resp!r}")

        child = ChronoVMDSPyInterpreter(
            base_url=self._base_url,
            api_key=self._api_key,
            vcpus=self._vcpus,
            memory_mb=self._memory_mb,
            region=self._region,
            template=self._template,
            oci_image=self._oci_image,
            snapshot_id=self._snapshot_id,
            timeout=self._timeout,
            tools=self._tools.copy(),
        )
        child._vm_id = child_vm_id
        return child

    def __enter__(self) -> "ChronoVMDSPyInterpreter":
        """Context manager entry (calls start).

        Returns:
            Self.
        """
        self.start()
        return self

    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc_val: BaseException | None,
        exc_tb: TracebackType | None,
    ) -> None:
        """Context manager exit (calls shutdown).

        Args:
            exc_type: Exception type (if any).
            exc_val: Exception value (if any).
            exc_tb: Traceback (if any).
        """
        self.shutdown()