"""veRL ``BaseTool`` sandbox executor backed by ChronoVM bare-metal KVM microVMs.

Matches ``verl.experimental.agent_loop.tools.base_tool.BaseTool``
(``get_openai_tool_schema``, ``create``, ``execute``, ``calc_reward``,
``release``) for multi-turn RLVR / GRPO coding-agent rollouts with per-trajectory
isolated Linux 6.12 KVM microVMs and sub-15 ms live Merkle CoW ``checkpoint()``
forking across parallel branches. Zero mandatory runtime dependencies beyond
Python 3.11+ stdlib.
"""

from __future__ import annotations

import asyncio
import base64
import json
import os
import shlex
import urllib.error
import urllib.request
from dataclasses import dataclass
from typing import Any
from uuid import uuid4


@dataclass(frozen=True)
class ToolResponse:
    """Structural match for ``verl.experimental.agent_loop.tools.schemas.ToolResponse``."""

    text: str = ""


class ChronoVMVerlError(RuntimeError):
    """Raised on HTTP or transport errors talking to ChronoVM Edge v1."""

    def __init__(self, status: int, message: str) -> None:
        super().__init__(f"ChronoVM API error ({status}): {message}")
        self.status = status
        self.message = message


class _EdgeHttp:
    """Zero-dependency HTTPS client for ChronoVM Edge v1."""

    def __init__(self, api_key: str | None = None, base_url: str | None = None) -> None:
        resolved = api_key or os.environ.get("CHRONOVM_API_KEY", "")
        if not resolved:
            raise ValueError(
                "CHRONOVM_API_KEY is required. Claim a free $5 hobby API key at "
                "https://chronovm.com/studio?tab=billing&mode=register&utm_source=verl_chronovm"
            )
        self.api_key = resolved
        self.base_url = (base_url or os.environ.get("CHRONOVM_BASE_URL", "https://chronovm.com")).rstrip("/")

    def request(
        self,
        method: str,
        path: str,
        payload: dict[str, Any] | None = None,
        *,
        timeout_s: float = 60.0,
    ) -> dict[str, Any]:
        url = f"{self.base_url}{path}"
        body = json.dumps(payload).encode("utf-8") if payload is not None else None
        headers = {
            "Authorization": f"Bearer {self.api_key}",
            "Content-Type": "application/json",
            "Accept": "application/json",
            "User-Agent": "verl-chronovm/0.1.0",
        }
        req = urllib.request.Request(url, data=body, headers=headers, method=method)
        try:
            with urllib.request.urlopen(req, timeout=timeout_s) as resp:
                raw = resp.read()
        except urllib.error.HTTPError as exc:
            detail = exc.read().decode("utf-8", errors="replace")
            raise ChronoVMVerlError(exc.code, detail) from exc
        except urllib.error.URLError as exc:
            raise ChronoVMVerlError(0, str(exc.reason)) from exc
        if not raw:
            return {}
        parsed = json.loads(raw.decode("utf-8"))
        return parsed if isinstance(parsed, dict) else {"data": parsed}


class ChronoVMSandboxTool:
    """veRL ``BaseTool``-compatible per-trajectory bare-metal KVM sandbox tool."""

    name: str = "chronovm_sandbox"

    def __init__(
        self,
        config: dict[str, Any] | None = None,
        tool_schema: dict[str, Any] | None = None,
        *,
        http: _EdgeHttp | None = None,
    ) -> None:
        self.config: dict[str, Any] = dict(config or {})
        self.tool_schema: dict[str, Any] = tool_schema or self.get_openai_tool_schema()
        self._http = http or _EdgeHttp(
            api_key=self.config.get("api_key"),
            base_url=self.config.get("base_url"),
        )
        self._image = str(self.config.get("image") or "ubuntu-24.04")
        self._vcpus = max(1, min(32, int(self.config.get("vcpus") or 2)))
        self._mem_mib = max(256, min(65536, int(self.config.get("mem_mib") or 2048)))
        self._timeout_s = max(1, int(self.config.get("timeout_s") or 30))
        self._instances: dict[str, str] = {}
        self._last_exit_codes: dict[str, int] = {}

    def get_openai_tool_schema(self) -> dict[str, Any]:
        return {
            "type": "function",
            "function": {
                "name": self.name,
                "description": (
                    "Execute Python or Bash code inside an isolated ChronoVM bare-metal "
                    "Linux 6.12 KVM microVM sandbox for this RL rollout trajectory."
                ),
                "parameters": {
                    "type": "object",
                    "properties": {
                        "code": {"type": "string", "description": "Python or shell code to run"},
                        "language": {
                            "type": "string",
                            "enum": ["python", "bash"],
                            "default": "python",
                        },
                    },
                    "required": ["code"],
                },
            },
        }

    async def create(
        self,
        instance_id: str | None = None,
        *,
        template: str | None = None,
        **kwargs: Any,
    ) -> tuple[str, ToolResponse]:
        """Provision a per-trajectory KVM microVM (optionally CoW-forked from ``template``)."""
        _ = kwargs
        iid = instance_id or str(uuid4())
        payload: dict[str, Any] = {"vcpus": self._vcpus, "mem_mib": self._mem_mib}
        tpl = template or self.config.get("template")
        if isinstance(tpl, str) and tpl:
            payload["template"] = tpl
        else:
            payload["image"] = self._image
        resp = await asyncio.to_thread(self._http.request, "POST", "/edge/v1/sandboxes", payload)
        vm_id = resp.get("vm_id") or resp.get("sandbox_id") or resp.get("id")
        if not isinstance(vm_id, str) or not vm_id:
            raise ChronoVMVerlError(500, f"Missing vm_id in create response: {resp}")
        self._instances[iid] = vm_id
        return iid, ToolResponse(text=f"Provisioned ChronoVM microVM {vm_id}")

    async def execute(
        self,
        instance_id: str,
        parameters: dict[str, Any],
        **kwargs: Any,
    ) -> tuple[ToolResponse, float, dict[str, Any]]:
        """Execute code inside the trajectory's KVM microVM."""
        _ = kwargs
        vm_id = self._instances.get(instance_id)
        if not vm_id:
            _, _ = await self.create(instance_id=instance_id)
            vm_id = self._instances[instance_id]
        code = str(parameters.get("code") or "")
        lang = str(parameters.get("language") or "python").lower().strip()
        b64 = base64.b64encode(code.encode("utf-8")).decode("ascii")
        if lang in ("bash", "sh", "shell"):
            runner = f"printf '%s' {shlex.quote(b64)} | base64 -d | sh"
        else:
            runner = f"printf '%s' {shlex.quote(b64)} | base64 -d | python3 -"
        cmd = f"timeout -s KILL {self._timeout_s} sh -lc {shlex.quote(runner)}"
        resp = await asyncio.to_thread(
            self._http.request,
            "POST",
            f"/edge/v1/sandboxes/{vm_id}/exec",
            {"command": cmd},
            timeout_s=float(self._timeout_s) + 15.0,
        )
        daemon = resp.get("daemon")
        dd = daemon if isinstance(daemon, dict) else {}
        stdout_s = dd.get("clean_stdout")
        if not isinstance(stdout_s, str):
            stdout_s = str(resp.get("stdout") or "")
        stderr_s = dd.get("stderr")
        if not isinstance(stderr_s, str):
            stderr_s = str(resp.get("stderr") or "")
        code_raw = dd.get("exit_code", resp.get("exit_code", 0))
        rc = int(code_raw) if isinstance(code_raw, (int, float, str)) else 0
        self._last_exit_codes[instance_id] = rc
        combined = (stdout_s + (f"\n{stderr_s}" if stderr_s else "")).strip()
        return ToolResponse(text=combined), 0.0, {"exit_code": rc, "vm_id": vm_id}

    async def checkpoint(self, instance_id: str, name: str | None = None) -> str:
        """Capture a live Merkle CoW checkpoint for branching K parallel GRPO rollouts."""
        vm_id = self._instances.get(instance_id)
        if not vm_id:
            raise KeyError(f"Unknown veRL instance_id: {instance_id}")
        ckpt_name = (name or f"verl-{vm_id}")[:64]
        resp = await asyncio.to_thread(
            self._http.request,
            "POST",
            f"/edge/v1/sandboxes/{vm_id}/checkpoint",
            {"name": ckpt_name},
        )
        daemon = resp.get("daemon")
        dd = daemon if isinstance(daemon, dict) else {}
        for cand in (
            resp.get("checkpoint_id"),
            resp.get("ckpt_id"),
            dd.get("checkpoint_id"),
            dd.get("ckpt_id"),
            dd.get("ckpt"),
            resp.get("name"),
            ckpt_name,
        ):
            if isinstance(cand, str) and cand:
                return cand
        return ckpt_name

    async def calc_reward(self, instance_id: str, **kwargs: Any) -> float:
        """Return 1.0 when the final verification execution exited with 0, else 0.0."""
        _ = kwargs
        return 1.0 if self._last_exit_codes.get(instance_id) == 0 else 0.0

    async def release(self, instance_id: str, **kwargs: Any) -> None:
        """Terminate and destroy the trajectory's KVM microVM (idempotent)."""
        _ = kwargs
        vm_id = self._instances.pop(instance_id, None)
        self._last_exit_codes.pop(instance_id, None)
        if not vm_id:
            return
        try:
            await asyncio.to_thread(self._http.request, "DELETE", f"/edge/v1/sandboxes/{vm_id}", None, timeout_s=15.0)
        except ChronoVMVerlError as exc:
            if exc.status != 404:
                raise


__all__ = [
    "ChronoVMSandboxTool",
    "ChronoVMVerlError",
    "ToolResponse",
]
