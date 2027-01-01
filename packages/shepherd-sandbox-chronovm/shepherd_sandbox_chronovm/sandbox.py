"""ChronoVMSandbox — Shepherd remote microVM with native hypervisor Merkle CoW checkpoint/revert.

Drop-in sibling to ``DaytonaSandbox``, ``E2BSandbox``, ``ModalSandbox``, and
``PrimeSandbox`` in ``shepherd-agents/shepherd``:
  - Replaces in-guest OverlayFS-on-tmpfs mount hacks with native hypervisor
    Merkle CoW ``checkpoint()`` and ``revert()`` (covering full RAM + disk with
    zero privileged ``mount`` syscalls inside the guest).
  - Stdlib-only, ``mypy --strict`` async interface (``start``, ``stop``,
    ``from_existing``, ``exec``, ``checkpoint``, ``revert``, async context
    manager, and step trajectory tracking).
"""

from __future__ import annotations

import asyncio
import json
import os
import shlex
import time
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass
from typing import Any, Callable, Dict, List, Optional


@dataclass
class ExecResult:
    """Result from executing a command in the sandbox."""

    stdout: str
    exit_code: int
    duration_ms: float


@dataclass
class Checkpoint:
    """A saved hypervisor Merkle CoW checkpoint."""

    name: str
    step: int
    timestamp: float
    checkpoint_id: str


TransportFn = Callable[[str, str, Optional[Dict[str, Any]], float], Dict[str, Any]]


class ChronoVMSandbox:
    """Remote bare-metal KVM microVM sandbox with native Merkle CoW checkpoint/revert."""

    def __init__(
        self,
        template: str = "base",
        image: Optional[str] = None,
        workdir: str = "/workspace",
        vcpus: int = 2,
        mem_mib: int = 2048,
        api_key: Optional[str] = None,
        base_url: Optional[str] = None,
        transport: Optional[TransportFn] = None,
    ) -> None:
        self._template = template
        self._image = image
        self._workdir = workdir
        self._vcpus = max(1, min(32, int(vcpus)))
        self._mem_mib = max(256, min(16384, int(mem_mib)))
        self._api_key = (api_key or os.environ.get("CHRONOVM_API_KEY") or "").strip()
        self._base_url = (
            base_url or os.environ.get("CHRONOVM_BASE_URL") or "https://chronovm.com"
        ).rstrip("/")
        self._transport: TransportFn = transport or self._http_call
        self._existing_id: Optional[str] = None
        self._vm_id: Optional[str] = None
        self._checkpoints: Dict[str, Checkpoint] = {}
        self._step = 0
        self._trajectory: List[Dict[str, Any]] = []

    @classmethod
    def from_existing(
        cls,
        sandbox_id: str,
        workdir: str = "/workspace",
        api_key: Optional[str] = None,
        base_url: Optional[str] = None,
        transport: Optional[TransportFn] = None,
    ) -> "ChronoVMSandbox":
        """Wrap an existing ChronoVM sandbox."""
        inst = cls(workdir=workdir, api_key=api_key, base_url=base_url, transport=transport)
        inst._existing_id = sandbox_id
        return inst

    @property
    def sandbox_id(self) -> Optional[str]:
        return self._vm_id

    @property
    def trajectory(self) -> List[Dict[str, Any]]:
        return list(self._trajectory)

    def list_checkpoints(self) -> List[Checkpoint]:
        return list(self._checkpoints.values())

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
            "User-Agent": "shepherd-sandbox-chronovm/0.1.0",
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
            raise RuntimeError(f"ChronoVM HTTP {exc.code} on {method} {path}: {err_body}") from exc
        if not raw.strip():
            return {"ok": True}
        parsed = json.loads(raw)
        return parsed if isinstance(parsed, dict) else {"ok": True, "data": parsed}

    async def _call(
        self,
        method: str,
        path: str,
        payload: Optional[Dict[str, Any]] = None,
        timeout_s: float = 60.0,
    ) -> Dict[str, Any]:
        return await asyncio.to_thread(self._transport, method, path, payload, timeout_s)

    async def start(self) -> None:
        """Create or attach to the ChronoVM microVM and ensure workdir exists."""
        if self._existing_id:
            info = await self._call(
                "GET",
                f"/edge/v1/sandboxes/{urllib.parse.quote(self._existing_id, safe='')}",
            )
            status = str(info.get("status") or "").lower()
            if status in ("sleeping", "paused", "suspended"):
                await self._call(
                    "POST",
                    f"/edge/v1/sandboxes/{urllib.parse.quote(self._existing_id, safe='')}/wake",
                    {},
                )
            self._vm_id = self._existing_id
        else:
            payload: Dict[str, Any] = {
                "template": self._template,
                "vcpus": self._vcpus,
                "mem_mib": self._mem_mib,
            }
            if self._image:
                payload["image"] = self._image
            created = await self._call("POST", "/edge/v1/sandboxes", payload)
            vm_id = created.get("vm_id") or created.get("sandbox_id") or created.get("id")
            if not isinstance(vm_id, str) or not vm_id:
                raise RuntimeError(f"ChronoVM start missing vm_id: {created}")
            self._vm_id = vm_id

        await self._call(
            "POST",
            f"/edge/v1/sandboxes/{urllib.parse.quote(self._vm_id, safe='')}/exec",
            {"command": f"mkdir -p -- {shlex.quote(self._workdir)}", "timeout_secs": 30},
        )

    async def stop(self, delete: bool = True) -> None:
        """Stop and optionally delete (or $0/hr sleep) the ChronoVM microVM."""
        vm_id = self._vm_id
        self._vm_id = None
        if not vm_id:
            return
        if delete:
            await self._call("DELETE", f"/edge/v1/sandboxes/{urllib.parse.quote(vm_id, safe='')}")
        else:
            await self._call("POST", f"/edge/v1/sandboxes/{urllib.parse.quote(vm_id, safe='')}/sleep", {})

    async def __aenter__(self) -> "ChronoVMSandbox":
        await self.start()
        return self

    async def __aexit__(self, *_exc: object) -> None:
        await self.stop(delete=True)

    async def exec(self, command: str, timeout: Optional[int] = None) -> ExecResult:
        """Execute a shell command inside workdir and record trajectory."""
        if not self._vm_id:
            raise RuntimeError("Sandbox not started. Call start() first.")
        timeout_secs = max(1, min(600, int(timeout if timeout is not None else 120)))
        wrapped = f"cd {shlex.quote(self._workdir)} && {command}"
        t0 = time.perf_counter()
        res = await self._call(
            "POST",
            f"/edge/v1/sandboxes/{urllib.parse.quote(self._vm_id, safe='')}/exec",
            {"command": wrapped, "timeout_secs": timeout_secs},
            timeout_s=float(timeout_secs) + 15.0,
        )
        dur_ms = (time.perf_counter() - t0) * 1000.0
        daemon = res.get("daemon")
        d: Dict[str, Any] = daemon if isinstance(daemon, dict) else {}
        stdout = str(d.get("clean_stdout") or res.get("clean_stdout") or d.get("stdout") or res.get("stdout") or "")
        raw_code = d.get("exit_code", res.get("exit_code", 0))
        exit_code = int(raw_code) if isinstance(raw_code, (int, float)) else 0

        self._step += 1
        self._trajectory.append(
            {
                "step": self._step,
                "command": command,
                "exit_code": exit_code,
                "stdout_preview": stdout[:200],
                "duration_ms": dur_ms,
            }
        )
        return ExecResult(stdout=stdout, exit_code=exit_code, duration_ms=dur_ms)

    async def checkpoint(self, name: str) -> Checkpoint:
        """Capture a live hypervisor Merkle CoW checkpoint (RAM + disk, no OverlayFS)."""
        if not self._vm_id:
            raise RuntimeError("Sandbox not started.")
        safe_name = "".join(ch if ch.isalnum() or ch in "._-" else "-" for ch in name)[:60] or "ckpt"
        res = await self._call(
            "POST",
            f"/edge/v1/sandboxes/{urllib.parse.quote(self._vm_id, safe='')}/checkpoint",
            {"name": safe_name},
        )
        daemon = res.get("daemon")
        d: Dict[str, Any] = daemon if isinstance(daemon, dict) else {}
        ckpt_id = (
            res.get("checkpoint_id")
            or res.get("ckpt_id")
            or d.get("checkpoint_id")
            or d.get("ckpt_id")
            or d.get("ckpt")
        )
        if not isinstance(ckpt_id, str) or not ckpt_id:
            raise RuntimeError(f"ChronoVM checkpoint missing id: {res}")
        cp = Checkpoint(name=name, step=self._step, timestamp=time.time(), checkpoint_id=ckpt_id)
        self._checkpoints[name] = cp
        return cp

    async def revert(self, name: str) -> str:
        """Revert sandbox to a saved Merkle CoW checkpoint by forking a clean microVM."""
        if name not in self._checkpoints:
            raise KeyError(f"Checkpoint '{name}' not found")
        cp = self._checkpoints[name]
        old_vm = self._vm_id
        created = await self._call(
            "POST",
            "/edge/v1/sandboxes",
            {
                "template": cp.checkpoint_id,
                "vcpus": self._vcpus,
                "mem_mib": self._mem_mib,
            },
        )
        new_vm = created.get("vm_id") or created.get("sandbox_id") or created.get("id")
        if not isinstance(new_vm, str) or not new_vm:
            raise RuntimeError(f"ChronoVM revert fork missing vm_id: {created}")
        self._vm_id = new_vm
        if old_vm:
            await self._call("DELETE", f"/edge/v1/sandboxes/{urllib.parse.quote(old_vm, safe='')}")
        return new_vm
