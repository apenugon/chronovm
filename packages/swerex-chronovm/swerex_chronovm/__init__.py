"""``SWE-agent/SWE-ReX`` Deployment & Runtime backed by ChronoVM bare-metal KVM microVMs.

Matches ``swerex.deployment.abstract.AbstractDeployment`` (``start``, ``stop``,
``is_alive``, ``runtime``) and ``swerex.runtime.abstract.AbstractRuntime``
(``is_alive``, ``create_session``, ``run_in_session``, ``close_session``,
``execute``, ``read_file``, ``write_file``, ``upload``, ``close``) plus live
Merkle CoW ``checkpoint()`` with zero mandatory runtime dependencies beyond
Python 3.11+ stdlib.
"""

from __future__ import annotations

import asyncio
import base64
import json
import os
import posixpath
import shlex
import urllib.error
import urllib.request
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any


@dataclass(frozen=True)
class IsAliveResponse:
    is_alive: bool
    message: str = ""

    def __bool__(self) -> bool:
        return self.is_alive


@dataclass(frozen=True)
class Command:
    command: str | list[str]
    timeout: float | None = 60.0
    shell: bool = True
    cwd: str | None = None
    env: dict[str, str] | None = None
    merge_output_streams: bool = False


@dataclass(frozen=True)
class CommandResponse:
    stdout: str = ""
    stderr: str = ""
    exit_code: int = 0


@dataclass(frozen=True)
class CreateBashSessionRequest:
    session: str = "default"
    startup_source: list[str] = field(default_factory=list)


@dataclass(frozen=True)
class CreateBashSessionResponse:
    output: str = ""


@dataclass(frozen=True)
class BashAction:
    command: str
    session: str = "default"
    timeout: float | None = 60.0


@dataclass(frozen=True)
class BashObservation:
    output: str = ""
    exit_code: int = 0
    failure_reason: str = ""


@dataclass(frozen=True)
class CloseBashSessionRequest:
    session: str = "default"


@dataclass(frozen=True)
class CloseBashSessionResponse:
    output: str = ""


@dataclass(frozen=True)
class ReadFileRequest:
    path: str
    encoding: str = "utf-8"


@dataclass(frozen=True)
class ReadFileResponse:
    content: str


@dataclass(frozen=True)
class WriteFileRequest:
    path: str
    content: str
    encoding: str = "utf-8"


@dataclass(frozen=True)
class WriteFileResponse:
    pass


@dataclass(frozen=True)
class UploadRequest:
    source_path: str
    target_path: str


@dataclass(frozen=True)
class UploadResponse:
    pass


@dataclass(frozen=True)
class CloseResponse:
    pass


class ChronoVMSwerexError(RuntimeError):
    """Raised on HTTP or transport errors from ChronoVM Edge v1."""

    def __init__(self, status: int, message: str) -> None:
        super().__init__(f"ChronoVM API error ({status}): {message}")
        self.status = status
        self.message = message


class _EdgeHttp:
    """Minimal zero-dependency HTTPS client for ChronoVM Edge v1."""

    def __init__(self, api_key: str | None = None, base_url: str | None = None) -> None:
        resolved = api_key or os.environ.get("CHRONOVM_API_KEY", "")
        if not resolved:
            raise ValueError(
                "CHRONOVM_API_KEY is required. Claim a free $5 hobby API key at "
                "https://chronovm.com/studio?tab=billing&mode=register&utm_source=swerex_chronovm"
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
            "User-Agent": "swerex-chronovm/0.1.0",
        }
        req = urllib.request.Request(url, data=body, headers=headers, method=method)
        try:
            with urllib.request.urlopen(req, timeout=timeout_s) as resp:
                raw = resp.read()
        except urllib.error.HTTPError as exc:
            detail = exc.read().decode("utf-8", errors="replace")
            raise ChronoVMSwerexError(exc.code, detail) from exc
        except urllib.error.URLError as exc:
            raise ChronoVMSwerexError(0, str(exc.reason)) from exc
        if not raw:
            return {}
        parsed = json.loads(raw.decode("utf-8"))
        return parsed if isinstance(parsed, dict) else {"data": parsed}


class ChronoVMRuntime:
    """``SWE-ReX`` ``AbstractRuntime`` implementation over a live ChronoVM microVM."""

    def __init__(self, vm_id: str, http: _EdgeHttp) -> None:
        self.vm_id = vm_id
        self._http = http
        self._sessions: dict[str, str] = {}
        self._closed = False

    async def is_alive(self, *, timeout: float | None = None) -> IsAliveResponse:
        if self._closed:
            return IsAliveResponse(is_alive=False, message="closed")
        try:
            res = await self.execute(Command(command="echo ALIVE", timeout=timeout or 15.0))
            return IsAliveResponse(is_alive=(res.exit_code == 0 and "ALIVE" in res.stdout))
        except Exception as exc:
            return IsAliveResponse(is_alive=False, message=str(exc))

    async def create_session(self, request: CreateBashSessionRequest) -> CreateBashSessionResponse:
        self._sessions[request.session] = "/"
        out = ""
        for src in request.startup_source:
            r = await self.execute(Command(command=f". {shlex.quote(src)}"))
            out += r.stdout
        return CreateBashSessionResponse(output=out)

    async def run_in_session(self, action: BashAction) -> BashObservation:
        cwd = self._sessions.get(action.session, "/")
        res = await self.execute(Command(command=action.command, cwd=cwd, timeout=action.timeout, merge_output_streams=True))
        return BashObservation(output=res.stdout, exit_code=res.exit_code)

    async def close_session(self, request: CloseBashSessionRequest) -> CloseBashSessionResponse:
        self._sessions.pop(request.session, None)
        return CloseBashSessionResponse(output="")

    async def execute(self, command: Command) -> CommandResponse:
        raw_cmd = command.command if isinstance(command.command, str) else shlex.join(command.command)
        env_prefix = " ".join(f"export {k}={shlex.quote(v)};" for k, v in (command.env or {}).items())
        body = f"{env_prefix} {raw_cmd}".strip() if env_prefix else raw_cmd
        if command.cwd:
            body = f"mkdir -p {shlex.quote(command.cwd)} && cd {shlex.quote(command.cwd)} && {body}"
        timeout_s = float(command.timeout or 60.0)
        wrapped = f"timeout -s KILL {max(1, int(round(timeout_s)))} sh -lc {shlex.quote(body)}"
        resp = await asyncio.to_thread(
            self._http.request,
            "POST",
            f"/edge/v1/sandboxes/{self.vm_id}/exec",
            {"command": wrapped},
            timeout_s=timeout_s + 15.0,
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
        if command.merge_output_streams and stderr_s:
            return CommandResponse(stdout=f"{stdout_s}{stderr_s}", stderr="", exit_code=rc)
        return CommandResponse(stdout=stdout_s, stderr=stderr_s, exit_code=rc)

    async def read_file(self, request: ReadFileRequest) -> ReadFileResponse:
        res = await self.execute(
            Command(command=f"if [ ! -f {shlex.quote(request.path)} ]; then exit 44; fi; base64 -w0 {shlex.quote(request.path)}")
        )
        if res.exit_code == 44:
            raise FileNotFoundError(request.path)
        if res.exit_code != 0:
            raise OSError(f"read_file({request.path}) failed: {res.stderr}")
        raw = base64.b64decode(res.stdout.strip())
        return ReadFileResponse(content=raw.decode(request.encoding, errors="replace"))

    async def write_file(self, request: WriteFileRequest) -> WriteFileResponse:
        b64 = base64.b64encode(request.content.encode(request.encoding)).decode("ascii")
        parent = posixpath.dirname(request.path) or "/"
        res = await self.execute(
            Command(
                command=(
                    f"mkdir -p {shlex.quote(parent)} && "
                    f"printf '%s' {shlex.quote(b64)} | base64 -d > {shlex.quote(request.path)}"
                )
            )
        )
        if res.exit_code != 0:
            raise OSError(f"write_file({request.path}) failed: {res.stderr}")
        return WriteFileResponse()

    async def upload(self, request: UploadRequest) -> UploadResponse:
        data = await asyncio.to_thread(Path(request.source_path).read_bytes)
        b64 = base64.b64encode(data).decode("ascii")
        parent = posixpath.dirname(request.target_path) or "/"
        res = await self.execute(
            Command(
                command=(
                    f"mkdir -p {shlex.quote(parent)} && "
                    f"printf '%s' {shlex.quote(b64)} | base64 -d > {shlex.quote(request.target_path)}"
                )
            )
        )
        if res.exit_code != 0:
            raise OSError(f"upload({request.target_path}) failed: {res.stderr}")
        return UploadResponse()

    async def close(self) -> CloseResponse:
        self._closed = True
        self._sessions.clear()
        return CloseResponse()


class ChronoVMDeployment:
    """``SWE-ReX`` ``AbstractDeployment`` backed by bare-metal Zen 5 KVM microVMs."""

    def __init__(
        self,
        *,
        image: str = "ubuntu-24.04",
        template: str | None = None,
        vcpus: int = 4,
        mem_mib: int = 4096,
        api_key: str | None = None,
        base_url: str | None = None,
        http: _EdgeHttp | None = None,
    ) -> None:
        self.image = image
        self.template = template
        self.vcpus = max(1, min(32, vcpus))
        self.mem_mib = max(256, min(65536, mem_mib))
        self._http = http or _EdgeHttp(api_key=api_key, base_url=base_url)
        self._runtime: ChronoVMRuntime | None = None
        self.vm_id: str | None = None

    @property
    def runtime(self) -> ChronoVMRuntime:
        if self._runtime is None:
            raise RuntimeError("ChronoVMDeployment has not been started; call await deployment.start() first")
        return self._runtime

    async def is_alive(self, *, timeout: float | None = None) -> IsAliveResponse:
        if self._runtime is None:
            return IsAliveResponse(is_alive=False, message="not started")
        return await self._runtime.is_alive(timeout=timeout)

    async def start(self) -> None:
        payload: dict[str, Any] = {"vcpus": self.vcpus, "mem_mib": self.mem_mib}
        if self.template:
            payload["template"] = self.template
        else:
            payload["image"] = self.image
        resp = await asyncio.to_thread(self._http.request, "POST", "/edge/v1/sandboxes", payload)
        vm_id = resp.get("vm_id") or resp.get("sandbox_id") or resp.get("id")
        if not isinstance(vm_id, str) or not vm_id:
            raise ChronoVMSwerexError(500, f"Missing vm_id in start response: {resp}")
        self.vm_id = vm_id
        self._runtime = ChronoVMRuntime(vm_id, self._http)

    async def checkpoint(self, name: str | None = None) -> str:
        if not self.vm_id:
            raise RuntimeError("Deployment not started")
        ckpt_name = (name or f"swerex-{self.vm_id}")[:64]
        resp = await asyncio.to_thread(
            self._http.request,
            "POST",
            f"/edge/v1/sandboxes/{self.vm_id}/checkpoint",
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

    async def stop(self) -> None:
        if self._runtime is not None:
            await self._runtime.close()
            self._runtime = None
        if not self.vm_id:
            return
        vm_id = self.vm_id
        self.vm_id = None
        try:
            await asyncio.to_thread(self._http.request, "DELETE", f"/edge/v1/sandboxes/{vm_id}", None, timeout_s=15.0)
        except ChronoVMSwerexError as exc:
            if exc.status != 404:
                raise


__all__ = [
    "BashAction",
    "BashObservation",
    "ChronoVMDeployment",
    "ChronoVMRuntime",
    "ChronoVMSwerexError",
    "CloseBashSessionRequest",
    "CloseBashSessionResponse",
    "CloseResponse",
    "Command",
    "CommandResponse",
    "CreateBashSessionRequest",
    "CreateBashSessionResponse",
    "IsAliveResponse",
    "ReadFileRequest",
    "ReadFileResponse",
    "UploadRequest",
    "UploadResponse",
    "WriteFileRequest",
    "WriteFileResponse",
]
