"""Agno Toolkit backed by ChronoVM bare-metal AMD Zen 5 Linux 6.12 KVM microVMs.

Matches Agno's ``DaytonaTools`` / ``E2BTools`` ``Toolkit`` surface
(``run_code``, ``run_shell_command``, ``create_file``, ``read_file``,
``list_files``, ``delete_file``, ``change_directory``) and adds ChronoVM-native
``snapshot_sandbox``, ``fork_sandbox``, ``pause_sandbox``, ``resume_sandbox``,
and ``delete_sandbox`` tools. Zero mandatory runtime dependencies beyond the
Python standard library; automatically subclasses ``agno.tools.Toolkit`` when
``agno`` is installed.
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
from typing import TYPE_CHECKING, Any, Callable


class _FallbackToolkit:
    """Minimal structural fallback matching ``agno.tools.Toolkit``."""

    def __init__(
        self,
        name: str = "chronovm_tools",
        tools: list[Callable[..., Any]] | None = None,
        instructions: str | None = None,
        add_instructions: bool = False,
        **kwargs: Any,
    ) -> None:
        self.name = name
        self.tools: list[Callable[..., Any]] = list(tools or [])
        self.instructions = instructions
        self.add_instructions = add_instructions
        self.extra_kwargs = kwargs


if TYPE_CHECKING:
    _ToolkitBase = _FallbackToolkit
else:
    try:
        from agno.tools import Toolkit as _ToolkitBase
    except ImportError:  # pragma: no cover - standalone / zero-dep usage
        _ToolkitBase = _FallbackToolkit


DEFAULT_INSTRUCTIONS = (
    "You have access to a persistent ChronoVM bare-metal Linux 6.12 KVM microVM sandbox. "
    "Available tools: `run_code`, `run_shell_command`, `create_file`, `read_file`, "
    "`list_files`, `delete_file`, `change_directory`, `snapshot_sandbox`, `fork_sandbox`, "
    "`pause_sandbox`, `resume_sandbox`, and `delete_sandbox`."
)


class ChronoVMError(RuntimeError):
    """Raised when the ChronoVM Edge API returns an HTTP or transport error."""

    def __init__(self, status: int, message: str) -> None:
        super().__init__(f"ChronoVM API error ({status}): {message}")
        self.status = status
        self.message = message


@dataclass(frozen=True)
class ExecResult:
    """Structured command execution result from a ChronoVM microVM."""

    stdout: str
    stderr: str
    exit_code: int
    raw: dict[str, Any]


class ChronoVMClient:
    """Minimal zero-dependency HTTPS client for ChronoVM Edge v1."""

    def __init__(
        self,
        api_key: str | None = None,
        base_url: str | None = None,
        timeout_s: float = 60.0,
    ) -> None:
        resolved_key = api_key or os.environ.get("CHRONOVM_API_KEY", "")
        if not resolved_key:
            raise ValueError(
                "CHRONOVM_API_KEY is required. Claim a free $5 hobby key at "
                "https://chronovm.com/studio?tab=billing&mode=register&utm_source=agno_chronovm"
            )
        self.api_key = resolved_key
        self.base_url = (base_url or os.environ.get("CHRONOVM_BASE_URL", "https://chronovm.com")).rstrip("/")
        self.timeout_s = timeout_s

    def _request(
        self,
        method: str,
        path: str,
        payload: dict[str, Any] | None = None,
    ) -> dict[str, Any]:
        url = f"{self.base_url}{path}"
        data = json.dumps(payload).encode("utf-8") if payload is not None else None
        headers = {
            "Authorization": f"Bearer {self.api_key}",
            "Content-Type": "application/json",
            "Accept": "application/json",
            "User-Agent": "agno-chronovm/0.1.0",
        }
        req = urllib.request.Request(url, data=data, headers=headers, method=method)
        try:
            with urllib.request.urlopen(req, timeout=self.timeout_s) as resp:
                raw_bytes = resp.read()
        except urllib.error.HTTPError as exc:
            body = exc.read().decode("utf-8", errors="replace")
            raise ChronoVMError(exc.code, body) from exc
        except urllib.error.URLError as exc:
            raise ChronoVMError(0, str(exc.reason)) from exc
        if not raw_bytes:
            return {}
        parsed = json.loads(raw_bytes.decode("utf-8"))
        return parsed if isinstance(parsed, dict) else {"data": parsed}

    def create_sandbox(
        self,
        *,
        image: str = "ubuntu-24.04",
        vcpus: int = 2,
        memory_mb: int = 2048,
        from_snapshot: str | None = None,
    ) -> str:
        body: dict[str, Any] = {
            "vcpus": vcpus,
            "mem_mib": memory_mb,
        }
        if from_snapshot:
            body["template"] = from_snapshot
        else:
            body["image"] = image
        resp = self._request("POST", "/edge/v1/sandboxes", body)
        vm_id = resp.get("vm_id") or resp.get("sandbox_id") or resp.get("id")
        if not isinstance(vm_id, str) or not vm_id:
            raise ChronoVMError(500, f"Missing vm_id in create_sandbox response: {resp}")
        return vm_id

    def exec_command(self, vm_id: str, command: str) -> ExecResult:
        resp = self._request(
            "POST",
            f"/edge/v1/sandboxes/{vm_id}/exec",
            {"command": command},
        )
        daemon = resp.get("daemon")
        daemon_dict = daemon if isinstance(daemon, dict) else {}
        stdout_val = daemon_dict.get("clean_stdout")
        if not isinstance(stdout_val, str):
            stdout_val = str(resp.get("stdout") or "")
        stderr_val = daemon_dict.get("stderr")
        if not isinstance(stderr_val, str):
            stderr_val = str(resp.get("stderr") or "")
        exit_raw = daemon_dict.get("exit_code", resp.get("exit_code", 0))
        exit_code = int(exit_raw) if isinstance(exit_raw, (int, float, str)) else 0
        return ExecResult(stdout=stdout_val, stderr=stderr_val, exit_code=exit_code, raw=resp)

    def create_snapshot(self, vm_id: str, name: str | None = None) -> str:
        ckpt_name = (name or f"agno-{vm_id}")[:64]
        resp = self._request("POST", f"/edge/v1/sandboxes/{vm_id}/checkpoint", {"name": ckpt_name})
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
        raise ChronoVMError(500, f"Missing checkpoint_id in response: {resp}")

    def sleep_sandbox(self, vm_id: str) -> dict[str, Any]:
        return self._request("POST", f"/edge/v1/sandboxes/{vm_id}/sleep", {})

    def wake_sandbox(self, vm_id: str) -> dict[str, Any]:
        return self._request("POST", f"/edge/v1/sandboxes/{vm_id}/wake", {})

    def delete_sandbox(self, vm_id: str) -> dict[str, Any]:
        return self._request("DELETE", f"/edge/v1/sandboxes/{vm_id}")


class ChronoVMTools(_ToolkitBase):
    """Agno Toolkit for executing code & files in ChronoVM bare-metal KVM microVMs.

    Compatible with Agno's ``DaytonaTools`` tool names and ``agent`` session state
    conventions (passing ``agent=None`` also works for direct unit/script calls).
    """

    def __init__(
        self,
        api_key: str | None = None,
        base_url: str | None = None,
        sandbox_id: str | None = None,
        image: str = "ubuntu-24.04",
        vcpus: int = 2,
        memory_mb: int = 2048,
        workdir: str = "/tmp",
        timeout_s: float = 60.0,
        instructions: str | None = None,
        add_instructions: bool = False,
        client: ChronoVMClient | None = None,
        **kwargs: Any,
    ) -> None:
        self.client = client or ChronoVMClient(
            api_key=api_key,
            base_url=base_url,
            timeout_s=timeout_s,
        )
        self.sandbox_id = sandbox_id
        self.image = image
        self.vcpus = vcpus
        self.memory_mb = memory_mb
        self._default_workdir = workdir
        self._workdir = workdir

        tools: list[Callable[..., Any]] = [
            self.run_code,
            self.run_shell_command,
            self.create_file,
            self.read_file,
            self.list_files,
            self.delete_file,
            self.change_directory,
            self.snapshot_sandbox,
            self.fork_sandbox,
            self.pause_sandbox,
            self.resume_sandbox,
            self.delete_sandbox,
        ]
        super().__init__(
            name="chronovm_tools",
            tools=tools,
            instructions=instructions or DEFAULT_INSTRUCTIONS,
            add_instructions=add_instructions,
            **kwargs,
        )

    def _get_working_directory(self, agent: Any = None) -> str:
        if agent is not None and hasattr(agent, "session_state") and isinstance(agent.session_state, dict):
            val = agent.session_state.get("chronovm_workdir")
            if isinstance(val, str) and val:
                return val
        return self._workdir

    def _set_working_directory(self, directory: str, agent: Any = None) -> None:
        self._workdir = directory
        if agent is not None and hasattr(agent, "session_state") and isinstance(agent.session_state, dict):
            agent.session_state["chronovm_workdir"] = directory

    def _resolve_path(self, path: str, agent: Any = None) -> str:
        if posixpath.isabs(path):
            return posixpath.normpath(path)
        return posixpath.normpath(posixpath.join(self._get_working_directory(agent), path))

    def _ensure_sandbox(self, agent: Any = None) -> str:
        if agent is not None and hasattr(agent, "session_state") and isinstance(agent.session_state, dict):
            existing = agent.session_state.get("chronovm_sandbox_id")
            if isinstance(existing, str) and existing:
                self.sandbox_id = existing
                return existing
        if not self.sandbox_id:
            self.sandbox_id = self.client.create_sandbox(
                image=self.image,
                vcpus=self.vcpus,
                memory_mb=self.memory_mb,
            )
            if agent is not None and hasattr(agent, "session_state") and isinstance(agent.session_state, dict):
                agent.session_state["chronovm_sandbox_id"] = self.sandbox_id
        return self.sandbox_id

    def run_shell_command(self, command: str, agent: Any = None) -> str:
        """Execute a shell command inside the active ChronoVM microVM."""
        vm_id = self._ensure_sandbox(agent)
        cwd = self._get_working_directory(agent)
        wrapped = f"mkdir -p {shlex.quote(cwd)} && cd {shlex.quote(cwd)} && {command}"
        res = self.client.exec_command(vm_id, wrapped)
        if res.exit_code != 0 and res.stderr:
            return f"Exit code {res.exit_code}:\n{res.stdout}{res.stderr}".strip()
        return (res.stdout + (f"\n{res.stderr}" if res.stderr else "")).strip()

    def run_code(self, code: str, language: str = "python", agent: Any = None) -> str:
        """Execute Python, JavaScript, or Bash code inside the ChronoVM microVM."""
        lang = language.lower().strip()
        encoded = base64.b64encode(code.encode("utf-8")).decode("ascii")
        if lang in ("python", "py", "python3"):
            cmd = f"printf '%s' {shlex.quote(encoded)} | base64 -d | python3 -"
        elif lang in ("bash", "sh", "shell"):
            cmd = f"printf '%s' {shlex.quote(encoded)} | base64 -d | sh"
        elif lang in ("javascript", "js", "node"):
            cmd = f"printf '%s' {shlex.quote(encoded)} | base64 -d | node"
        else:
            raise ValueError(f"Unsupported language {language!r}; expected python, bash, or node")
        return self.run_shell_command(cmd, agent=agent)

    def create_file(self, file_path: str, content: str, agent: Any = None) -> str:
        """Create or overwrite a UTF-8 file inside the ChronoVM microVM."""
        target = self._resolve_path(file_path, agent)
        parent = posixpath.dirname(target) or "/"
        encoded = base64.b64encode(content.encode("utf-8")).decode("ascii")
        cmd = (
            f"mkdir -p {shlex.quote(parent)} && "
            f"printf '%s' {shlex.quote(encoded)} | base64 -d > {shlex.quote(target)} && "
            f"printf 'WROTE %s (%d bytes)' {shlex.quote(target)} $(wc -c < {shlex.quote(target)})"
        )
        return self.run_shell_command(cmd, agent=agent)

    def read_file(self, file_path: str, agent: Any = None) -> str:
        """Read a file from the ChronoVM microVM."""
        target = self._resolve_path(file_path, agent)
        return self.run_shell_command(f"cat {shlex.quote(target)}", agent=agent)

    def list_files(self, directory: str | None = None, agent: Any = None) -> str:
        """List files in a directory inside the ChronoVM microVM."""
        target = self._resolve_path(directory, agent) if directory else self._get_working_directory(agent)
        return self.run_shell_command(f"ls -la {shlex.quote(target)}", agent=agent)

    def delete_file(self, file_path: str, agent: Any = None) -> str:
        """Delete a file or directory inside the ChronoVM microVM."""
        target = self._resolve_path(file_path, agent)
        return self.run_shell_command(
            f"rm -rf {shlex.quote(target)} && printf 'DELETED %s' {shlex.quote(target)}",
            agent=agent,
        )

    def change_directory(self, directory: str, agent: Any = None) -> str:
        """Change the working directory for subsequent commands."""
        target = self._resolve_path(directory, agent)
        self.run_shell_command(f"mkdir -p {shlex.quote(target)}", agent=agent)
        self._set_working_directory(target, agent=agent)
        return f"Changed working directory to {target}"

    def snapshot_sandbox(self, name: str | None = None, agent: Any = None) -> str:
        """Create a live Copy-on-Write (CoW) snapshot of the active microVM."""
        vm_id = self._ensure_sandbox(agent)
        return self.client.create_snapshot(vm_id, name=name)

    def fork_sandbox(self, snapshot_id: str, vcpus: int | None = None, memory_mb: int | None = None) -> str:
        """Fork an isolated microVM from an existing CoW snapshot."""
        return self.client.create_sandbox(
            image=self.image,
            vcpus=vcpus or self.vcpus,
            memory_mb=memory_mb or self.memory_mb,
            from_snapshot=snapshot_id,
        )

    def pause_sandbox(self, agent: Any = None) -> str:
        """Suspend the active microVM to $0/hr idle state while preserving disk + RAM."""
        vm_id = self._ensure_sandbox(agent)
        self.client.sleep_sandbox(vm_id)
        return f"Paused sandbox {vm_id} ($0/hr idle)"

    def resume_sandbox(self, agent: Any = None) -> str:
        """Wake a paused microVM back into active execution."""
        vm_id = self._ensure_sandbox(agent)
        self.client.wake_sandbox(vm_id)
        return f"Resumed sandbox {vm_id}"

    def delete_sandbox(self, agent: Any = None) -> str:
        """Terminate and clean up the active microVM."""
        if not self.sandbox_id:
            return "No active sandbox"
        vm_id = self.sandbox_id
        self.client.delete_sandbox(vm_id)
        self.sandbox_id = None
        if agent is not None and hasattr(agent, "session_state") and isinstance(agent.session_state, dict):
            agent.session_state.pop("chronovm_sandbox_id", None)
        return f"Deleted sandbox {vm_id}"

    def __enter__(self) -> ChronoVMTools:
        self._ensure_sandbox()
        return self

    def __exit__(self, exc_type: Any, exc_val: Any, exc_tb: Any) -> None:
        if self.sandbox_id:
            self.delete_sandbox()


__all__ = [
    "ChronoVMClient",
    "ChronoVMError",
    "ChronoVMTools",
    "DEFAULT_INSTRUCTIONS",
    "ExecResult",
]
