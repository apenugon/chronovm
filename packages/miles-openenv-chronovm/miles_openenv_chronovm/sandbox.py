"""ChronoVM materialization of Miles OpenEnv / Terminal-Bench-2 per-task sandboxes.

Mirrors ``examples/experimental/openenv/tb2_sandbox_e2b.py``:
  - ``template_alias(task_id, recipe_commands)`` computes a deterministic digest
    alias so recipe edits automatically re-bake without stale checkpoints.
  - ``ensure_task_template(...)`` runs setup commands once inside a bare-metal
    Linux 6.12 KVM microVM, captures a live Merkle CoW checkpoint, and deletes
    the builder VM.
  - ``create_task_sandbox(...)`` forks an isolated per-episode microVM from that
    Merkle checkpoint (~11 ms vs ~60 s container rebuilds), arms an
    ``auto_sleep_secs`` dead-man's switch, and exposes ``exec()``,
    ``preview_url(port)``, and ``kill()``.
  - Reads ``CHRONOVM_API_KEY`` or ``CHRONOVM_API_KEY_FILE`` per Miles conventions.
"""

from __future__ import annotations

import hashlib
import json
import os
import re
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Callable, Dict, Optional, Sequence, Tuple


TransportFn = Callable[[str, str, Optional[Dict[str, Any]], float], Dict[str, Any]]


def resolve_chronovm_api_key(api_key: Optional[str] = None) -> str:
    """Resolve ``CHRONOVM_API_KEY`` or ``CHRONOVM_API_KEY_FILE``."""
    if api_key and api_key.strip():
        return api_key.strip()
    env_key = os.environ.get("CHRONOVM_API_KEY", "").strip()
    if env_key:
        return env_key
    key_file = os.environ.get("CHRONOVM_API_KEY_FILE", "").strip()
    if key_file:
        text = Path(key_file).read_text(encoding="utf-8").strip()
        for line in text.splitlines():
            line = line.strip()
            if not line or line.startswith("#"):
                continue
            if line.startswith("CHRONOVM_API_KEY="):
                return line.split("=", 1)[1].strip().strip("\"'")
            return line
    raise RuntimeError(
        "CHRONOVM_API_KEY or CHRONOVM_API_KEY_FILE is required "
        "(free $5 starter credit at https://chronovm.com/studio?tab=billing&mode=register)"
    )


def template_alias(task_id: str, recipe_commands: Sequence[str], image: str = "base") -> str:
    """Deterministic alias derived from task ID, base image, and recipe digest."""
    h = hashlib.sha256()
    h.update(image.encode("utf-8"))
    for cmd in recipe_commands:
        h.update(b"\x00")
        h.update(cmd.encode("utf-8"))
    slug = re.sub(r"[^a-zA-Z0-9_-]+", "-", task_id).strip("-")[:28] or "task"
    return f"tb2-{slug}-{h.hexdigest()[:10]}"


@dataclass
class ExecResult:
    exit_code: int
    stdout: str
    stderr: str


class ChronoVMTaskSandbox:
    """Per-episode isolated Linux 6.12 KVM microVM sandbox handle."""

    def __init__(
        self,
        vm_id: str,
        provider: "ChronoVMMilesProvider",
        base_url: str,
    ) -> None:
        self.vm_id = vm_id
        self._provider = provider
        self.base_url = base_url
        self._closed = False

    def exec(self, command: str, timeout_secs: int = 120) -> ExecResult:
        return self._provider.exec_in_sandbox(self.vm_id, command, timeout_secs=timeout_secs)

    def preview_url(self, port: int = 8000, ttl_secs: int = 3600) -> str:
        return self._provider.mint_preview_url(self.vm_id, port=port, ttl_secs=ttl_secs)

    def kill(self) -> None:
        if not self._closed:
            self._closed = True
            self._provider.delete_sandbox(self.vm_id)

    def __enter__(self) -> "ChronoVMTaskSandbox":
        return self

    def __exit__(self, _exc_type: Any, _exc: Any, _tb: Any) -> None:
        self.kill()


class ChronoVMMilesProvider:
    """Miles OpenEnv / TB2 provider using ChronoVM Merkle CoW checkpoints."""

    def __init__(
        self,
        api_key: Optional[str] = None,
        base_url: Optional[str] = None,
        transport: Optional[TransportFn] = None,
    ) -> None:
        self._api_key = resolve_chronovm_api_key(api_key) if transport is None else (api_key or "test-key")
        self._base_url = (
            base_url or os.environ.get("CHRONOVM_BASE_URL") or "https://chronovm.com"
        ).rstrip("/")
        self._transport: TransportFn = transport or self._http_call
        self._template_cache: Dict[str, str] = {}

    def _http_call(
        self,
        method: str,
        path: str,
        payload: Optional[Dict[str, Any]],
        timeout_s: float,
    ) -> Dict[str, Any]:
        url = f"{self._base_url}{path}"
        headers: Dict[str, str] = {
            "Authorization": f"Bearer {self._api_key}",
            "Accept": "application/json",
            "User-Agent": "miles-openenv-chronovm/0.1.0",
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
            body = exc.read().decode("utf-8", errors="replace")
            raise RuntimeError(f"ChronoVM HTTP {exc.code} on {method} {path}: {body}") from exc
        if not raw.strip():
            return {"ok": True}
        parsed = json.loads(raw)
        return parsed if isinstance(parsed, dict) else {"ok": True, "data": parsed}

    def exec_in_sandbox(
        self,
        vm_id: str,
        command: str,
        timeout_secs: int = 120,
    ) -> ExecResult:
        bounded = max(1, min(600, int(timeout_secs)))
        res = self._transport(
            "POST",
            f"/edge/v1/sandboxes/{urllib.parse.quote(vm_id, safe='')}/exec",
            {"command": command, "timeout_secs": bounded},
            float(bounded) + 15.0,
        )
        daemon = res.get("daemon")
        d: Dict[str, Any] = daemon if isinstance(daemon, dict) else {}
        stdout = str(d.get("clean_stdout") or res.get("clean_stdout") or d.get("stdout") or res.get("stdout") or "")
        stderr = str(d.get("stderr") or res.get("stderr") or "")
        raw_code = d.get("exit_code", res.get("exit_code", 0))
        exit_code = int(raw_code) if isinstance(raw_code, (int, float)) else 0
        return ExecResult(exit_code=exit_code, stdout=stdout, stderr=stderr)

    def mint_preview_url(self, vm_id: str, port: int = 8000, ttl_secs: int = 3600) -> str:
        res = self._transport(
            "POST",
            f"/edge/v1/sandboxes/{urllib.parse.quote(vm_id, safe='')}/preview",
            {"port": int(port), "ttl_secs": max(60, min(86400, int(ttl_secs)))},
            30.0,
        )
        url = res.get("preview_url") or res.get("url")
        if isinstance(url, str) and url:
            return url
        return f"{self._base_url}/edge/app/{int(port)}-{vm_id}/"

    def delete_sandbox(self, vm_id: str) -> None:
        self._transport(
            "DELETE",
            f"/edge/v1/sandboxes/{urllib.parse.quote(vm_id, safe='')}",
            None,
            30.0,
        )

    def ensure_task_template(
        self,
        task_id: str,
        recipe_commands: Sequence[str],
        *,
        base_template: str = "base",
        image: Optional[str] = None,
        vcpus: int = 2,
        mem_mib: int = 2048,
    ) -> str:
        """Bake a per-task Merkle CoW checkpoint once and cache its checkpoint ID."""
        alias = template_alias(task_id, recipe_commands, image=image or base_template)
        if alias in self._template_cache:
            return self._template_cache[alias]

        payload: Dict[str, Any] = {
            "template": base_template,
            "vcpus": max(1, min(32, int(vcpus))),
            "mem_mib": max(256, min(16384, int(mem_mib))),
        }
        if image:
            payload["image"] = image

        created = self._transport("POST", "/edge/v1/sandboxes", payload, 120.0)
        builder_id = created.get("vm_id") or created.get("sandbox_id") or created.get("id")
        if not isinstance(builder_id, str) or not builder_id:
            raise RuntimeError(f"ChronoVM builder create missing vm_id: {created}")

        try:
            for cmd in recipe_commands:
                r = self.exec_in_sandbox(builder_id, cmd, timeout_secs=300)
                if r.exit_code != 0:
                    raise RuntimeError(
                        f"Recipe command failed (exit {r.exit_code}) in {builder_id}: {r.stderr or r.stdout}"
                    )
            snap = self._transport(
                "POST",
                f"/edge/v1/sandboxes/{urllib.parse.quote(builder_id, safe='')}/checkpoint",
                {"name": alias},
                60.0,
            )
            daemon = snap.get("daemon")
            d: Dict[str, Any] = daemon if isinstance(daemon, dict) else {}
            ckpt_id = (
                snap.get("checkpoint_id")
                or snap.get("ckpt_id")
                or d.get("checkpoint_id")
                or d.get("ckpt_id")
                or d.get("ckpt")
            )
            if not isinstance(ckpt_id, str) or not ckpt_id:
                raise RuntimeError(f"ChronoVM checkpoint missing id: {snap}")
            self._template_cache[alias] = ckpt_id
            return ckpt_id
        finally:
            self.delete_sandbox(builder_id)

    def create_task_sandbox(
        self,
        template_id: str,
        *,
        vcpus: int = 2,
        mem_mib: int = 2048,
        ttl_secs: int = 1200,
        port: int = 8000,
    ) -> Tuple[ChronoVMTaskSandbox, str]:
        """Fork an isolated per-episode microVM from a Merkle template checkpoint."""
        created = self._transport(
            "POST",
            "/edge/v1/sandboxes",
            {
                "template": template_id,
                "vcpus": max(1, min(32, int(vcpus))),
                "mem_mib": max(256, min(16384, int(mem_mib))),
                "auto_sleep_secs": max(60, min(86400, int(ttl_secs))),
            },
            60.0,
        )
        vm_id = created.get("vm_id") or created.get("sandbox_id") or created.get("id")
        if not isinstance(vm_id, str) or not vm_id:
            raise RuntimeError(f"ChronoVM episode fork missing vm_id: {created}")
        base_url = f"{self._base_url}/edge/app/{int(port)}-{vm_id}/"
        return ChronoVMTaskSandbox(vm_id=vm_id, provider=self, base_url=base_url), base_url
