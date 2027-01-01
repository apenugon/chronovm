"""``OpenHands/software-agent-sdk`` Workspace backed by ChronoVM bare-metal KVM microVMs.

Matches ``openhands.sdk.workspace.base.BaseWorkspace`` (``execute_command``,
``file_upload``, ``file_download``, ``git_changes``, ``git_diff``, ``pause``,
``resume``, context manager ``__enter__`` / ``__exit__``) and model schemas
(``CommandResult``, ``FileOperationResult``, ``GitChange``, ``GitDiff``), plus
live Merkle CoW ``checkpoint()`` and ``fork()`` for parallel SWE rollouts.
Zero mandatory runtime dependencies beyond Python 3.11+ stdlib.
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
    """Matches ``openhands.sdk.workspace.models.CommandResult``."""

    command: str
    exit_code: int
    stdout: str
    stderr: str
    timeout_occurred: bool = False


@dataclass(frozen=True)
class FileOperationResult:
    """Matches ``openhands.sdk.workspace.models.FileOperationResult``."""

    success: bool
    source_path: str
    destination_path: str
    file_size: int | None = None
    error: str | None = None


@dataclass(frozen=True)
class GitChange:
    """Matches ``openhands.sdk.git.models.GitChange``."""

    status: str
    path: str


@dataclass(frozen=True)
class GitDiff:
    """Matches ``openhands.sdk.git.models.GitDiff``."""

    modified: str
    original: str


class ChronoVMWorkspaceError(RuntimeError):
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
                "https://chronovm.com/studio?tab=billing&mode=register&utm_source=openhands_workspace_chronovm"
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
            "User-Agent": "openhands-workspace-chronovm/0.1.0",
        }
        req = urllib.request.Request(url, data=body, headers=headers, method=method)
        try:
            with urllib.request.urlopen(req, timeout=timeout_s) as resp:
                raw = resp.read()
        except urllib.error.HTTPError as exc:
            detail = exc.read().decode("utf-8", errors="replace")
            raise ChronoVMWorkspaceError(exc.code, detail) from exc
        except urllib.error.URLError as exc:
            raise ChronoVMWorkspaceError(0, str(exc.reason)) from exc
        if not raw:
            return {}
        parsed = json.loads(raw.decode("utf-8"))
        return parsed if isinstance(parsed, dict) else {"data": parsed}


class ChronoVMWorkspace:
    """OpenHands ``BaseWorkspace``-compatible sandbox backed by bare-metal AMD Zen 5 KVM microVMs."""

    def __init__(
        self,
        *,
        working_dir: str | Path = "/workspace",
        image: str = "ubuntu-24.04",
        template: str | None = None,
        vcpus: int = 4,
        mem_mib: int = 4096,
        api_key: str | None = None,
        base_url: str | None = None,
        http: _EdgeHttp | None = None,
        auto_start: bool = True,
    ) -> None:
        self.working_dir = str(working_dir)
        self.image = image
        self.template = template
        self.vcpus = max(1, min(32, vcpus))
        self.mem_mib = max(256, min(65536, mem_mib))
        self._http = http or _EdgeHttp(api_key=api_key, base_url=base_url)
        self.vm_id: str | None = None
        self._paused: bool = False
        if auto_start:
            self.start()

    def start(self) -> str:
        """Boot (or CoW-fork) the microVM and ensure ``working_dir`` exists."""
        if self.vm_id is not None:
            return self.vm_id
        payload: dict[str, Any] = {"vcpus": self.vcpus, "mem_mib": self.mem_mib}
        if self.template:
            payload["template"] = self.template
        else:
            payload["image"] = self.image
        resp = self._http.request("POST", "/edge/v1/sandboxes", payload)
        vm_id = str(resp.get("vm_id") or resp.get("id") or "")
        if not vm_id:
            raise ChronoVMWorkspaceError(500, f"missing vm_id in response: {resp}")
        self.vm_id = vm_id
        self._paused = False
        self.execute_command(f"mkdir -p {shlex.quote(self.working_dir)}", cwd="/")
        return vm_id

    def _require_vm(self) -> str:
        if self.vm_id is None:
            return self.start()
        return self.vm_id

    def __enter__(self) -> ChronoVMWorkspace:
        self._require_vm()
        return self

    def __exit__(self, exc_type: Any, exc_val: Any, exc_tb: Any) -> None:
        self.cleanup()

    def execute_command(
        self,
        command: str,
        cwd: str | Path | None = None,
        timeout: float = 30.0,
    ) -> CommandResult:
        """Execute a bash command inside the microVM."""
        vm_id = self._require_vm()
        target_cwd = str(cwd) if cwd is not None else self.working_dir
        wrapped = f"cd {shlex.quote(target_cwd)} && {command}"
        try:
            resp = self._http.request(
                "POST",
                f"/edge/v1/sandboxes/{vm_id}/exec",
                {"command": wrapped},
                timeout_s=max(5.0, float(timeout) + 5.0),
            )
        except ChronoVMWorkspaceError as exc:
            if exc.status in (408, 504) or "timed out" in exc.message.lower():
                return CommandResult(
                    command=command,
                    exit_code=124,
                    stdout="",
                    stderr=exc.message,
                    timeout_occurred=True,
                )
            raise
        raw_daemon = resp.get("daemon")
        daemon: dict[str, Any] = raw_daemon if isinstance(raw_daemon, dict) else resp
        stdout = str(daemon.get("clean_stdout") or daemon.get("stdout") or "")
        stderr = str(daemon.get("stderr") or "")
        exit_code = int(daemon.get("exit_code", 0))
        return CommandResult(
            command=command,
            exit_code=exit_code,
            stdout=stdout,
            stderr=stderr,
            timeout_occurred=False,
        )

    def file_upload(
        self,
        source_path: str | Path,
        destination_path: str | Path,
    ) -> FileOperationResult:
        """Upload a local file into the microVM."""
        src = Path(source_path)
        dst = str(destination_path)
        try:
            data = src.read_bytes()
        except OSError as exc:
            return FileOperationResult(
                success=False,
                source_path=str(src),
                destination_path=dst,
                error=str(exc),
            )
        parent = posixpath.dirname(dst) or "/"
        b64 = base64.b64encode(data).decode("ascii")
        res = self.execute_command(
            f"mkdir -p {shlex.quote(parent)} && printf '%s' {shlex.quote(b64)} | base64 -d > {shlex.quote(dst)}",
            cwd="/",
        )
        if res.exit_code != 0:
            return FileOperationResult(
                success=False,
                source_path=str(src),
                destination_path=dst,
                error=res.stderr or f"exit_code={res.exit_code}",
            )
        return FileOperationResult(
            success=True,
            source_path=str(src),
            destination_path=dst,
            file_size=len(data),
        )

    def file_download(
        self,
        source_path: str | Path,
        destination_path: str | Path,
    ) -> FileOperationResult:
        """Download a file from the microVM to the local filesystem."""
        src = str(source_path)
        dst = Path(destination_path)
        res = self.execute_command(f"base64 -w0 {shlex.quote(src)}", cwd="/")
        if res.exit_code != 0:
            return FileOperationResult(
                success=False,
                source_path=src,
                destination_path=str(dst),
                error=res.stderr or f"exit_code={res.exit_code}",
            )
        try:
            raw = base64.b64decode(res.stdout.strip().encode("ascii"))
            dst.parent.mkdir(parents=True, exist_ok=True)
            dst.write_bytes(raw)
        except Exception as exc:
            return FileOperationResult(
                success=False,
                source_path=src,
                destination_path=str(dst),
                error=str(exc),
            )
        return FileOperationResult(
            success=True,
            source_path=src,
            destination_path=str(dst),
            file_size=len(raw),
        )

    def git_changes(self, path: str | Path) -> list[GitChange]:
        """Return modified/untracked files under ``path`` (matches ``BaseWorkspace.git_changes``)."""
        res = self.execute_command("git status --porcelain", cwd=path)
        if res.exit_code != 0:
            return []
        changes: list[GitChange] = []
        for line in res.stdout.splitlines():
            if len(line) < 4:
                continue
            code = line[:2].strip() or "M"
            file_path = line[3:].strip()
            status_map = {"A": "ADDED", "??": "ADDED", "D": "DELETED", "M": "UPDATED", "R": "MOVED"}
            changes.append(GitChange(status=status_map.get(code, "UPDATED"), path=file_path))
        return changes

    def git_diff(self, path: str | Path) -> GitDiff:
        """Return HEAD vs working-tree file contents for ``path`` (matches ``BaseWorkspace.git_diff``)."""
        target = str(path)
        parent = posixpath.dirname(target) or self.working_dir
        name = posixpath.basename(target)
        orig_res = self.execute_command(f"git show HEAD:{shlex.quote(name)} 2>/dev/null || true", cwd=parent)
        mod_res = self.execute_command(f"cat {shlex.quote(target)} 2>/dev/null || true", cwd="/")
        return GitDiff(modified=mod_res.stdout, original=orig_res.stdout)

    def pause(self) -> None:
        """Pause the microVM at $0/hr compute via ChronoVM ``/sleep``."""
        if self.vm_id is None or self._paused:
            return
        self._http.request("POST", f"/edge/v1/sandboxes/{self.vm_id}/sleep", {})
        self._paused = True

    def resume(self) -> None:
        """Wake a paused microVM with full RAM/process state intact."""
        if self.vm_id is None or not self._paused:
            return
        self._http.request("POST", f"/edge/v1/sandboxes/{self.vm_id}/wake", {})
        self._paused = False

    def checkpoint(self, name: str = "openhands-ckpt") -> str:
        """Create a live Merkle CoW checkpoint for instant multi-branch SWE rollouts."""
        vm_id = self._require_vm()
        resp = self._http.request("POST", f"/edge/v1/sandboxes/{vm_id}/checkpoint", {"name": name})
        raw_daemon = resp.get("daemon")
        daemon: dict[str, Any] = raw_daemon if isinstance(raw_daemon, dict) else {}
        ckpt = str(
            resp.get("checkpoint_id")
            or resp.get("ckpt_id")
            or daemon.get("checkpoint_id")
            or daemon.get("ckpt_id")
            or ""
        )
        if not ckpt:
            raise ChronoVMWorkspaceError(500, f"missing checkpoint_id in response: {resp}")
        return ckpt

    def fork(self, checkpoint_id: str, *, vcpus: int | None = None, mem_mib: int | None = None) -> ChronoVMWorkspace:
        """Spawn an isolated CoW child workspace from ``checkpoint_id``."""
        return ChronoVMWorkspace(
            working_dir=self.working_dir,
            template=checkpoint_id,
            vcpus=vcpus if vcpus is not None else self.vcpus,
            mem_mib=mem_mib if mem_mib is not None else self.mem_mib,
            http=self._http,
            auto_start=True,
        )

    def cleanup(self) -> None:
        """Destroy the microVM and release all resources."""
        if self.vm_id is None:
            return
        vm_id = self.vm_id
        self.vm_id = None
        self._paused = False
        self._http.request("DELETE", f"/edge/v1/sandboxes/{vm_id}")


__all__ = [
    "ChronoVMWorkspace",
    "ChronoVMWorkspaceError",
    "CommandResult",
    "FileOperationResult",
    "GitChange",
    "GitDiff",
]
