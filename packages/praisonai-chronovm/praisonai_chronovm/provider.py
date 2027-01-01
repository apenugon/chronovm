"""PraisonAI ``ComputeProviderProtocol`` implementation backed by ChronoVM.

Implements the exact async lifecycle protocol defined in
``praisonaiagents.managed.protocols.ComputeProviderProtocol`` (``provider_name``,
``is_available``, ``provision``, ``execute``, ``get_status``, ``shutdown``) plus
ChronoVM's live Merkle CoW ``capture`` / ``has_capture`` snapshots and
``$0/hr`` ``sleep`` / status-aware ``wake``.
"""

from __future__ import annotations

import asyncio
import json
import os
import time
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass, field
from enum import Enum
from typing import Any, Callable, Dict, Optional


class InstanceStatus(str, Enum):
    PROVISIONING = "provisioning"
    RUNNING = "running"
    IDLE = "idle"
    STOPPING = "stopping"
    STOPPED = "stopped"
    ERROR = "error"


@dataclass
class ComputeConfig:
    image: str = "base"
    cpu: int = 2
    memory_mb: int = 2048
    gpu: Optional[str] = None
    packages: Optional[Dict[str, Any]] = None
    env: Optional[Dict[str, str]] = None
    auto_shutdown: bool = True
    idle_timeout_s: int = 300
    networking: Dict[str, Any] = field(default_factory=lambda: {"type": "unrestricted"})


@dataclass
class InstanceInfo:
    instance_id: str = ""
    status: InstanceStatus = InstanceStatus.PROVISIONING
    endpoint: str = ""
    provider: str = "chronovm"
    region: str = "us-east-1"
    created_at: float = 0.0
    metadata: Dict[str, Any] = field(default_factory=dict)


TransportFn = Callable[[str, str, Optional[Dict[str, Any]], float], Dict[str, Any]]


def _status_from_raw(raw: str) -> InstanceStatus:
    low = raw.strip().lower()
    if low == "running":
        return InstanceStatus.RUNNING
    if low in ("sleeping", "paused", "suspended", "idle"):
        return InstanceStatus.IDLE
    if low in ("stopping",):
        return InstanceStatus.STOPPING
    if low in ("stopped", "destroyed", "deleted"):
        return InstanceStatus.STOPPED
    if low in ("error", "failed"):
        return InstanceStatus.ERROR
    return InstanceStatus.RUNNING


class ChronoVMComputeProvider:
    """Async PraisonAI ``ComputeProviderProtocol`` backend on bare-metal KVM microVMs."""

    def __init__(
        self,
        api_key: Optional[str] = None,
        base_url: Optional[str] = None,
        default_template: str = "base",
        transport: Optional[TransportFn] = None,
    ) -> None:
        self._api_key = (api_key or os.environ.get("CHRONOVM_API_KEY") or "").strip()
        self._base_url = (
            base_url or os.environ.get("CHRONOVM_BASE_URL") or "https://chronovm.com"
        ).rstrip("/")
        self._default_template = default_template
        self._transport: TransportFn = transport or self._http_call
        self._captures: Dict[str, str] = {}

    @property
    def provider_name(self) -> str:
        return "chronovm"

    @property
    def is_available(self) -> bool:
        return bool(self._api_key)

    def _http_call(
        self,
        method: str,
        path: str,
        payload: Optional[Dict[str, Any]],
        timeout_s: float,
    ) -> Dict[str, Any]:
        if not self._api_key:
            raise RuntimeError(
                "CHRONOVM_API_KEY is required (free $5 starter credit at "
                "https://chronovm.com/studio?tab=billing&mode=register)"
            )
        url = f"{self._base_url}{path}"
        headers: Dict[str, str] = {
            "Authorization": f"Bearer {self._api_key}",
            "Accept": "application/json",
            "User-Agent": "praisonai-chronovm/0.1.0",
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
            raise RuntimeError(
                f"ChronoVM HTTP {exc.code} on {method} {path}: {err_body}"
            ) from exc
        if not raw.strip():
            return {"ok": True}
        parsed = json.loads(raw)
        if not isinstance(parsed, dict):
            return {"ok": True, "data": parsed}
        return parsed

    async def _call(
        self,
        method: str,
        path: str,
        payload: Optional[Dict[str, Any]] = None,
        timeout_s: float = 60.0,
    ) -> Dict[str, Any]:
        return await asyncio.to_thread(self._transport, method, path, payload, timeout_s)

    def has_capture(self, ref: str) -> bool:
        return ref in self._captures

    async def capture(self, instance_id: str, ref: str) -> Optional[str]:
        """Take a live Merkle CoW checkpoint for fast subsequent forks."""
        safe_name = "".join(ch if ch.isalnum() or ch in "._-" else "-" for ch in ref)[:60]
        res = await self._call(
            "POST",
            f"/edge/v1/sandboxes/{urllib.parse.quote(instance_id, safe='')}/checkpoint",
            {"name": safe_name or "praisonai-ckpt"},
        )
        daemon = res.get("daemon")
        daemon_dict: Dict[str, Any] = daemon if isinstance(daemon, dict) else {}
        ckpt_id = (
            res.get("checkpoint_id")
            or res.get("ckpt_id")
            or daemon_dict.get("checkpoint_id")
            or daemon_dict.get("ckpt_id")
            or daemon_dict.get("ckpt")
        )
        if isinstance(ckpt_id, str) and ckpt_id:
            self._captures[ref] = ckpt_id
            return ckpt_id
        return None

    async def provision(self, config: ComputeConfig) -> InstanceInfo:
        """Provision a bare-metal Linux 6.12 KVM microVM sandbox."""
        template = self._captures.get(config.image)
        payload: Dict[str, Any] = {
            "template": template or self._default_template,
            "vcpus": max(1, min(32, int(config.cpu))),
            "mem_mib": max(256, min(16384, int(config.memory_mb))),
        }
        if not template and config.image and config.image not in ("base", "python:3.12-slim"):
            payload["image"] = config.image
        if config.auto_shutdown and config.idle_timeout_s > 0:
            payload["auto_sleep_secs"] = max(10, min(86400, int(config.idle_timeout_s)))
        if config.env:
            payload["env"] = dict(config.env)

        res = await self._call("POST", "/edge/v1/sandboxes", payload)
        vm_id = res.get("vm_id") or res.get("sandbox_id") or res.get("id")
        if not isinstance(vm_id, str) or not vm_id:
            raise RuntimeError(f"ChronoVM provision missing vm_id: {res}")

        return InstanceInfo(
            instance_id=vm_id,
            status=InstanceStatus.RUNNING,
            endpoint=f"{self._base_url}/edge/v1/sandboxes/{vm_id}",
            provider="chronovm",
            region="us-east-1",
            created_at=time.time(),
            metadata={"template": payload["template"], "vcpus": payload["vcpus"], "mem_mib": payload["mem_mib"]},
        )

    async def execute(
        self,
        instance_id: str,
        command: str,
        timeout: int = 300,
    ) -> Dict[str, Any]:
        """Run a shell command inside the microVM and return stdout/stderr/exit_code."""
        bounded = max(1, min(600, int(timeout)))
        res = await self._call(
            "POST",
            f"/edge/v1/sandboxes/{urllib.parse.quote(instance_id, safe='')}/exec",
            {"command": command, "timeout_secs": bounded},
            timeout_s=float(bounded) + 15.0,
        )
        daemon = res.get("daemon")
        d: Dict[str, Any] = daemon if isinstance(daemon, dict) else {}
        stdout = str(d.get("clean_stdout") or res.get("clean_stdout") or d.get("stdout") or res.get("stdout") or "")
        stderr = str(d.get("stderr") or res.get("stderr") or "")
        raw_exit = d.get("exit_code", res.get("exit_code", 0))
        exit_code = int(raw_exit) if isinstance(raw_exit, (int, float)) else 0
        return {"stdout": stdout, "stderr": stderr, "exit_code": exit_code}

    async def get_status(self, instance_id: str) -> InstanceInfo:
        """Read current lifecycle status for ``instance_id``."""
        res = await self._call(
            "GET",
            f"/edge/v1/sandboxes/{urllib.parse.quote(instance_id, safe='')}",
        )
        raw_status = str(res.get("status") or "running")
        return InstanceInfo(
            instance_id=instance_id,
            status=_status_from_raw(raw_status),
            endpoint=f"{self._base_url}/edge/v1/sandboxes/{instance_id}",
            provider="chronovm",
            region="us-east-1",
            metadata={"raw_status": raw_status},
        )

    async def sleep(self, instance_id: str) -> None:
        """Merkle-checkpoint RAM + disk and pause compute billing at $0.00/hr."""
        await self._call(
            "POST",
            f"/edge/v1/sandboxes/{urllib.parse.quote(instance_id, safe='')}/sleep",
            {},
        )

    async def wake(self, instance_id: str) -> InstanceInfo:
        """Status-aware wake: only invokes /wake when the VM is actually sleeping/idle."""
        info = await self.get_status(instance_id)
        if info.status == InstanceStatus.IDLE:
            await self._call(
                "POST",
                f"/edge/v1/sandboxes/{urllib.parse.quote(instance_id, safe='')}/wake",
                {},
            )
            info.status = InstanceStatus.RUNNING
        return info

    async def shutdown(self, instance_id: str) -> None:
        """Terminate and clean up the microVM sandbox."""
        await self._call(
            "DELETE",
            f"/edge/v1/sandboxes/{urllib.parse.quote(instance_id, safe='')}",
        )
