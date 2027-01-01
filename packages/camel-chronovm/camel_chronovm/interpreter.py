"""CAMEL-AI ``BaseInterpreter`` implementation backed by ChronoVM KVM microVMs.

Drop-in sibling to ``camel.interpreters.E2BInterpreter``:
  - ``run(code, code_type)`` supporting Python, shell/bash/sh, and Node/JavaScript
  - ``supported_code_types()``, ``update_action_space(action_space)``, ``execute_command(command)``
  - Native ``sleep()`` (``$0.00/hr`` Merkle checkpoint) & status-aware ``wake()``
  - Stdlib-only, ``mypy --strict`` typed, zero third-party runtime dependencies
"""

from __future__ import annotations

import base64
import json
import os
import shlex
import urllib.error
import urllib.parse
import urllib.request
from typing import Any, Callable, ClassVar, Dict, List, Optional, Tuple


class InterpreterError(RuntimeError):
    """Raised when code execution or interpreter setup fails."""


TransportFn = Callable[[str, str, Optional[Dict[str, Any]], float], Dict[str, Any]]


class ChronoVMInterpreter:
    """CAMEL-AI ``BaseInterpreter``-compatible sandboxed code interpreter on ChronoVM."""

    _CODE_TYPE_MAPPING: ClassVar[Dict[str, str]] = {
        "python": "python",
        "py3": "python",
        "python3": "python",
        "py": "python",
        "shell": "sh",
        "bash": "sh",
        "sh": "sh",
        "javascript": "js",
        "js": "js",
        "node": "js",
    }

    def __init__(
        self,
        require_confirm: bool = False,
        api_key: Optional[str] = None,
        base_url: Optional[str] = None,
        template: str = "base",
        vcpus: int = 2,
        mem_mib: int = 2048,
        auto_sleep_secs: int = 300,
        transport: Optional[TransportFn] = None,
    ) -> None:
        self.require_confirm = require_confirm
        self._api_key = (api_key or os.environ.get("CHRONOVM_API_KEY") or "").strip()
        self._base_url = (
            base_url or os.environ.get("CHRONOVM_BASE_URL") or "https://chronovm.com"
        ).rstrip("/")
        self._template = template
        self._vcpus = max(1, min(32, int(vcpus)))
        self._mem_mib = max(256, min(16384, int(mem_mib)))
        self._auto_sleep_secs = max(10, min(86400, int(auto_sleep_secs)))
        self._transport: TransportFn = transport or self._http_call
        self._vm_id: Optional[str] = None
        self._action_space: Dict[str, Any] = {}

    @property
    def sandbox_id(self) -> Optional[str]:
        return self._vm_id

    def _http_call(
        self,
        method: str,
        path: str,
        payload: Optional[Dict[str, Any]],
        timeout_s: float,
    ) -> Dict[str, Any]:
        if not self._api_key:
            raise InterpreterError(
                "CHRONOVM_API_KEY is required (free $5 starter credit at "
                "https://chronovm.com/studio?tab=billing&mode=register)"
            )
        url = f"{self._base_url}{path}"
        headers: Dict[str, str] = {
            "Authorization": f"Bearer {self._api_key}",
            "Accept": "application/json",
            "User-Agent": "camel-chronovm/0.1.0",
        }
        data: Optional[bytes] = None
        if payload is not None:
            headers["Content-Type"] = "application/json"
            data = json.dumps(payload).encode("utf-8")
        req = urllib.request.Request(url, data=data, headers=headers, method=method)
        try:
            with urllib.request.urlopen(req, timeout=timeout_s) as resp:
                raw = resp.read().decode("utf-8", errors="replace")
        except urllib.error.HTTPError as exc:
            err_body = exc.read().decode("utf-8", errors="replace")
            raise InterpreterError(
                f"ChronoVM HTTP {exc.code} on {method} {path}: {err_body}"
            ) from exc
        if not raw.strip():
            return {"ok": True}
        parsed = json.loads(raw)
        return parsed if isinstance(parsed, dict) else {"ok": True, "data": parsed}

    def _ensure_sandbox(self) -> str:
        if self._vm_id:
            return self._vm_id
        res = self._transport(
            "POST",
            "/edge/v1/sandboxes",
            {
                "template": self._template,
                "vcpus": self._vcpus,
                "mem_mib": self._mem_mib,
                "auto_sleep_secs": self._auto_sleep_secs,
            },
            60.0,
        )
        vm_id = res.get("vm_id") or res.get("sandbox_id") or res.get("id")
        if not isinstance(vm_id, str) or not vm_id:
            raise InterpreterError(f"ChronoVM create missing vm_id: {res}")
        self._vm_id = vm_id
        return vm_id

    def supported_code_types(self) -> List[str]:
        return list(self._CODE_TYPE_MAPPING.keys())

    def update_action_space(self, action_space: Dict[str, Any]) -> None:
        self._action_space.update(action_space)

    def execute_command(self, command: str, timeout_secs: int = 120) -> Tuple[str, str]:
        vm_id = self._ensure_sandbox()
        bounded = max(1, min(600, int(timeout_secs)))
        res = self._transport(
            "POST",
            f"/edge/v1/sandboxes/{urllib.parse.quote(vm_id, safe='')}/exec",
            {"command": command, "timeout_secs": bounded},
            float(bounded) + 15.0,
        )
        daemon = res.get("daemon")
        d: Dict[str, Any] = daemon if isinstance(daemon, dict) else {}
        stdout = str(d.get("clean_stdout") or res.get("clean_stdout") or d.get("stdout") or res.get("stdout") or "")
        stderr = str(d.get("stderr") or res.get("stderr") or "")
        return stdout, stderr

    def run(self, code: str, code_type: str = "python") -> str:
        norm = code_type.strip().lower()
        kind = self._CODE_TYPE_MAPPING.get(norm)
        if kind is None:
            raise InterpreterError(
                f"Unsupported code_type '{code_type}'. Supported: {self.supported_code_types()}"
            )
        if self.require_confirm:
            raise InterpreterError(
                "require_confirm=True requires interactive confirmation; pass require_confirm=False for autonomous agents."
            )

        b64 = base64.b64encode(code.encode("utf-8")).decode("ascii")
        if kind == "python":
            cmd = f"printf '%s' {shlex.quote(b64)} | base64 -d > /tmp/camel_run.py && python3 /tmp/camel_run.py"
        elif kind == "js":
            cmd = f"printf '%s' {shlex.quote(b64)} | base64 -d > /tmp/camel_run.mjs && node /tmp/camel_run.mjs"
        else:
            cmd = f"printf '%s' {shlex.quote(b64)} | base64 -d > /tmp/camel_run.sh && sh /tmp/camel_run.sh"

        stdout, stderr = self.execute_command(cmd)
        if stderr.strip() and not stdout.strip():
            return stderr
        if stderr.strip():
            return f"{stdout}\n[stderr]\n{stderr}"
        return stdout

    def sleep(self) -> None:
        if not self._vm_id:
            return
        self._transport(
            "POST",
            f"/edge/v1/sandboxes/{urllib.parse.quote(self._vm_id, safe='')}/sleep",
            {},
            30.0,
        )

    def wake(self) -> None:
        if not self._vm_id:
            return
        info = self._transport(
            "GET",
            f"/edge/v1/sandboxes/{urllib.parse.quote(self._vm_id, safe='')}",
            None,
            30.0,
        )
        status = str(info.get("status") or "").lower()
        if status in ("sleeping", "paused", "suspended"):
            self._transport(
                "POST",
                f"/edge/v1/sandboxes/{urllib.parse.quote(self._vm_id, safe='')}/wake",
                {},
                30.0,
            )

    def close(self) -> None:
        vm_id = self._vm_id
        self._vm_id = None
        if vm_id:
            self._transport(
                "DELETE",
                f"/edge/v1/sandboxes/{urllib.parse.quote(vm_id, safe='')}",
                None,
                30.0,
            )

    def __enter__(self) -> "ChronoVMInterpreter":
        return self

    def __exit__(self, _exc_type: Any, _exc: Any, _tb: Any) -> None:
        self.close()
