"""ChronoVM bare-metal KVM microVM BackendBase & workspace lifecycle for AgentScope."""

from __future__ import annotations

import asyncio
import base64
from dataclasses import dataclass
import importlib
import math
import os
import posixpath
import shlex
from typing import TYPE_CHECKING, Any, Protocol, cast

from chronovm import ChronoVMClient

if TYPE_CHECKING:

    @dataclass
    class ExecResult:
        returncode: int
        stdout: bytes
        stderr: bytes
        timed_out: bool = False

    class _BackendBase:
        pass
else:
    try:
        _as_tool = importlib.import_module("agentscope.tool")
        ExecResult = _as_tool.ExecResult
        _BackendBase = _as_tool.BackendBase
    except ImportError:

        @dataclass
        class ExecResult:
            returncode: int
            stdout: bytes
            stderr: bytes
            timed_out: bool = False

        class _BackendBase:
            pass


class _SandboxHandle(Protocol):
    vm_id: str

    def stop(self) -> dict[str, Any]: ...


class _ClientLike(Protocol):
    def create_sandbox(
        self, *, template: str = "base", vm_id: str | None = None, **extra: Any
    ) -> _SandboxHandle: ...
    def get_sandbox(self, vm_id: str) -> dict[str, Any]: ...
    def stop_vm(self, vm_id: str) -> dict[str, Any]: ...
    def _post(self, path: str, body: dict[str, Any]) -> dict[str, Any]: ...


class ChronoVMBackend(_BackendBase):
    """AgentScope ``BackendBase`` delegating ``exec_shell``, ``read_file``, ``write_file`` to ChronoVM."""

    def __init__(
        self,
        *,
        client: _ClientLike,
        vm_id: str,
        workdir: str = "/workspace",
    ) -> None:
        self._client = client
        self.vm_id = vm_id
        self.workdir = workdir

    def _exec_sync(self, cmd: str) -> tuple[int, str, str]:
        data = self._client._post(f"/edge/v1/sandboxes/{self.vm_id}/exec", {"cmd": cmd})
        daemon = data.get("daemon", {})
        ok = bool(data.get("ok", False)) and bool(daemon.get("ok", True))
        stdout = str(daemon.get("clean_stdout") or daemon.get("stdout") or "")
        stderr = str(daemon.get("stderr") or "")
        rc = 0 if ok else int(daemon.get("exit_code", 1) or 1)
        return rc, stdout, stderr

    async def exec_shell(
        self,
        command: list[str],
        *,
        cwd: str | None = None,
        timeout: float | None = None,
    ) -> ExecResult:
        """Run an argv command inside the isolated ChronoVM microVM."""
        target_cwd = cwd or self.workdir
        joined = " ".join(shlex.quote(arg) for arg in command)
        if timeout is not None and timeout > 0:
            secs = max(1, math.ceil(timeout))
            inner = f"timeout {secs}s {joined}"
        else:
            inner = joined
        full_cmd = f"mkdir -p {shlex.quote(target_cwd)} && cd {shlex.quote(target_cwd)} && {inner}"
        rc, stdout, stderr = await asyncio.to_thread(self._exec_sync, full_cmd)
        timed_out = bool(timeout is not None and timeout > 0 and rc == 124)
        return ExecResult(
            returncode=rc,
            stdout=stdout.encode("utf-8"),
            stderr=stderr.encode("utf-8"),
            timed_out=timed_out,
        )

    async def read_file(self, path: str) -> bytes:
        """Read raw bytes from ``path`` inside the microVM."""
        q_path = shlex.quote(path)
        rc, stdout, stderr = await asyncio.to_thread(
            self._exec_sync,
            f"if [ ! -e {q_path} ]; then echo __CHRONOVM_ENOENT__; exit 2; fi; base64 -w 0 {q_path}",
        )
        if "__CHRONOVM_ENOENT__" in stdout:
            raise FileNotFoundError(path)
        if rc != 0:
            raise RuntimeError(f"ChronoVM read_file failed for {path}: {stderr or stdout}")
        return base64.b64decode(stdout.strip().encode("ascii"))

    async def write_file(self, path: str, data: bytes) -> None:
        """Write raw bytes to ``path`` inside the microVM, creating parent directories."""
        parent = posixpath.dirname(path)
        b64 = base64.b64encode(data).decode("ascii")
        prefix = f"mkdir -p {shlex.quote(parent)} && " if parent else ""
        rc, stdout, stderr = await asyncio.to_thread(
            self._exec_sync,
            f"{prefix}printf %s {shlex.quote(b64)} | base64 -d > {shlex.quote(path)}",
        )
        if rc != 0:
            raise RuntimeError(f"ChronoVM write_file failed for {path}: {stderr or stdout}")


class ChronoVMWorkspace:
    """Async workspace lifecycle manager backed by ChronoVM ($0/hr Merkle sleep/wake)."""

    def __init__(
        self,
        *,
        api_key: str | None = None,
        base_url: str | None = None,
        template: str = "base",
        vcpus: int = 2,
        mem_mib: int = 1024,
        workdir: str = "/workspace",
        vm_id: str | None = None,
        client: _ClientLike | None = None,
    ) -> None:
        self._api_key = api_key or os.environ.get("CHRONOVM_API_KEY", "")
        self._base_url = base_url or os.environ.get("CHRONOVM_URL", "https://chronovm.com")
        self._template = template
        self._vcpus = vcpus
        self._mem_mib = mem_mib
        self.workdir = workdir
        self.vm_id = vm_id
        self._client = client
        self.backend: ChronoVMBackend | None = None

    def _get_client(self) -> _ClientLike:
        if self._client is not None:
            return self._client
        if not self._api_key:
            raise RuntimeError(
                "CHRONOVM_API_KEY is required. Mint a free $5 starter key at "
                "https://chronovm.com/studio?tab=billing&mode=register&utm_source=agentscope_chronovm "
                "or POST https://chronovm.com/edge/v1/agent/trial for a $0.25 trial key."
            )
        client_cls: Any = ChronoVMClient
        self._client = cast(
            _ClientLike,
            client_cls(base_url=self._base_url, api_key=self._api_key),
        )
        return self._client

    async def initialize(self) -> ChronoVMBackend:
        """Create or resume (wake if sleeping) the ChronoVM microVM and return its BackendBase."""
        client = self._get_client()
        if self.vm_id is not None:
            info = await asyncio.to_thread(client.get_sandbox, self.vm_id)
            status = str(info.get("status", "")).lower()
            if status in {"sleeping", "paused", "suspended"}:
                await asyncio.to_thread(
                    client._post, f"/edge/v1/sandboxes/{self.vm_id}/wake", {}
                )
        else:
            sbx = await asyncio.to_thread(
                client.create_sandbox,
                template=self._template,
                vcpus=self._vcpus,
                mem_mib=self._mem_mib,
            )
            self.vm_id = sbx.vm_id
        self.backend = ChronoVMBackend(client=client, vm_id=self.vm_id, workdir=self.workdir)
        await self.backend.exec_shell(["mkdir", "-p", self.workdir])
        return self.backend

    async def close(self) -> None:
        """Freeze VM RAM + disk at $0.00/hr so workspace files survive until next initialize()."""
        if self.vm_id is not None:
            await asyncio.to_thread(
                self._get_client()._post, f"/edge/v1/sandboxes/{self.vm_id}/sleep", {}
            )

    async def destroy(self) -> None:
        """Permanently destroy the microVM."""
        if self.vm_id is not None:
            vid = self.vm_id
            self.vm_id = None
            self.backend = None
            await asyncio.to_thread(self._get_client().stop_vm, vid)


__all__ = ["ChronoVMBackend", "ChronoVMWorkspace", "ExecResult"]
