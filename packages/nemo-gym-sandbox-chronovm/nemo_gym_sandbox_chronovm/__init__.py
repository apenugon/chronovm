"""NVIDIA NeMo Gym ``SandboxProvider`` backed by ChronoVM bare-metal KVM microVMs.

Implements ``SandboxProvider``, ``SupportsSandboxPauseResume``, and
``SupportsSandboxSnapshot`` from ``nemo_gym.sandbox.providers.base`` with zero
mandatory runtime dependencies beyond Python 3.11+ stdlib.
"""

from __future__ import annotations

import asyncio
import base64
import json
import os
import posixpath
import shlex
import time
import urllib.error
import urllib.request
from dataclasses import dataclass, field
from enum import Enum
from pathlib import Path
from typing import TYPE_CHECKING, Any


class _FallbackStatus(str, Enum):
    STARTING = "starting"
    RUNNING = "running"
    PAUSED = "paused"
    STOPPED = "stopped"
    ERROR = "error"
    UNKNOWN = "unknown"


@dataclass(frozen=True)
class _FallbackResources:
    cpu: float | None = None
    memory_mib: int | None = None
    disk_gib: int | None = None
    gpu: int | None = None
    gpu_type: str | None = None


@dataclass
class _FallbackSpec:
    image: str | None = None
    ttl_s: int | float | None = None
    ready_timeout_s: int | float | None = None
    workdir: str | None = None
    env: dict[str, str] = field(default_factory=dict)
    files: dict[str, str | bytes] = field(default_factory=dict)
    metadata: dict[str, str] = field(default_factory=dict)
    resources: _FallbackResources = field(default_factory=_FallbackResources)
    provider_options: dict[str, Any] = field(default_factory=dict)


@dataclass
class _FallbackHandle:
    sandbox_id: str
    provider_name: str
    raw: Any


@dataclass(frozen=True)
class _FallbackExecResult:
    stdout: str | None
    stderr: str | None
    return_code: int
    error_type: str | None = None


@dataclass(frozen=True)
class _FallbackSnapshotInfo:
    snapshot_id: str
    name: str | None = None
    status: str = "ready"


if TYPE_CHECKING:
    SandboxStatus = _FallbackStatus
    SandboxResources = _FallbackResources
    SandboxSpec = _FallbackSpec
    SandboxHandle = _FallbackHandle
    SandboxExecResult = _FallbackExecResult
    SandboxSnapshotInfo = _FallbackSnapshotInfo
else:
    try:
        from nemo_gym.sandbox.providers.base import (
            SandboxExecResult,
            SandboxHandle,
            SandboxResources,
            SandboxSnapshotInfo,
            SandboxSpec,
            SandboxStatus,
        )
    except ImportError:  # pragma: no cover - standalone / zero-dep usage
        SandboxStatus = _FallbackStatus
        SandboxResources = _FallbackResources
        SandboxSpec = _FallbackSpec
        SandboxHandle = _FallbackHandle
        SandboxExecResult = _FallbackExecResult
        SandboxSnapshotInfo = _FallbackSnapshotInfo


RETRYABLE_HTTP_STATUS_CODES = {408, 409, 425, 429, 500, 502, 503, 504}


class ChronoVMProviderError(RuntimeError):
    """Raised when ChronoVM Edge v1 returns an HTTP or transport error."""

    def __init__(self, status: int, message: str) -> None:
        super().__init__(f"ChronoVM API error ({status}): {message}")
        self.status = status
        self.message = message


class _ChronoVMEdgeTransport:
    """Zero-dependency HTTPS transport with bounded transient-status retries."""

    def __init__(
        self,
        *,
        api_key: str | None = None,
        base_url: str | None = None,
        timeout_s: float = 60.0,
        max_retries: int = 2,
    ) -> None:
        resolved = api_key or os.environ.get("CHRONOVM_API_KEY", "")
        if not resolved:
            raise ValueError(
                "CHRONOVM_API_KEY is required. Claim a free $5 hobby key at "
                "https://chronovm.com/studio?tab=billing&mode=register&utm_source=nemo_gym_chronovm"
            )
        self.api_key = resolved
        self.base_url = (base_url or os.environ.get("CHRONOVM_BASE_URL", "https://chronovm.com")).rstrip("/")
        self.timeout_s = timeout_s
        self.max_retries = max_retries

    def request(
        self,
        method: str,
        path: str,
        payload: dict[str, Any] | None = None,
        *,
        timeout_s: float | None = None,
    ) -> dict[str, Any]:
        url = f"{self.base_url}{path}"
        body = json.dumps(payload).encode("utf-8") if payload is not None else None
        headers = {
            "Authorization": f"Bearer {self.api_key}",
            "Content-Type": "application/json",
            "Accept": "application/json",
            "User-Agent": "nemo-gym-sandbox-chronovm/0.1.0",
        }
        attempt = 0
        while True:
            req = urllib.request.Request(url, data=body, headers=headers, method=method)
            try:
                with urllib.request.urlopen(req, timeout=timeout_s or self.timeout_s) as resp:
                    raw = resp.read()
                if not raw:
                    return {}
                parsed = json.loads(raw.decode("utf-8"))
                return parsed if isinstance(parsed, dict) else {"data": parsed}
            except urllib.error.HTTPError as exc:
                detail = exc.read().decode("utf-8", errors="replace")
                if exc.code in RETRYABLE_HTTP_STATUS_CODES and attempt < self.max_retries:
                    attempt += 1
                    time.sleep(0.25 * attempt)
                    continue
                raise ChronoVMProviderError(exc.code, detail) from exc
            except urllib.error.URLError as exc:
                if attempt < self.max_retries:
                    attempt += 1
                    time.sleep(0.25 * attempt)
                    continue
                raise ChronoVMProviderError(0, str(exc.reason)) from exc


class ChronoVMProvider:
    """NVIDIA NeMo Gym ``SandboxProvider`` for bare-metal AMD Zen 5 KVM microVMs."""

    name: str = "chronovm"

    def __init__(
        self,
        *,
        api_key: str | None = None,
        base_url: str | None = None,
        default_image: str = "ubuntu-24.04",
        default_vcpus: int = 2,
        default_mem_mib: int = 2048,
        timeout_s: float = 60.0,
        transport: _ChronoVMEdgeTransport | None = None,
    ) -> None:
        self._transport = transport or _ChronoVMEdgeTransport(
            api_key=api_key,
            base_url=base_url,
            timeout_s=timeout_s,
        )
        self._default_image = default_image
        self._default_vcpus = default_vcpus
        self._default_mem_mib = default_mem_mib
        self._snapshots: dict[str, SandboxSnapshotInfo] = {}

    def _build_create_payload(
        self,
        spec: Any,
        *,
        snapshot_id: str | None = None,
    ) -> dict[str, Any]:
        resources = getattr(spec, "resources", None)
        cpu_val = getattr(resources, "cpu", None) if resources is not None else None
        mem_val = getattr(resources, "memory_mib", None) if resources is not None else None
        vcpus = max(1, min(32, int(round(float(cpu_val))) if cpu_val is not None else self._default_vcpus))
        mem_mib = max(256, min(65536, int(mem_val) if mem_val is not None else self._default_mem_mib))
        payload: dict[str, Any] = {"vcpus": vcpus, "mem_mib": mem_mib}
        opts = getattr(spec, "provider_options", None) or {}
        snap = snapshot_id or (opts.get("snapshot_id") if isinstance(opts, dict) else None)
        if isinstance(snap, str) and snap:
            payload["template"] = snap
        else:
            image = getattr(spec, "image", None) or self._default_image
            payload["image"] = str(image)
        return payload

    async def _create_inner(self, spec: Any, *, snapshot_id: str | None = None) -> SandboxHandle:
        payload = self._build_create_payload(spec, snapshot_id=snapshot_id)
        resp = await asyncio.to_thread(self._transport.request, "POST", "/edge/v1/sandboxes", payload)
        vm_id = resp.get("vm_id") or resp.get("sandbox_id") or resp.get("id")
        if not isinstance(vm_id, str) or not vm_id:
            raise ChronoVMProviderError(500, f"Missing vm_id in response: {resp}")
        workdir = getattr(spec, "workdir", None) or "/workspace"
        env = dict(getattr(spec, "env", None) or {})
        handle = SandboxHandle(
            sandbox_id=vm_id,
            provider_name=self.name,
            raw={"vm_id": vm_id, "workdir": workdir, "env": env},
        )
        files = getattr(spec, "files", None)
        if isinstance(files, dict):
            for remote_path, content in files.items():
                raw_bytes = content if isinstance(content, bytes) else str(content).encode("utf-8")
                await self._write_bytes(handle, str(remote_path), raw_bytes)
        return handle

    async def create(self, spec: SandboxSpec) -> SandboxHandle:
        return await self._create_inner(spec)

    async def create_from_snapshot(self, snapshot_id: str, spec: SandboxSpec) -> SandboxHandle:
        return await self._create_inner(spec, snapshot_id=snapshot_id)

    async def _write_bytes(self, handle: SandboxHandle, target_path: str, data: bytes) -> None:
        parent = posixpath.dirname(target_path) or "/"
        b64 = base64.b64encode(data).decode("ascii")
        cmd = (
            f"mkdir -p {shlex.quote(parent)} && "
            f"printf '%s' {shlex.quote(b64)} | base64 -d > {shlex.quote(target_path)}"
        )
        res = await self.exec(handle, cmd)
        if res.return_code != 0:
            raise OSError(f"Failed writing {target_path}: {res.stderr}")

    async def exec(
        self,
        handle: SandboxHandle,
        command: str,
        *,
        cwd: str | None = None,
        env: dict[str, str] | None = None,
        timeout_s: int | float | None = None,
        user: str | int | None = None,
    ) -> SandboxExecResult:
        raw_state = handle.raw if isinstance(handle.raw, dict) else {}
        effective_cwd = cwd or str(raw_state.get("workdir") or "/workspace")
        merged_env: dict[str, str] = dict(raw_state.get("env") or {})
        if env:
            merged_env.update(env)
        env_prefix = " ".join(f"export {k}={shlex.quote(v)};" for k, v in merged_env.items())
        body_cmd = f"{env_prefix} {command}".strip() if env_prefix else command
        if user is not None:
            body_cmd = f"su -s /bin/sh {shlex.quote(str(user))} -c {shlex.quote(body_cmd)}"
        if timeout_s is not None and timeout_s > 0:
            body_cmd = f"timeout -s KILL {int(max(1, round(float(timeout_s))))} sh -lc {shlex.quote(body_cmd)}"
        full_cmd = f"mkdir -p {shlex.quote(effective_cwd)} && cd {shlex.quote(effective_cwd)} && {body_cmd}"
        resp = await asyncio.to_thread(
            self._transport.request,
            "POST",
            f"/edge/v1/sandboxes/{handle.sandbox_id}/exec",
            {"command": full_cmd},
            timeout_s=float(timeout_s) + 15.0 if timeout_s else None,
        )
        daemon = resp.get("daemon")
        dd = daemon if isinstance(daemon, dict) else {}
        stdout_val = dd.get("clean_stdout")
        if not isinstance(stdout_val, str):
            stdout_val = str(resp.get("stdout") or "")
        stderr_val = dd.get("stderr")
        if not isinstance(stderr_val, str):
            stderr_val = str(resp.get("stderr") or "")
        code_raw = dd.get("exit_code", resp.get("exit_code", 0))
        rc = int(code_raw) if isinstance(code_raw, (int, float, str)) else 0
        return SandboxExecResult(stdout=stdout_val, stderr=stderr_val, return_code=rc)

    async def upload_file(self, handle: SandboxHandle, source_path: Path, target_path: str) -> None:
        data = await asyncio.to_thread(source_path.read_bytes)
        await self._write_bytes(handle, target_path, data)

    async def download_file(self, handle: SandboxHandle, source_path: str, target_path: Path) -> None:
        res = await self.exec(
            handle,
            f"if [ ! -f {shlex.quote(source_path)} ]; then exit 44; fi; base64 -w0 {shlex.quote(source_path)}",
        )
        if res.return_code == 44:
            raise FileNotFoundError(source_path)
        if res.return_code != 0:
            raise OSError(f"Failed reading {source_path}: {res.stderr}")
        raw = base64.b64decode((res.stdout or "").strip())
        await asyncio.to_thread(target_path.write_bytes, raw)

    async def status(self, handle: SandboxHandle) -> SandboxStatus:
        try:
            resp = await asyncio.to_thread(
                self._transport.request,
                "GET",
                f"/edge/v1/sandboxes/{handle.sandbox_id}",
            )
        except ChronoVMProviderError as exc:
            if exc.status == 404:
                return SandboxStatus.STOPPED
            return SandboxStatus.ERROR
        raw_st = str(resp.get("status") or "").lower()
        if raw_st == "running":
            return SandboxStatus.RUNNING
        if raw_st in ("sleeping", "paused"):
            return SandboxStatus.PAUSED
        if raw_st in ("stopped", "terminated"):
            return SandboxStatus.STOPPED
        if raw_st == "starting":
            return SandboxStatus.STARTING
        return SandboxStatus.UNKNOWN

    async def pause(self, handle: SandboxHandle) -> None:
        await asyncio.to_thread(
            self._transport.request,
            "POST",
            f"/edge/v1/sandboxes/{handle.sandbox_id}/sleep",
            {},
        )

    async def resume(self, handle: SandboxHandle) -> None:
        await asyncio.to_thread(
            self._transport.request,
            "POST",
            f"/edge/v1/sandboxes/{handle.sandbox_id}/wake",
            {},
        )

    async def snapshot(self, handle: SandboxHandle, *, name: str | None = None) -> str:
        ckpt_name = (name or f"ng-{handle.sandbox_id}-{int(time.time() * 1000)}")[:64]
        resp = await asyncio.to_thread(
            self._transport.request,
            "POST",
            f"/edge/v1/sandboxes/{handle.sandbox_id}/checkpoint",
            {"name": ckpt_name},
        )
        daemon = resp.get("daemon")
        dd = daemon if isinstance(daemon, dict) else {}
        snap_id = ckpt_name
        for cand in (
            resp.get("checkpoint_id"),
            resp.get("ckpt_id"),
            dd.get("checkpoint_id"),
            dd.get("ckpt_id"),
            dd.get("ckpt"),
            resp.get("name"),
        ):
            if isinstance(cand, str) and cand:
                snap_id = cand
                break
        self._snapshots[snap_id] = SandboxSnapshotInfo(snapshot_id=snap_id, name=ckpt_name, status="ready")
        return snap_id

    async def wait_snapshot_ready(self, snapshot_id: str) -> None:
        # ChronoVM Merkle CoW checkpoints are synchronously ready when /checkpoint returns.
        _ = snapshot_id

    async def delete_snapshot(self, snapshot_id: str) -> None:
        self._snapshots.pop(snapshot_id, None)

    async def list_snapshots(self, prefix: str) -> list[SandboxSnapshotInfo]:
        return [
            info
            for sid, info in self._snapshots.items()
            if sid.startswith(prefix) or (info.name or "").startswith(prefix)
        ]

    async def close(self, handle: SandboxHandle) -> None:
        try:
            await asyncio.to_thread(
                self._transport.request,
                "DELETE",
                f"/edge/v1/sandboxes/{handle.sandbox_id}",
            )
        except ChronoVMProviderError as exc:
            if exc.status != 404:
                raise

    async def aclose(self) -> None:
        return None


__all__ = [
    "ChronoVMProvider",
    "ChronoVMProviderError",
    "SandboxExecResult",
    "SandboxHandle",
    "SandboxResources",
    "SandboxSnapshotInfo",
    "SandboxSpec",
    "SandboxStatus",
]
