"""ChronoVM bare-metal KVM microVM IsolatedEnv REPL for Recursive Language Models (RLM)."""

from __future__ import annotations

import base64
import copy
from dataclasses import dataclass, field
import importlib
import json
import os
import shlex
import time
from typing import TYPE_CHECKING, Any, Protocol, cast

from chronovm import ChronoVMClient

if TYPE_CHECKING:

    @dataclass
    class REPLResult:
        stdout: str
        stderr: str
        locals: dict[str, Any]
        execution_time: float = 0.0
        rlm_calls: list[Any] = field(default_factory=list)

    class _BaseIsolatedEnv:
        def __init__(self, persistent: bool = False, **kwargs: Any) -> None:
            self.persistent = persistent
            self.kwargs = kwargs
else:
    try:
        _rlm_types = importlib.import_module("rlm.core.types")
        _rlm_base = importlib.import_module("rlm.environments.base_env")
        REPLResult = _rlm_types.REPLResult
        _BaseIsolatedEnv = _rlm_base.IsolatedEnv
    except ImportError:

        @dataclass
        class REPLResult:
            stdout: str
            stderr: str
            locals: dict[str, Any]
            execution_time: float = 0.0
            rlm_calls: list[Any] = field(default_factory=list)

        class _BaseIsolatedEnv:
            def __init__(self, persistent: bool = False, **kwargs: Any) -> None:
                self.persistent = persistent
                self.kwargs = kwargs


class _SandboxHandle(Protocol):
    vm_id: str

    def exec(self, cmd: str, *, timeout_secs: int | None = None) -> Any: ...
    def stop(self) -> dict[str, Any]: ...


class _ClientLike(Protocol):
    def create_sandbox(
        self, *, template: str = "base", vm_id: str | None = None, **extra: Any
    ) -> _SandboxHandle: ...
    def stop_vm(self, vm_id: str) -> dict[str, Any]: ...
    def _post(self, path: str, body: dict[str, Any]) -> dict[str, Any]: ...


_RUNNER_SCRIPT = r'''
import base64, contextlib, io, json, os, pickle, sys, traceback

STATE_PATH = "/tmp/rlm_chronovm_state.pkl"
CTX_PATH = "/tmp/rlm_chronovm_contexts.json"
HIST_PATH = "/tmp/rlm_chronovm_histories.json"

def load_ns():
    ns = {"__builtins__": __builtins__}
    if os.path.exists(STATE_PATH):
        try:
            with open(STATE_PATH, "rb") as f:
                ns.update(pickle.load(f))
        except Exception:
            pass
    if os.path.exists(CTX_PATH):
        with open(CTX_PATH, "r", encoding="utf-8") as f:
            ctxs = json.load(f)
        for k, v in ctxs.items():
            ns[f"context_{k}"] = v
        if "0" in ctxs:
            ns["context"] = ctxs["0"]
    if os.path.exists(HIST_PATH):
        with open(HIST_PATH, "r", encoding="utf-8") as f:
            hists = json.load(f)
        for k, v in hists.items():
            ns[f"history_{k}"] = v
        if "0" in hists:
            ns["history"] = hists["0"]
    return ns

def save_ns(ns):
    keep = {}
    for k, v in ns.items():
        if k.startswith("__"):
            continue
        try:
            pickle.dumps(v)
            keep[k] = v
        except Exception:
            pass
    with open(STATE_PATH, "wb") as f:
        pickle.dump(keep, f)

def main():
    code = base64.b64decode(sys.argv[1]).decode("utf-8")
    ns = load_ns()
    out_buf, err_buf = io.StringIO(), io.StringIO()
    with contextlib.redirect_stdout(out_buf), contextlib.redirect_stderr(err_buf):
        try:
            exec(compile(code, "<rlm-chronovm>", "exec"), ns)
        except Exception:
            traceback.print_exc(file=err_buf)
    save_ns(ns)
    summary = {
        k: repr(v)[:200]
        for k, v in ns.items()
        if not k.startswith("__") and not callable(v)
    }
    print(json.dumps({
        "stdout": out_buf.getvalue(),
        "stderr": err_buf.getvalue(),
        "locals": summary,
    }))

if __name__ == "__main__":
    main()
'''


class ChronoVMREPL(_BaseIsolatedEnv):
    """RLM IsolatedEnv backed by a ChronoVM bare-metal AMD Zen 5 KVM microVM."""

    def __init__(
        self,
        *,
        api_key: str | None = None,
        base_url: str | None = None,
        template: str = "base",
        vcpus: int = 2,
        mem_mib: int = 1024,
        persistent: bool = False,
        context_payload: dict[str, Any] | list[Any] | str | None = None,
        client: _ClientLike | None = None,
        **kwargs: Any,
    ) -> None:
        super().__init__(persistent=persistent, **kwargs)
        self._api_key = api_key or os.environ.get("CHRONOVM_API_KEY", "")
        self._base_url = base_url or os.environ.get("CHRONOVM_URL", "https://chronovm.com")
        self._template = template
        self._vcpus = vcpus
        self._mem_mib = mem_mib
        self._client: _ClientLike | None = client
        self.vm_id: str | None = None
        self._contexts: dict[str, Any] = {}
        self._histories: dict[str, list[dict[str, Any]]] = {}
        self._handler_address: tuple[str, int] | None = None

        self.setup()
        if context_payload is not None:
            self.load_context(context_payload)

    def _get_client(self) -> _ClientLike:
        if self._client is not None:
            return self._client
        if not self._api_key:
            raise RuntimeError(
                "CHRONOVM_API_KEY is required. Mint a free $5 starter key at "
                "https://chronovm.com/studio?tab=billing&mode=register&utm_source=rlm_chronovm "
                "or POST https://chronovm.com/edge/v1/agent/trial for a $0.25 trial key."
            )
        client_cls: Any = ChronoVMClient
        self._client = cast(
            _ClientLike,
            client_cls(base_url=self._base_url, api_key=self._api_key),
        )
        return self._client

    def _vm_exec(self, cmd: str) -> tuple[bool, str, str]:
        if self.vm_id is None:
            raise RuntimeError("ChronoVMREPL is not initialized; call setup() first.")
        data = self._get_client()._post(f"/edge/v1/sandboxes/{self.vm_id}/exec", {"cmd": cmd})
        daemon = data.get("daemon", {})
        ok = bool(data.get("ok", False)) and bool(daemon.get("ok", True))
        stdout = str(daemon.get("clean_stdout") or daemon.get("stdout") or "")
        stderr = str(daemon.get("stderr") or "")
        return ok, stdout, stderr

    def _write_remote_file(self, remote_path: str, content: str) -> None:
        encoded = base64.b64encode(content.encode("utf-8")).decode("ascii")
        q_path = shlex.quote(remote_path)
        q_b64 = shlex.quote(encoded)
        ok, stdout, stderr = self._vm_exec(f"printf %s {q_b64} | base64 -d > {q_path}")
        if not ok:
            raise RuntimeError(f"Failed writing {remote_path}: {stderr or stdout}")

    def setup(self) -> None:
        """Boot a fresh bare-metal KVM microVM and install the persistent REPL runner."""
        if self.vm_id is not None:
            return
        sbx = self._get_client().create_sandbox(
            template=self._template,
            vcpus=self._vcpus,
            mem_mib=self._mem_mib,
        )
        self.vm_id = sbx.vm_id
        self._write_remote_file("/tmp/rlm_chronovm_runner.py", _RUNNER_SCRIPT)

    def update_handler_address(self, address: tuple[str, int]) -> None:
        self._handler_address = address

    def add_context(
        self, context_payload: dict[str, Any] | list[Any] | str, context_index: int | None = None
    ) -> int:
        idx = len(self._contexts) if context_index is None else context_index
        self._contexts[str(idx)] = copy.deepcopy(context_payload)
        self._write_remote_file("/tmp/rlm_chronovm_contexts.json", json.dumps(self._contexts))
        return idx

    def get_context_count(self) -> int:
        return len(self._contexts)

    def add_history(
        self, message_history: list[dict[str, Any]], history_index: int | None = None
    ) -> int:
        idx = len(self._histories) if history_index is None else history_index
        self._histories[str(idx)] = copy.deepcopy(message_history)
        self._write_remote_file("/tmp/rlm_chronovm_histories.json", json.dumps(self._histories))
        return idx

    def get_history_count(self) -> int:
        return len(self._histories)

    def load_context(self, context_payload: dict[str, Any] | list[Any] | str) -> None:
        """Load initial context into the microVM as ``context`` and ``context_0``."""
        self.add_context(context_payload, context_index=0)

    def execute_code(self, code: str) -> REPLResult:
        """Execute Python code inside the isolated KVM microVM with persistent locals."""
        t0 = time.perf_counter()
        b64_code = base64.b64encode(code.encode("utf-8")).decode("ascii")
        ok, stdout, stderr = self._vm_exec(
            f"python3 /tmp/rlm_chronovm_runner.py {shlex.quote(b64_code)}"
        )
        elapsed = time.perf_counter() - t0
        if not ok:
            return REPLResult(
                stdout=stdout,
                stderr=stderr or "ChronoVM exec failed",
                locals={},
                execution_time=elapsed,
                rlm_calls=[],
            )
        line = stdout.strip().splitlines()[-1] if stdout.strip() else "{}"
        parsed = json.loads(line)
        return REPLResult(
            stdout=str(parsed.get("stdout", "")),
            stderr=str(parsed.get("stderr", "")),
            locals=dict(parsed.get("locals", {})),
            execution_time=elapsed,
            rlm_calls=[],
        )

    def cleanup(self) -> None:
        """Destroy the underlying ChronoVM microVM."""
        if self.vm_id is not None:
            vm_id = self.vm_id
            self.vm_id = None
            self._get_client().stop_vm(vm_id)

    def __enter__(self) -> ChronoVMREPL:
        return self

    def __exit__(self, *_args: object) -> None:
        self.cleanup()


__all__ = ["ChronoVMREPL", "REPLResult"]
