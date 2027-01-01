"""Bernstein ``SandboxBackend`` plugin backed by ChronoVM bare-metal KVM microVMs.

Auto-registers under the ``bernstein.sandbox_backends`` entry-point group as
``chronovm``. Implements ``FILE_RW``, ``EXEC``, ``NETWORK``, and ``SNAPSHOT``
using Python 3.11+ stdlib with zero mandatory runtime dependencies.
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
from abc import ABC, abstractmethod
from collections.abc import Mapping
from dataclasses import dataclass
from enum import StrEnum
from typing import TYPE_CHECKING, Any


class _FallbackCapability(StrEnum):
    FILE_RW = "file_rw"
    EXEC = "exec"
    NETWORK = "network"
    GPU = "gpu"
    SNAPSHOT = "snapshot"
    PERSISTENT_VOLUMES = "persistent_volumes"
    SCOPED_MOUNT = "scoped_mount"


@dataclass(frozen=True)
class _FallbackExecResult:
    exit_code: int
    stdout: bytes
    stderr: bytes
    duration_seconds: float


class _FallbackSandboxSession(ABC):
    backend_name: str
    session_id: str
    workdir: str
    removal_evidence: Mapping[str, str] | None = None

    @abstractmethod
    async def read(self, path: str) -> bytes: ...

    @abstractmethod
    async def write(self, path: str, data: bytes, *, mode: int = 0o644) -> None: ...

    @abstractmethod
    async def exec(
        self,
        cmd: list[str],
        *,
        cwd: str | None = None,
        env: Mapping[str, str] | None = None,
        timeout: int | None = None,
        stdin: bytes | None = None,
    ) -> _FallbackExecResult: ...

    @abstractmethod
    async def ls(self, path: str) -> list[str]: ...

    @abstractmethod
    async def snapshot(self) -> str: ...

    @abstractmethod
    async def shutdown(self) -> None: ...


if TYPE_CHECKING:
    SandboxCapability = _FallbackCapability
    ExecResult = _FallbackExecResult
    SandboxSession = _FallbackSandboxSession
else:
    try:
        from bernstein.core.sandbox.backend import (
            ExecResult,
            SandboxCapability,
            SandboxSession,
        )
    except ImportError:  # pragma: no cover - standalone / zero-dep usage
        SandboxCapability = _FallbackCapability
        ExecResult = _FallbackExecResult
        SandboxSession = _FallbackSandboxSession


class ChronoVMError(RuntimeError):
    """Raised on HTTP or transport errors from the ChronoVM Edge API."""

    def __init__(self, status: int, message: str) -> None:
        super().__init__(f"ChronoVM API error ({status}): {message}")
        self.status = status
        self.message = message


class _EdgeClient:
    """Zero-dependency HTTPS client for ChronoVM Edge v1."""

    def __init__(
        self,
        api_key: str | None = None,
        base_url: str | None = None,
        timeout_s: float = 60.0,
    ) -> None:
        resolved = api_key or os.environ.get("CHRONOVM_API_KEY", "")
        if not resolved:
            raise ValueError(
                "CHRONOVM_API_KEY is required. Claim a free $5 hobby API key at "
                "https://chronovm.com/studio?tab=billing&mode=register&utm_source=bernstein_chronovm"
            )
        self.api_key = resolved
        self.base_url = (base_url or os.environ.get("CHRONOVM_BASE_URL", "https://chronovm.com")).rstrip("/")
        self.timeout_s = timeout_s

    def request(
        self,
        method: str,
        path: str,
        payload: dict[str, Any] | None = None,
        timeout_s: float | None = None,
    ) -> dict[str, Any]:
        url = f"{self.base_url}{path}"
        body = json.dumps(payload).encode("utf-8") if payload is not None else None
        headers = {
            "Authorization": f"Bearer {self.api_key}",
            "Content-Type": "application/json",
            "Accept": "application/json",
            "User-Agent": "bernstein-sandbox-chronovm/0.1.0",
        }
        req = urllib.request.Request(url, data=body, headers=headers, method=method)
        try:
            with urllib.request.urlopen(req, timeout=timeout_s or self.timeout_s) as resp:
                raw = resp.read()
        except urllib.error.HTTPError as exc:
            detail = exc.read().decode("utf-8", errors="replace")
            raise ChronoVMError(exc.code, detail) from exc
        except urllib.error.URLError as exc:
            raise ChronoVMError(0, str(exc.reason)) from exc
        if not raw:
            return {}
        parsed = json.loads(raw.decode("utf-8"))
        return parsed if isinstance(parsed, dict) else {"data": parsed}

    def create_vm(
        self,
        *,
        image: str = "ubuntu-24.04",
        vcpus: int = 2,
        memory_mb: int = 2048,
        from_snapshot: str | None = None,
    ) -> str:
        payload: dict[str, Any] = {
            "vcpus": vcpus,
            "mem_mib": memory_mb,
        }
        if from_snapshot:
            payload["template"] = from_snapshot
        else:
            payload["image"] = image
        resp = self.request("POST", "/edge/v1/sandboxes", payload)
        vm_id = resp.get("vm_id") or resp.get("sandbox_id") or resp.get("id")
        if not isinstance(vm_id, str) or not vm_id:
            raise ChronoVMError(500, f"Missing vm_id in response: {resp}")
        return vm_id

    def exec_shell(
        self,
        vm_id: str,
        command: str,
        *,
        timeout_s: float | None = None,
    ) -> tuple[int, bytes, bytes]:
        resp = self.request(
            "POST",
            f"/edge/v1/sandboxes/{vm_id}/exec",
            {"command": command},
            timeout_s=timeout_s,
        )
        daemon = resp.get("daemon")
        dd = daemon if isinstance(daemon, dict) else {}
        stdout_s = dd.get("clean_stdout")
        if not isinstance(stdout_s, str):
            stdout_s = str(resp.get("stdout") or "")
        stderr_s = dd.get("stderr")
        if not isinstance(stderr_s, str):
            stderr_s = str(resp.get("stderr") or "")
        exit_raw = dd.get("exit_code", resp.get("exit_code", 0))
        code = int(exit_raw) if isinstance(exit_raw, (int, float, str)) else 0
        return code, stdout_s.encode("utf-8"), stderr_s.encode("utf-8")

    def checkpoint_vm(self, vm_id: str) -> str:
        ckpt_name = f"bern-{vm_id}-{int(time.time() * 1000)}"[:64]
        resp = self.request("POST", f"/edge/v1/sandboxes/{vm_id}/checkpoint", {"name": ckpt_name})
        daemon = resp.get("daemon")
        dd = daemon if isinstance(daemon, dict) else {}
        for candidate in (
            resp.get("checkpoint_id"),
            resp.get("ckpt_id"),
            dd.get("checkpoint_id"),
            dd.get("ckpt_id"),
            dd.get("ckpt"),
            resp.get("name"),
            ckpt_name,
        ):
            if isinstance(candidate, str) and candidate:
                return candidate
        raise ChronoVMError(500, f"Missing checkpoint_id in checkpoint response: {resp}")

    def delete_vm(self, vm_id: str) -> None:
        self.request("DELETE", f"/edge/v1/sandboxes/{vm_id}")


class ChronoVMSandboxSession(SandboxSession):
    """Active ChronoVM microVM session implementing Bernstein's ``SandboxSession``."""

    def __init__(
        self,
        *,
        client: _EdgeClient,
        vm_id: str,
        workdir: str = "/workspace",
        base_env: Mapping[str, str] | None = None,
    ) -> None:
        self.backend_name = "chronovm"
        self.session_id = vm_id
        self.workdir = workdir
        self.removal_evidence: Mapping[str, str] = {
            "provider": "chronovm",
            "vm_id": vm_id,
            "base_url": client.base_url,
        }
        self._client = client
        self._base_env: dict[str, str] = dict(base_env or {})
        self._closed = False

    def _resolve(self, path: str) -> str:
        if posixpath.isabs(path):
            return posixpath.normpath(path)
        return posixpath.normpath(posixpath.join(self.workdir, path))

    async def read(self, path: str) -> bytes:
        target = self._resolve(path)
        cmd = f"if [ ! -f {shlex.quote(target)} ]; then exit 44; fi; base64 -w0 {shlex.quote(target)}"
        code, stdout, stderr = await asyncio.to_thread(self._client.exec_shell, self.session_id, cmd)
        if code == 44:
            raise FileNotFoundError(target)
        if code != 0:
            raise OSError(f"Failed to read {target}: {stderr.decode('utf-8', errors='replace')}")
        return base64.b64decode(stdout.strip())

    async def write(self, path: str, data: bytes, *, mode: int = 0o644) -> None:
        target = self._resolve(path)
        parent = posixpath.dirname(target) or "/"
        b64 = base64.b64encode(data).decode("ascii")
        oct_mode = format(mode & 0o7777, "o")
        cmd = (
            f"mkdir -p {shlex.quote(parent)} && "
            f"printf '%s' {shlex.quote(b64)} | base64 -d > {shlex.quote(target)} && "
            f"chmod {oct_mode} {shlex.quote(target)}"
        )
        code, _stdout, stderr = await asyncio.to_thread(self._client.exec_shell, self.session_id, cmd)
        if code != 0:
            raise OSError(f"Failed to write {target}: {stderr.decode('utf-8', errors='replace')}")

    async def exec(
        self,
        cmd: list[str],
        *,
        cwd: str | None = None,
        env: Mapping[str, str] | None = None,
        timeout: int | None = None,
        stdin: bytes | None = None,
    ) -> ExecResult:
        if not cmd:
            raise ValueError("cmd must be a non-empty argv list")
        if stdin is not None:
            raise NotImplementedError("ChronoVM REST exec does not currently stream raw stdin bytes")

        effective_cwd = self._resolve(cwd) if cwd else self.workdir
        merged_env = dict(self._base_env)
        if env:
            merged_env.update(env)
        env_prefix = " ".join(f"{k}={shlex.quote(v)}" for k, v in merged_env.items())
        argv_str = " ".join(shlex.quote(arg) for arg in cmd)
        run_part = f"{env_prefix} {argv_str}".strip() if env_prefix else argv_str
        if timeout is not None and timeout > 0:
            run_part = f"timeout -s KILL {int(timeout)} {run_part}"
        full_cmd = f"mkdir -p {shlex.quote(effective_cwd)} && cd {shlex.quote(effective_cwd)} && {run_part}"

        t0 = time.monotonic()
        code, stdout, stderr = await asyncio.to_thread(
            self._client.exec_shell,
            self.session_id,
            full_cmd,
            timeout_s=float(timeout + 15) if timeout else None,
        )
        dur = time.monotonic() - t0
        if timeout is not None and code in (124, 137):
            raise TimeoutError(f"Command timed out after {timeout}s")
        return ExecResult(exit_code=code, stdout=stdout, stderr=stderr, duration_seconds=dur)

    async def ls(self, path: str) -> list[str]:
        target = self._resolve(path)
        cmd = f"if [ ! -d {shlex.quote(target)} ]; then exit 44; fi; ls -1A {shlex.quote(target)}"
        code, stdout, stderr = await asyncio.to_thread(self._client.exec_shell, self.session_id, cmd)
        if code == 44:
            raise FileNotFoundError(target)
        if code != 0:
            raise OSError(f"Failed to list {target}: {stderr.decode('utf-8', errors='replace')}")
        entries = [line for line in stdout.decode("utf-8", errors="replace").splitlines() if line]
        return sorted(entries)

    async def snapshot(self) -> str:
        return await asyncio.to_thread(self._client.checkpoint_vm, self.session_id)

    async def shutdown(self) -> None:
        if self._closed:
            return
        self._closed = True
        try:
            await asyncio.to_thread(self._client.delete_vm, self.session_id)
        except ChronoVMError as exc:
            if exc.status != 404:
                raise


class ChronoVMSandboxBackend:
    """Bernstein ``SandboxBackend`` implementation backed by ChronoVM."""

    name: str = "chronovm"
    capabilities: frozenset[SandboxCapability] = frozenset(
        {
            SandboxCapability.FILE_RW,
            SandboxCapability.EXEC,
            SandboxCapability.NETWORK,
            SandboxCapability.SNAPSHOT,
        }
    )

    def __init__(
        self,
        *,
        api_key: str | None = None,
        base_url: str | None = None,
        default_image: str = "ubuntu-24.04",
        default_vcpus: int = 2,
        default_memory_mb: int = 2048,
        client: _EdgeClient | None = None,
    ) -> None:
        self._client = client or _EdgeClient(api_key=api_key, base_url=base_url)
        self._default_image = os.environ.get("CHRONOVM_TEMPLATE", default_image)
        self._default_vcpus = default_vcpus
        self._default_memory_mb = default_memory_mb

    async def create(
        self,
        manifest: Any,
        options: dict[str, Any] | None = None,
    ) -> ChronoVMSandboxSession:
        opts = options or {}
        image = str(opts.get("image") or self._default_image)
        vcpus = int(opts.get("vcpus") or self._default_vcpus)
        memory_mb = int(opts.get("memory_mb") or self._default_memory_mb)
        workdir = str(getattr(manifest, "workdir", None) or opts.get("workdir") or "/workspace")
        env_raw = getattr(manifest, "env", None)
        base_env = dict(env_raw) if isinstance(env_raw, Mapping) else {}

        vm_id = await asyncio.to_thread(
            self._client.create_vm,
            image=image,
            vcpus=vcpus,
            memory_mb=memory_mb,
        )
        session = ChronoVMSandboxSession(
            client=self._client,
            vm_id=vm_id,
            workdir=workdir,
            base_env=base_env,
        )
        files = getattr(manifest, "files", None)
        if isinstance(files, Mapping):
            for rel_path, content in files.items():
                raw_bytes = content if isinstance(content, bytes) else str(content).encode("utf-8")
                await session.write(str(rel_path), raw_bytes)
        return session

    async def resume(self, snapshot_id: str) -> ChronoVMSandboxSession:
        vm_id = await asyncio.to_thread(
            self._client.create_vm,
            image=self._default_image,
            vcpus=self._default_vcpus,
            memory_mb=self._default_memory_mb,
            from_snapshot=snapshot_id,
        )
        return ChronoVMSandboxSession(client=self._client, vm_id=vm_id)

    async def destroy(self, session: SandboxSession) -> None:
        await session.shutdown()


__all__ = [
    "ChronoVMError",
    "ChronoVMSandboxBackend",
    "ChronoVMSandboxSession",
    "ExecResult",
    "SandboxCapability",
    "SandboxSession",
]
