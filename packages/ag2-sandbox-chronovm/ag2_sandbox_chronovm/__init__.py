"""AG2 (AutoGen) ``SandboxBase``-compatible backend powered by ChronoVM KVM microVMs.

Matches ``ag2.tools.sandbox.base`` (``ExecResult``, ``SandboxLifecycle``,
``CommandSandbox``, ``FileSandbox``: ``workdir``, ``__aenter__``/``__aexit__``,
``aclose``, ``exec(argv, env=..., timeout=...)``, ``put_file``, ``get_file``,
``remove_file``) plus live Merkle CoW ``checkpoint()``/``fork()`` and ``$0/hr``
``pause()``/``resume()``. Zero mandatory runtime dependencies beyond Python 3.11+
stdlib.
"""

from __future__ import annotations

import asyncio
import base64
import json
import os
import posixpath
import re
import shlex
import urllib.error
import urllib.request
from dataclasses import dataclass
from pathlib import PurePosixPath
from typing import Any

_ENV_NAME = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*$")


@dataclass(slots=True)
class ExecResult:
    """Matches ``ag2.tools.sandbox.base.ExecResult``."""

    output: str
    exit_code: int


class ChronoVMAG2Error(RuntimeError):
    """Raised on HTTP or transport errors from ChronoVM Edge v1."""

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
                "https://chronovm.com/studio?tab=billing&mode=register&utm_source=ag2_sandbox_chronovm"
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
            "User-Agent": "ag2-sandbox-chronovm/0.1.0",
        }
        req = urllib.request.Request(url, data=body, headers=headers, method=method)
        try:
            with urllib.request.urlopen(req, timeout=timeout_s) as resp:
                raw = resp.read()
        except urllib.error.HTTPError as exc:
            detail = exc.read().decode("utf-8", errors="replace")
            raise ChronoVMAG2Error(exc.code, detail) from exc
        except urllib.error.URLError as exc:
            raise ChronoVMAG2Error(0, str(exc.reason)) from exc
        if not raw:
            return {}
        parsed = json.loads(raw.decode("utf-8"))
        return parsed if isinstance(parsed, dict) else {"data": parsed}


def check_env_names(env: dict[str, str] | None) -> None:
    """Validate that every key in ``env`` is a POSIX shell identifier."""
    for key in env or {}:
        if not _ENV_NAME.match(key):
            raise ValueError(f"Invalid environment variable name: {key!r}")


class ChronoVMSandbox:
    """AG2 ``SandboxBase``-compatible backend running in bare-metal AMD Zen 5 KVM microVMs."""

    def __init__(
        self,
        *,
        image: str = "ubuntu-24.04",
        template: str | None = None,
        vcpus: int = 4,
        mem_mib: int = 4096,
        timeout: int = 60,
        workdir: str = "/workspace",
        api_key: str | None = None,
        base_url: str | None = None,
        http: _EdgeHttp | None = None,
    ) -> None:
        if timeout < 1:
            raise ValueError("`timeout` must be >= 1 second.")
        self.image = image
        self.template = template
        self.vcpus = max(1, min(32, vcpus))
        self.mem_mib = max(256, min(65536, mem_mib))
        self._default_timeout = timeout
        self._workdir = PurePosixPath(workdir)
        self._http = http or _EdgeHttp(api_key=api_key, base_url=base_url)
        self.vm_id: str | None = None
        self._lock: asyncio.Lock | None = None

    @property
    def workdir(self) -> PurePosixPath:
        return self._workdir

    def _resolve_relative(self, path: PurePosixPath) -> PurePosixPath:
        if path.is_absolute():
            raise ValueError(f"Sandbox file path must be relative to workdir: {path}")
        norm = PurePosixPath(posixpath.normpath(str(self._workdir / path)))
        try:
            norm.relative_to(self._workdir)
        except ValueError as exc:
            raise ValueError(f"Path escapes sandbox workdir: {path}") from exc
        return norm

    async def _ensure_vm(self) -> str:
        if self.vm_id is not None:
            return self.vm_id
        if self._lock is None:
            self._lock = asyncio.Lock()
        async with self._lock:
            if self.vm_id is not None:
                return self.vm_id
            payload: dict[str, Any] = {"vcpus": self.vcpus, "mem_mib": self.mem_mib}
            if self.template:
                payload["template"] = self.template
            else:
                payload["image"] = self.image
            resp = await asyncio.to_thread(self._http.request, "POST", "/edge/v1/sandboxes", payload)
            vm_id = str(resp.get("vm_id") or resp.get("id") or "")
            if not vm_id:
                raise ChronoVMAG2Error(500, f"missing vm_id in response: {resp}")
            self.vm_id = vm_id
            await asyncio.to_thread(
                self._http.request,
                "POST",
                f"/edge/v1/sandboxes/{vm_id}/exec",
                {"command": f"mkdir -p {shlex.quote(str(self._workdir))}"},
            )
            return vm_id

    async def __aenter__(self) -> ChronoVMSandbox:
        await self._ensure_vm()
        return self

    async def __aexit__(self, *exc: object) -> None:
        await self.aclose()

    async def aclose(self) -> None:
        """Destroy the microVM (idempotent)."""
        if self.vm_id is None:
            return
        vm_id = self.vm_id
        self.vm_id = None
        await asyncio.to_thread(self._http.request, "DELETE", f"/edge/v1/sandboxes/{vm_id}")

    async def exec(
        self,
        argv: list[str],
        *,
        env: dict[str, str] | None = None,
        timeout: float | None = None,
    ) -> ExecResult:
        """Execute ``argv`` inside the microVM with per-call ``env`` and timeout."""
        if not argv:
            raise ValueError("argv must not be empty.")
        check_env_names(env)
        vm_id = await self._ensure_vm()
        eff_timeout = float(timeout if timeout is not None else self._default_timeout)
        exports = " ".join(f"export {k}={shlex.quote(v)};" for k, v in (env or {}).items())
        quoted_argv = shlex.join(argv)
        cmd = f"cd {shlex.quote(str(self._workdir))} || exit $?\n"
        cmd += f"{exports} {quoted_argv}".strip() if exports else quoted_argv
        try:
            resp = await asyncio.to_thread(
                self._http.request,
                "POST",
                f"/edge/v1/sandboxes/{vm_id}/exec",
                {"command": cmd, "timeout_secs": max(1, int(eff_timeout))},
                timeout_s=max(5.0, eff_timeout + 5.0),
            )
        except ChronoVMAG2Error as exc:
            if exc.status in (408, 504) or "timed out" in exc.message.lower():
                return ExecResult(output=exc.message, exit_code=124)
            raise
        raw_daemon = resp.get("daemon")
        d: dict[str, Any] = raw_daemon if isinstance(raw_daemon, dict) else resp
        stdout = str(d.get("clean_stdout") or d.get("stdout") or "")
        stderr = str(d.get("stderr") or "")
        combined = f"{stdout}{stderr}" if (stdout and stderr) else (stdout or stderr)
        return ExecResult(output=combined, exit_code=int(d.get("exit_code", 0)))

    async def put_file(self, path: PurePosixPath, content: bytes) -> None:
        """Atomically write ``content`` to a workdir-relative ``path``."""
        target = self._resolve_relative(path)
        parent = str(target.parent)
        b64 = base64.b64encode(content).decode("ascii")
        cmd = (
            f"mkdir -p {shlex.quote(parent)} && "
            f"tmp=$(mktemp {shlex.quote(parent + '/.ag2-tmp.XXXXXX')}) && "
            f"trap 'rm -f -- \"$tmp\"' EXIT && "
            f"printf '%s' {shlex.quote(b64)} | base64 -d > \"$tmp\" && "
            f"mv -f -- \"$tmp\" {shlex.quote(str(target))}"
        )
        res = await self.exec(["sh", "-c", cmd])
        if res.exit_code != 0:
            raise ChronoVMAG2Error(500, f"put_file({path}) failed: {res.output}")

    async def get_file(self, path: PurePosixPath) -> bytes:
        """Read bytes from a workdir-relative ``path``."""
        target = self._resolve_relative(path)
        res = await self.exec(["sh", "-c", f"base64 < {shlex.quote(str(target))}"])
        if res.exit_code != 0:
            raise FileNotFoundError(f"Sandbox file not found: {path}")
        cleaned = "".join(res.output.split())
        return base64.b64decode(cleaned.encode("ascii"))

    async def remove_file(self, path: PurePosixPath) -> None:
        """Remove a workdir-relative ``path``."""
        target = self._resolve_relative(path)
        res = await self.exec(["rm", "-f", "--", str(target)])
        if res.exit_code != 0:
            raise ChronoVMAG2Error(500, f"remove_file({path}) failed: {res.output}")

    async def checkpoint(self, name: str = "ag2-ckpt") -> str:
        """Create a live Merkle CoW checkpoint for parallel multi-agent branches."""
        vm_id = await self._ensure_vm()
        resp = await asyncio.to_thread(
            self._http.request, "POST", f"/edge/v1/sandboxes/{vm_id}/checkpoint", {"name": name}
        )
        raw_daemon = resp.get("daemon")
        d: dict[str, Any] = raw_daemon if isinstance(raw_daemon, dict) else {}
        ckpt = str(resp.get("checkpoint_id") or resp.get("ckpt_id") or d.get("checkpoint_id") or d.get("ckpt_id") or "")
        if not ckpt:
            raise ChronoVMAG2Error(500, f"missing checkpoint_id in response: {resp}")
        return ckpt

    async def fork(self, checkpoint_id: str) -> ChronoVMSandbox:
        """Spawn an isolated CoW child sandbox from ``checkpoint_id``."""
        child = ChronoVMSandbox(
            template=checkpoint_id,
            vcpus=self.vcpus,
            mem_mib=self.mem_mib,
            timeout=self._default_timeout,
            workdir=str(self._workdir),
            http=self._http,
        )
        await child._ensure_vm()
        return child

    async def pause(self) -> None:
        """Pause the microVM at $0/hr compute via ChronoVM ``/sleep``."""
        vm_id = await self._ensure_vm()
        await asyncio.to_thread(self._http.request, "POST", f"/edge/v1/sandboxes/{vm_id}/sleep", {})

    async def resume(self) -> None:
        """Wake a paused microVM with RAM & workspace intact via ``/wake``."""
        vm_id = await self._ensure_vm()
        await asyncio.to_thread(self._http.request, "POST", f"/edge/v1/sandboxes/{vm_id}/wake", {})


__all__ = [
    "ChronoVMAG2Error",
    "ChronoVMSandbox",
    "ExecResult",
    "check_env_names",
]
