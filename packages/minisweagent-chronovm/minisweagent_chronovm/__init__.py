"""``SWE-agent/mini-swe-agent`` Environment backed by ChronoVM bare-metal KVM microVMs.

Works immediately with ``mini-swe-agent`` via dotted ``environment_class``:

.. code-block:: yaml

    environment:
      environment_class: minisweagent_chronovm.ChronoVMEnvironment
      image: ubuntu-24.04
      vcpus: 4
      mem_mib: 4096

Zero mandatory third-party dependencies beyond Python 3.11+ stdlib.
"""

from __future__ import annotations

import json
import os
import shlex
import urllib.error
import urllib.request
from dataclasses import asdict, dataclass, field
from typing import Any, NotRequired, TypedDict


class ExecutionResult(TypedDict):
    """Matches ``mini-swe-agent``'s ``ExecutionResult`` contract."""

    output: str
    returncode: int
    exception_info: str
    extra: NotRequired[dict[str, Any]]


@dataclass
class ChronoVMEnvironmentConfig:
    """Configuration for ``ChronoVMEnvironment`` (mirrors ``ContreeEnvironmentConfig``)."""

    image: str = "ubuntu-24.04"
    template: str | None = None
    vcpus: int = 4
    mem_mib: int = 2048
    cwd: str = "/workspace"
    cwd_auto_create: bool = True
    env: dict[str, str] = field(default_factory=dict)
    forward_env: list[str] = field(default_factory=list)
    timeout: int = 60
    api_key: str | None = None
    base_url: str | None = None


class ChronoVMClientError(RuntimeError):
    """Raised when the ChronoVM Edge API returns an HTTP or transport error."""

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
                "https://chronovm.com/studio?tab=billing&mode=register&utm_source=minisweagent_chronovm"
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
            "User-Agent": "minisweagent-chronovm/0.1.0",
        }
        req = urllib.request.Request(url, data=body, headers=headers, method=method)
        try:
            with urllib.request.urlopen(req, timeout=timeout_s) as resp:
                raw = resp.read()
        except urllib.error.HTTPError as exc:
            detail = exc.read().decode("utf-8", errors="replace")
            raise ChronoVMClientError(exc.code, detail) from exc
        except urllib.error.URLError as exc:
            raise ChronoVMClientError(0, str(exc.reason)) from exc
        if not raw:
            return {}
        parsed = json.loads(raw.decode("utf-8"))
        return parsed if isinstance(parsed, dict) else {"data": parsed}


class ChronoVMEnvironment:
    """``SWE-agent/mini-swe-agent`` Environment backed by bare-metal Zen 5 KVM microVMs."""

    def __init__(
        self,
        *,
        config_class: type[ChronoVMEnvironmentConfig] = ChronoVMEnvironmentConfig,
        http_client: _EdgeHttp | None = None,
        **kwargs: Any,
    ) -> None:
        self.config: ChronoVMEnvironmentConfig = config_class(**kwargs)
        self._http = http_client or _EdgeHttp(
            api_key=self.config.api_key,
            base_url=self.config.base_url,
        )
        self.vm_id: str | None = None
        self._start_sandbox()
        if self.config.cwd_auto_create and self.config.cwd and self.config.cwd != "/":
            self.execute({"command": f"mkdir -p {shlex.quote(self.config.cwd)}"}, cwd="/")

    def _start_sandbox(self) -> str:
        payload: dict[str, Any] = {
            "vcpus": max(1, min(32, int(self.config.vcpus))),
            "mem_mib": max(256, min(65536, int(self.config.mem_mib))),
        }
        if self.config.template:
            payload["template"] = self.config.template
        else:
            payload["image"] = self.config.image
        resp = self._http.request("POST", "/edge/v1/sandboxes", payload, timeout_s=60.0)
        vm_id = resp.get("vm_id") or resp.get("sandbox_id") or resp.get("id")
        if not isinstance(vm_id, str) or not vm_id:
            raise ChronoVMClientError(500, f"Missing vm_id in create response: {resp}")
        self.vm_id = vm_id
        return vm_id

    def execute(
        self,
        action: dict[str, Any] | str,
        cwd: str = "",
        *,
        timeout: int | None = None,
    ) -> ExecutionResult:
        """Execute a bash command inside the ChronoVM microVM."""
        if not self.vm_id:
            self._start_sandbox()
        assert self.vm_id is not None

        command = str(action.get("command", "")) if isinstance(action, dict) else str(action)
        eff_cwd = cwd or self.config.cwd or "/"
        eff_timeout = int(timeout or self.config.timeout)

        env: dict[str, str] = {
            k: v for k in self.config.forward_env if (v := os.getenv(k)) is not None
        }
        env.update(self.config.env)
        env_prefix = " ".join(f"export {k}={shlex.quote(v)};" for k, v in env.items())
        body_cmd = f"{env_prefix} {command}".strip() if env_prefix else command
        wrapped = (
            f"mkdir -p {shlex.quote(eff_cwd)} && cd {shlex.quote(eff_cwd)} && "
            f"timeout -s KILL {max(1, eff_timeout)} sh -lc {shlex.quote(body_cmd)}"
        )

        try:
            resp = self._http.request(
                "POST",
                f"/edge/v1/sandboxes/{self.vm_id}/exec",
                {"command": wrapped},
                timeout_s=float(eff_timeout) + 15.0,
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
            combined = stdout_s + (f"\n{stderr_s}" if stderr_s else "")
            return {
                "output": combined,
                "returncode": rc,
                "exception_info": "",
            }
        except Exception as exc:
            return {
                "output": "",
                "returncode": -1,
                "exception_info": str(exc),
            }

    def checkpoint(self, name: str | None = None) -> str:
        """Create a live Merkle CoW checkpoint (reusable as ``template=`` for parallel SWE rollouts)."""
        if not self.vm_id:
            raise RuntimeError("No active sandbox to checkpoint")
        ckpt_name = (name or f"mswe-{self.vm_id}")[:64]
        resp = self._http.request(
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

    def get_template_vars(self, **kwargs: Any) -> dict[str, Any]:
        """Return template variables for mini-SWE-agent prompt rendering."""
        cfg = asdict(self.config)
        cfg.pop("api_key", None)
        return {
            **cfg,
            "system": "Linux",
            "release": "6.12.20",
            "machine": "x86_64",
            "vm_id": self.vm_id or "",
            **kwargs,
        }

    def serialize(self) -> dict[str, Any]:
        """Serialize environment config (redacting secrets)."""
        cfg = asdict(self.config)
        cfg.pop("api_key", None)
        return {
            "info": {
                "config": {
                    "environment": cfg,
                    "environment_type": f"{self.__class__.__module__}.{self.__class__.__name__}",
                }
            }
        }

    def cleanup(self) -> None:
        """Stop and destroy the backing ChronoVM microVM (idempotent)."""
        if not self.vm_id:
            return
        vm_id = self.vm_id
        self.vm_id = None
        try:
            self._http.request("DELETE", f"/edge/v1/sandboxes/{vm_id}", timeout_s=15.0)
        except ChronoVMClientError as exc:
            if exc.status != 404:
                raise

    def __enter__(self) -> ChronoVMEnvironment:
        return self

    def __exit__(self, exc_type: Any, exc_val: Any, exc_tb: Any) -> None:
        self.cleanup()


__all__ = [
    "ChronoVMClientError",
    "ChronoVMEnvironment",
    "ChronoVMEnvironmentConfig",
    "ExecutionResult",
]
