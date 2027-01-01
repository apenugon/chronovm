"""Hugging Face ``Repo2RLEnv`` ``RemoteWorker`` backed by ChronoVM bare-metal KVM microVMs.

Matches ``repo2rlenv.execution.base.RemoteWorker`` (``id``, ``exec``, ``upload``,
``download``, ``terminate``) plus ``create(spec)``, ``connect(worker_id)``, and
live Merkle CoW ``snapshot()`` with zero mandatory runtime dependencies beyond
Python 3.11+ stdlib.
"""

from __future__ import annotations

import base64
import json
import os
import posixpath
import shlex
import urllib.error
import urllib.request
from dataclasses import dataclass
from pathlib import Path
from typing import Any


@dataclass(frozen=True)
class CommandResult:
    """Matches ``repo2rlenv.execution.base.CommandResult``."""

    returncode: int
    stdout: str
    stderr: str = ""

    def checked(self, context: str) -> CommandResult:
        if self.returncode:
            raise RemoteCommandError(context, self)
        return self


class RemoteCommandError(RuntimeError):
    """Matches ``repo2rlenv.execution.base.RemoteCommandError`` (redacts command output)."""

    def __init__(self, context: str, result: CommandResult) -> None:
        super().__init__(f"{context} failed with exit code {result.returncode}")
        self.result = result


@dataclass(frozen=True)
class WorkerSpec:
    """Lightweight structural match for ``repo2rlenv.execution.base.WorkerSpec``."""

    name: str = "chronovm-worker"
    provider: str = "chronovm"
    cpus: int = 4
    memory_mb: int = 4096
    disk_gb: int = 10
    timeout_sec: int = 3600
    image: str | None = None
    snapshot_id: str | None = None


class ChronoVMAPIError(RuntimeError):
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
                "https://chronovm.com/studio?tab=billing&mode=register&utm_source=repo2rlenv_chronovm"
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
            "User-Agent": "repo2rlenv-chronovm/0.1.0",
        }
        req = urllib.request.Request(url, data=body, headers=headers, method=method)
        try:
            with urllib.request.urlopen(req, timeout=timeout_s) as resp:
                raw = resp.read()
        except urllib.error.HTTPError as exc:
            detail = exc.read().decode("utf-8", errors="replace")
            raise ChronoVMAPIError(exc.code, detail) from exc
        except urllib.error.URLError as exc:
            raise ChronoVMAPIError(0, str(exc.reason)) from exc
        if not raw:
            return {}
        parsed = json.loads(raw.decode("utf-8"))
        return parsed if isinstance(parsed, dict) else {"data": parsed}


class ChronoVMWorker:
    """``Repo2RLEnv`` ``RemoteWorker`` backed by bare-metal AMD Zen 5 Linux 6.12 KVM microVMs."""

    def __init__(self, vm_id: str, http: _EdgeHttp) -> None:
        self.id: str = vm_id
        self._http = http
        self._terminated = False

    @classmethod
    def create(
        cls,
        spec: Any,
        *,
        api_key: str | None = None,
        base_url: str | None = None,
        http: _EdgeHttp | None = None,
    ) -> ChronoVMWorker:
        client = http or _EdgeHttp(api_key=api_key, base_url=base_url)
        cpus = max(1, min(32, int(getattr(spec, "cpus", 4) or 4)))
        mem_mb = max(256, min(65536, int(getattr(spec, "memory_mb", 4096) or 4096)))
        snap_id = getattr(spec, "snapshot_id", None)
        image = getattr(spec, "image", None) or "ubuntu-24.04"
        payload: dict[str, Any] = {"vcpus": cpus, "mem_mib": mem_mb}
        if isinstance(snap_id, str) and snap_id:
            payload["template"] = snap_id
        else:
            payload["image"] = str(image)
        resp = client.request("POST", "/edge/v1/sandboxes", payload, timeout_s=60.0)
        vm_id = resp.get("vm_id") or resp.get("sandbox_id") or resp.get("id")
        if not isinstance(vm_id, str) or not vm_id:
            raise ChronoVMAPIError(500, f"Missing vm_id in create response: {resp}")
        return cls(vm_id, client)

    @classmethod
    def connect(
        cls,
        worker_id: str,
        *,
        api_key: str | None = None,
        base_url: str | None = None,
        http: _EdgeHttp | None = None,
    ) -> ChronoVMWorker:
        client = http or _EdgeHttp(api_key=api_key, base_url=base_url)
        client.request("GET", f"/edge/v1/sandboxes/{worker_id}", timeout_s=30.0)
        return cls(worker_id, client)

    def exec(
        self,
        argv: list[str],
        *,
        timeout: int = 600,
        env: dict[str, str] | None = None,
    ) -> CommandResult:
        if not argv or timeout <= 0:
            raise ValueError("Remote execution needs an argv and positive timeout")
        env_prefix = " ".join(f"export {k}={shlex.quote(v)};" for k, v in (env or {}).items())
        joined = shlex.join(argv)
        body_cmd = f"{env_prefix} {joined}".strip() if env_prefix else joined
        cmd = f"timeout -s KILL {int(timeout)} sh -lc {shlex.quote(body_cmd)}"
        resp = self._http.request(
            "POST",
            f"/edge/v1/sandboxes/{self.id}/exec",
            {"command": cmd},
            timeout_s=float(timeout) + 15.0,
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
        return CommandResult(returncode=rc, stdout=stdout_s, stderr=stderr_s)

    def upload(self, local: Path, remote: str) -> None:
        if not local.is_file() or local.is_symlink():
            raise ValueError("Upload requires a regular local file")
        b64 = base64.b64encode(local.read_bytes()).decode("ascii")
        parent = posixpath.dirname(remote) or "/"
        res = self.exec(
            [
                "sh",
                "-c",
                f"mkdir -p {shlex.quote(parent)} && printf '%s' {shlex.quote(b64)} | base64 -d > {shlex.quote(remote)}",
            ]
        )
        res.checked(f"upload({remote})")

    def download(self, remote: str, local: Path) -> None:
        res = self.exec(
            [
                "sh",
                "-c",
                f"if [ ! -f {shlex.quote(remote)} ]; then exit 44; fi; base64 -w0 {shlex.quote(remote)}",
            ]
        )
        if res.returncode == 44:
            raise FileNotFoundError(remote)
        res.checked(f"download({remote})")
        local.parent.mkdir(parents=True, exist_ok=True)
        local.write_bytes(base64.b64decode(res.stdout.strip()))

    def snapshot(self, name: str | None = None) -> str:
        """Capture a live Merkle CoW snapshot reusable via ``WorkerSpec(snapshot_id=...)``."""
        ckpt_name = (name or f"r2rl-{self.id}")[:64]
        resp = self._http.request(
            "POST",
            f"/edge/v1/sandboxes/{self.id}/checkpoint",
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

    def terminate(self) -> None:
        if self._terminated:
            return
        self._terminated = True
        try:
            self._http.request("DELETE", f"/edge/v1/sandboxes/{self.id}", timeout_s=15.0)
        except ChronoVMAPIError as exc:
            if exc.status != 404:
                raise


__all__ = [
    "ChronoVMAPIError",
    "ChronoVMWorker",
    "CommandResult",
    "RemoteCommandError",
    "WorkerSpec",
]
