"""``harbor-framework/harbor`` (Terminal-Bench) ``BaseEnvironment`` backed by ChronoVM.

Matches ``harbor.environments.base.BaseEnvironment`` (``type``, ``start``,
``stop``, ``exec``, ``upload_file``, ``download_file``, ``upload_dir``,
``download_dir``, ``is_dir``, ``is_file``) plus live Merkle CoW ``checkpoint()``
and ``$0/hr`` ``stop(delete=False)`` preserve via ``/sleep``. Zero mandatory
runtime dependencies beyond Python 3.11+ stdlib.
"""

from __future__ import annotations

import asyncio
import base64
import io
import json
import os
import posixpath
import shlex
import tarfile
import urllib.error
import urllib.request
from dataclasses import dataclass
from pathlib import Path
from typing import Any


@dataclass(frozen=True)
class ExecResult:
    """Matches ``harbor.environments.base.ExecResult``."""

    stdout: str | None = None
    stderr: str | None = None
    return_code: int = 0


class ChronoVMHarborError(RuntimeError):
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
                "https://chronovm.com/studio?tab=billing&mode=register&utm_source=harbor_chronovm"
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
            "User-Agent": "harbor-chronovm/0.1.0",
        }
        req = urllib.request.Request(url, data=body, headers=headers, method=method)
        try:
            with urllib.request.urlopen(req, timeout=timeout_s) as resp:
                raw = resp.read()
        except urllib.error.HTTPError as exc:
            detail = exc.read().decode("utf-8", errors="replace")
            raise ChronoVMHarborError(exc.code, detail) from exc
        except urllib.error.URLError as exc:
            raise ChronoVMHarborError(0, str(exc.reason)) from exc
        if not raw:
            return {}
        parsed = json.loads(raw.decode("utf-8"))
        return parsed if isinstance(parsed, dict) else {"data": parsed}


class ChronoVMEnvironment:
    """Harbor ``BaseEnvironment`` backed by bare-metal AMD Zen 5 Linux 6.12 KVM microVMs."""

    def __init__(
        self,
        *,
        image: str = "ubuntu-24.04",
        template: str | None = None,
        vcpus: int = 4,
        memory_mb: int = 4096,
        workdir: str = "/app",
        api_key: str | None = None,
        base_url: str | None = None,
        http: _EdgeHttp | None = None,
    ) -> None:
        self.image = image
        self.template = template
        self.vcpus = max(1, min(32, vcpus))
        self.memory_mb = max(256, min(65536, memory_mb))
        self.workdir = workdir
        self._http = http or _EdgeHttp(api_key=api_key, base_url=base_url)
        self.vm_id: str | None = None

    @staticmethod
    def type() -> str:
        return "chronovm"

    async def start(self, force_build: bool = False) -> None:
        _ = force_build
        payload: dict[str, Any] = {"vcpus": self.vcpus, "mem_mib": self.memory_mb}
        if self.template:
            payload["template"] = self.template
        else:
            payload["image"] = self.image
        resp = await asyncio.to_thread(self._http.request, "POST", "/edge/v1/sandboxes", payload)
        vm_id = resp.get("vm_id") or resp.get("sandbox_id") or resp.get("id")
        if not isinstance(vm_id, str) or not vm_id:
            raise ChronoVMHarborError(500, f"Missing vm_id in start response: {resp}")
        self.vm_id = vm_id

    async def stop(self, delete: bool = True) -> None:
        if not self.vm_id:
            return
        vm_id = self.vm_id
        if not delete:
            await asyncio.to_thread(self._http.request, "POST", f"/edge/v1/sandboxes/{vm_id}/sleep", {})
            return
        self.vm_id = None
        try:
            await asyncio.to_thread(self._http.request, "DELETE", f"/edge/v1/sandboxes/{vm_id}", None, timeout_s=15.0)
        except ChronoVMHarborError as exc:
            if exc.status != 404:
                raise

    async def exec(
        self,
        command: str,
        cwd: str | None = None,
        env: dict[str, str] | None = None,
        timeout_sec: int | None = None,
    ) -> ExecResult:
        if not self.vm_id:
            raise RuntimeError("ChronoVMEnvironment is not started; call await env.start() first")
        eff_cwd = cwd or self.workdir
        env_prefix = " ".join(f"export {k}={shlex.quote(v)};" for k, v in (env or {}).items())
        body = f"{env_prefix} {command}".strip() if env_prefix else command
        timeout_s = max(1, int(timeout_sec or 120))
        wrapped = (
            f"mkdir -p {shlex.quote(eff_cwd)} && cd {shlex.quote(eff_cwd)} && "
            f"timeout -s KILL {timeout_s} sh -lc {shlex.quote(body)}"
        )
        resp = await asyncio.to_thread(
            self._http.request,
            "POST",
            f"/edge/v1/sandboxes/{self.vm_id}/exec",
            {"command": wrapped},
            timeout_s=float(timeout_s) + 15.0,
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
        return ExecResult(stdout=stdout_s, stderr=stderr_s, return_code=rc)

    async def upload_file(self, source_path: Path | str, target_path: str) -> None:
        data = await asyncio.to_thread(Path(source_path).read_bytes)
        b64 = base64.b64encode(data).decode("ascii")
        parent = posixpath.dirname(target_path) or "/"
        res = await self.exec(
            f"mkdir -p {shlex.quote(parent)} && printf '%s' {shlex.quote(b64)} | base64 -d > {shlex.quote(target_path)}",
            cwd="/",
        )
        if res.return_code != 0:
            raise OSError(f"upload_file({target_path}) failed: {res.stderr}")

    async def download_file(self, source_path: str, target_path: Path | str) -> None:
        res = await self.exec(
            f"if [ ! -f {shlex.quote(source_path)} ]; then exit 44; fi; base64 -w0 {shlex.quote(source_path)}",
            cwd="/",
        )
        if res.return_code == 44:
            raise FileNotFoundError(source_path)
        if res.return_code != 0:
            raise OSError(f"download_file({source_path}) failed: {res.stderr}")
        out_path = Path(target_path)
        out_path.parent.mkdir(parents=True, exist_ok=True)
        await asyncio.to_thread(out_path.write_bytes, base64.b64decode((res.stdout or "").strip()))

    async def upload_dir(self, source_dir: Path | str, target_dir: str) -> None:
        src = Path(source_dir)
        buf = io.BytesIO()
        with tarfile.open(fileobj=buf, mode="w:gz") as tf:
            for item in src.rglob("*"):
                tf.add(item, arcname=item.relative_to(src).as_posix())
        b64 = base64.b64encode(buf.getvalue()).decode("ascii")
        res = await self.exec(
            f"mkdir -p {shlex.quote(target_dir)} && printf '%s' {shlex.quote(b64)} | base64 -d | tar -xzf - -C {shlex.quote(target_dir)}",
            cwd="/",
        )
        if res.return_code != 0:
            raise OSError(f"upload_dir({target_dir}) failed: {res.stderr}")

    async def download_dir(self, source_dir: str, target_dir: Path | str) -> None:
        res = await self.exec(
            f"if [ ! -d {shlex.quote(source_dir)} ]; then exit 44; fi; tar -czf - -C {shlex.quote(source_dir)} . | base64 -w0",
            cwd="/",
        )
        if res.return_code == 44:
            raise FileNotFoundError(source_dir)
        if res.return_code != 0:
            raise OSError(f"download_dir({source_dir}) failed: {res.stderr}")
        dst = Path(target_dir)
        dst.mkdir(parents=True, exist_ok=True)
        raw = base64.b64decode((res.stdout or "").strip())
        with tarfile.open(fileobj=io.BytesIO(raw), mode="r:gz") as tf:
            tf.extractall(dst, filter="data")

    async def is_dir(self, path: str) -> bool:
        res = await self.exec(f"test -d {shlex.quote(path)}", cwd="/")
        return res.return_code == 0

    async def is_file(self, path: str) -> bool:
        res = await self.exec(f"test -f {shlex.quote(path)}", cwd="/")
        return res.return_code == 0

    async def checkpoint(self, name: str | None = None) -> str:
        if not self.vm_id:
            raise RuntimeError("ChronoVMEnvironment is not started")
        ckpt_name = (name or f"harbor-{self.vm_id}")[:64]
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


__all__ = [
    "ChronoVMEnvironment",
    "ChronoVMHarborError",
    "ExecResult",
]
