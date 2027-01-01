"""Zero-dependency ChronoVM bare-metal KVM microVM sandbox env & ToolPlugin for ms-swift v5."""

from __future__ import annotations

import base64
import json
import os
import shlex
import urllib.error
import urllib.request
from dataclasses import dataclass, field
from typing import Any, Callable, Dict, List, Optional, Sequence

__all__ = [
    "ChronoVMError",
    "ChronoVMExecResult",
    "ChronoVMSwiftConfig",
    "ChronoVMSwiftEnv",
    "ChronoVMSandboxToolPlugin",
]


class ChronoVMError(RuntimeError):
    """Raised when the ChronoVM Edge API returns an error or invalid payload."""


@dataclass(frozen=True)
class ChronoVMExecResult:
    """Result of executing a shell command inside a ChronoVM microVM session."""

    exit_code: int
    stdout: str
    stderr: str
    raw: Dict[str, Any] = field(default_factory=dict)


@dataclass(frozen=True)
class ChronoVMSwiftConfig:
    """Configuration mirroring ms-swift RolloutConfig sandbox_* fields."""

    api_key: Optional[str] = None
    api_url: str = "https://chronovm.com"
    template: str = "ubuntu:24.04"
    vcpus: int = 2
    memory_mb: int = 512
    command_timeout: float = 60.0
    max_sessions: int = 8
    workspace_root: str = "/workspace"

    def resolved_api_key(self) -> str:
        key = self.api_key or os.environ.get("CHRONOVM_API_KEY", "").strip()
        if not key:
            raise ChronoVMError(
                "CHRONOVM_API_KEY is required. Claim a free $5 starter key at "
                "https://chronovm.com/studio?tab=billing&mode=register&utm_source=msswift_adapter"
            )
        return key


def _extract_vm_id(payload: Dict[str, Any]) -> str:
    for key in ("vm_id", "sandbox_id", "id"):
        val = payload.get(key)
        if isinstance(val, str) and val.strip():
            return val.strip()
    raise ChronoVMError(f"ChronoVM response missing vm_id: {payload!r}")


def _extract_checkpoint_id(payload: Dict[str, Any]) -> str:
    daemon = payload.get("daemon")
    sources: List[Dict[str, Any]] = [payload]
    if isinstance(daemon, dict):
        sources.append(daemon)
    for src in sources:
        for key in ("checkpoint_id", "ckpt_id", "snapshot_id", "id"):
            val = src.get(key)
            if isinstance(val, str) and val.strip():
                return val.strip()
    raise ChronoVMError(f"ChronoVM response missing checkpoint_id: {payload!r}")


def _extract_exec_result(payload: Dict[str, Any]) -> ChronoVMExecResult:
    daemon = payload.get("daemon")
    src: Dict[str, Any] = daemon if isinstance(daemon, dict) else payload
    raw_exit = src.get("exit_code", payload.get("exit_code"))
    if isinstance(raw_exit, bool) or not isinstance(raw_exit, int):
        raise ChronoVMError(f"ChronoVM exec payload missing integer exit_code: {payload!r}")
    raw_clean = src.get("clean_stdout")
    raw_stdout = src.get("stdout")
    stdout: str = raw_clean if isinstance(raw_clean, str) else (raw_stdout if isinstance(raw_stdout, str) else "")
    raw_stderr = src.get("stderr")
    stderr: str = raw_stderr if isinstance(raw_stderr, str) else ""
    return ChronoVMExecResult(exit_code=raw_exit, stdout=stdout, stderr=stderr, raw=payload)


class ChronoVMSwiftEnv:
    """Episode-pooled KVM microVM environment compatible with ms-swift v5 rollout semantics.

    Exposes ``run_command``, ``read_file``, ``write_file``, live Merkle CoW ``checkpoint`` /
    ``fork_session`` for parallel GRPO episode rollouts, and ``$0/hr`` ``sleep`` / ``wake``.
    """

    def __init__(self, config: Optional[ChronoVMSwiftConfig] = None) -> None:
        self.config: ChronoVMSwiftConfig = config or ChronoVMSwiftConfig()
        self._active_sessions: set[str] = set()

    @property
    def active_sessions(self) -> List[str]:
        return sorted(self._active_sessions)

    def _request(
        self,
        method: str,
        path: str,
        body: Optional[Dict[str, Any]] = None,
        timeout: Optional[float] = None,
    ) -> Dict[str, Any]:
        base = self.config.api_url.rstrip("/")
        url = f"{base}{path}"
        headers = {
            "Authorization": f"Bearer {self.config.resolved_api_key()}",
            "Accept": "application/json",
            "User-Agent": "msswift-sandbox-chronovm/0.1.0",
        }
        data: Optional[bytes] = None
        if body is not None:
            data = json.dumps(body).encode("utf-8")
            headers["Content-Type"] = "application/json"
        req = urllib.request.Request(url, data=data, headers=headers, method=method)
        eff_timeout = timeout if timeout is not None else max(30.0, self.config.command_timeout + 10.0)
        try:
            with urllib.request.urlopen(req, timeout=eff_timeout) as resp:
                raw = resp.read().decode("utf-8")
                if not raw.strip():
                    return {}
                parsed = json.loads(raw)
                if not isinstance(parsed, dict):
                    raise ChronoVMError(f"Unexpected non-object JSON from {url}: {parsed!r}")
                return parsed
        except urllib.error.HTTPError as exc:
            err_body = exc.read().decode("utf-8", errors="replace")[:500]
            raise ChronoVMError(f"ChronoVM HTTP {exc.code} on {method} {path}: {err_body}") from exc
        except urllib.error.URLError as exc:
            raise ChronoVMError(f"ChronoVM network error on {method} {path}: {exc}") from exc

    def create_session(
        self,
        *,
        image: Optional[str] = None,
        vcpus: Optional[int] = None,
        memory_mb: Optional[int] = None,
    ) -> str:
        """Boot a new bare-metal KVM microVM session and return its vm_id."""
        if len(self._active_sessions) >= self.config.max_sessions:
            raise ChronoVMError(
                f"Session cap reached ({len(self._active_sessions)}/{self.config.max_sessions})"
            )
        payload = self._request(
            "POST",
            "/edge/v1/sandboxes",
            {
                "image": image or self.config.template,
                "vcpus": vcpus if vcpus is not None else self.config.vcpus,
                "memory_mb": memory_mb if memory_mb is not None else self.config.memory_mb,
            },
        )
        vm_id = _extract_vm_id(payload)
        self._active_sessions.add(vm_id)
        return vm_id

    def checkpoint(self, session_id: str) -> str:
        """Capture a live RAM+disk Merkle CoW checkpoint of an existing session."""
        payload = self._request("POST", f"/edge/v1/sandboxes/{session_id}/checkpoint", {})
        return _extract_checkpoint_id(payload)

    def fork_session(self, checkpoint_id: str) -> str:
        """Fork an isolated GRPO episode microVM in milliseconds from a Merkle CoW checkpoint."""
        if len(self._active_sessions) >= self.config.max_sessions:
            raise ChronoVMError(
                f"Session cap reached ({len(self._active_sessions)}/{self.config.max_sessions})"
            )
        payload = self._request(
            "POST",
            "/edge/v1/sandboxes",
            {
                "template": checkpoint_id,
                "vcpus": self.config.vcpus,
                "memory_mb": self.config.memory_mb,
            },
        )
        vm_id = _extract_vm_id(payload)
        self._active_sessions.add(vm_id)
        return vm_id

    def run_command(
        self,
        session_id: str,
        command: str,
        *,
        cwd: Optional[str] = None,
        env: Optional[Dict[str, str]] = None,
        timeout: Optional[float] = None,
    ) -> ChronoVMExecResult:
        """Run a shell command inside ``session_id`` with safe cd/env prologue."""
        parts: List[str] = []
        if cwd:
            parts.append(f"cd {shlex.quote(cwd)} || exit $?")
        if env:
            exports = " ".join(f"{k}={shlex.quote(v)}" for k, v in env.items())
            parts.append(f"export {exports}")
        parts.append(command)
        script = "\n".join(parts)
        payload = self._request(
            "POST",
            f"/edge/v1/sandboxes/{session_id}/exec",
            {"command": script},
            timeout=timeout,
        )
        return _extract_exec_result(payload)

    def write_file(self, session_id: str, path: str, content: str | bytes) -> None:
        """Atomically write UTF-8 text or binary bytes to ``path`` inside the sandbox."""
        raw = content.encode("utf-8") if isinstance(content, str) else content
        b64 = base64.b64encode(raw).decode("ascii")
        qpath = shlex.quote(path)
        parent = os.path.dirname(path) or "."
        qparent = shlex.quote(parent)
        cmd = (
            f"mkdir -p {qparent} && "
            f"tmp=$(mktemp {qparent}/.cvm_write.XXXXXX) && "
            f"trap 'rm -f \"$tmp\"' EXIT && "
            f"printf '%s' {shlex.quote(b64)} | base64 -d > \"$tmp\" && "
            f"mv -f \"$tmp\" {qpath} && trap - EXIT"
        )
        res = self.run_command(session_id, cmd)
        if res.exit_code != 0:
            raise ChronoVMError(f"write_file({path}) failed (rc={res.exit_code}): {res.stderr}")

    def read_file(self, session_id: str, path: str) -> str:
        """Read UTF-8 file contents from ``path`` inside the sandbox."""
        return self.read_bytes(session_id, path).decode("utf-8", errors="replace")

    def read_bytes(self, session_id: str, path: str) -> bytes:
        """Read raw binary bytes from ``path`` inside the sandbox."""
        qpath = shlex.quote(path)
        res = self.run_command(session_id, f"test -e {qpath} && base64 < {qpath}")
        if res.exit_code != 0:
            raise ChronoVMError(f"read_bytes({path}) failed (rc={res.exit_code}): {res.stderr}")
        return base64.b64decode("".join(res.stdout.split()))

    def sleep(self, session_id: str) -> Dict[str, Any]:
        """Freeze session memory+disk at $0/hr during policy optimization / LLM waits."""
        return self._request("POST", f"/edge/v1/sandboxes/{session_id}/sleep", {})

    def wake(self, session_id: str) -> Dict[str, Any]:
        """Resume a frozen session in milliseconds."""
        return self._request("POST", f"/edge/v1/sandboxes/{session_id}/wake", {})

    def close_session(self, session_id: str) -> None:
        """Idempotently destroy a microVM session."""
        try:
            self._request("DELETE", f"/edge/v1/sandboxes/{session_id}")
        finally:
            self._active_sessions.discard(session_id)

    def close_all(self) -> None:
        """Destroy every session tracked by this pool."""
        for sid in list(self._active_sessions):
            self.close_session(sid)


class ChronoVMSandboxToolPlugin:
    """Drop-in ms-swift v5 ToolPlugin-compatible wrapper bound to a ChronoVMSwiftEnv.

    Can be registered directly via ``PluginRegistry.register('tool', 'chronovm_sandbox')``
    in ``swift.dev.builder.sandbox`` without adding any third-party dependency to ms-swift core.
    """

    def __init__(self, args: Any = None, *, env: Optional[ChronoVMSwiftEnv] = None) -> None:
        self.args = args
        if env is not None:
            self.env = env
        else:
            self.env = ChronoVMSwiftEnv(
                ChronoVMSwiftConfig(
                    api_url=getattr(args, "sandbox_api_url", None) or "https://chronovm.com",
                    template=getattr(args, "sandbox_template", None) or "ubuntu:24.04",
                    command_timeout=float(getattr(args, "sandbox_command_timeout", 60.0) or 60.0),
                    max_sessions=int(getattr(args, "sandbox_num_envs", 8) or 8),
                )
            )

    def build_session_tools(self, session_id: str) -> Dict[str, Callable[..., Any]]:
        """Return ms-swift sandbox tool callables (run_command / read_file / write_file)."""

        def run_command(command: str, cwd: Optional[str] = None) -> Dict[str, Any]:
            res = self.env.run_command(session_id, command, cwd=cwd)
            return {"exit_code": res.exit_code, "stdout": res.stdout, "stderr": res.stderr}

        def read_file(path: str) -> str:
            return self.env.read_file(session_id, path)

        def write_file(path: str, content: str) -> Dict[str, Any]:
            self.env.write_file(session_id, path, content)
            return {"ok": True, "path": path}

        return {
            "run_command": run_command,
            "read_file": read_file,
            "write_file": write_file,
        }

    def build(self) -> Sequence[Any]:
        """Match ms-swift SandboxTools.build(): session tools bind per-episode on reset."""
        return []
