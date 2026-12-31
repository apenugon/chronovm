"""Google ADK ChronoVMEnvironment adapter (zero-dependency, stdlib-only).

Implements the async ``BaseEnvironment`` contract for Google ADK
``EnvironmentToolset``, ``SkillToolset``, and ``ParallelAgent`` swarms.

Usage::

    from google_adk import ChronoVMEnvironment, ADKExecResult

    async with ChronoVMEnvironment(
        base_url="https://chronovm.com",
        api_key="cvm_...",
        vcpus=4,
        memory_mb=2048,
    ) as env:
        result = await env.execute("python3 -c 'print(2 + 2)'")
        assert result.success

        # File I/O with strict boundary checks
        await env.write_file("test.txt", "hello")
        data = await env.read_file("test.txt")
        async for chunk in env.read_file_stream("test.txt"):
            print(chunk)

        # Checkpoint and fork for parallel execution
        ckpt_id = await env.checkpoint()
        child = await env.fork(ckpt_id)
        await child.execute("echo 'in fork'")
        await child.close()

The adapter implements:

- **ADKExecResult**: dataclass with exit_code, stdout, stderr, success
- **ChronoVMEnvironment**: async context manager for sandbox lifecycle
  - ``initialize()``: create sandbox via POST /edge/v1/sandboxes
  - ``execute()``: run command via POST /edge/v1/sandboxes/{vm_id}/exec
  - ``read_file()`` / ``write_file()``: base64-safe file transfer with traversal guard
  - ``read_file_stream()``: chunked async iteration over file
  - ``checkpoint()``: create CoW checkpoint
  - ``fork()``: branch to new environment via template checkpoint
  - ``close()``: idempotent teardown (DELETE, 404-safe)

All HTTP calls use stdlib ``urllib.request`` and match ChronoVM Edge REST API:
- Create: POST /edge/v1/sandboxes {"vcpus": 4, "memory_mb": 2048}
- Exec: POST /edge/v1/sandboxes/{vm_id}/exec {"cmd": "..."}
- Checkpoint: POST /edge/v1/sandboxes/{vm_id}/checkpoint {"ckpt_id": "..."}
- Fork: POST /edge/v1/sandboxes {"template": ckpt_id}
- Delete: DELETE /edge/v1/sandboxes/{vm_id}
"""

from __future__ import annotations

import asyncio
import base64
import json
import os
import posixpath
import shlex
import time
import urllib.error
import urllib.request
from dataclasses import dataclass
from pathlib import Path
from types import TracebackType
from typing import Any, AsyncIterator


__all__: list[str] = ["ADKExecResult", "ChronoVMEnvironment"]


@dataclass
class ADKExecResult:
    """Result of executing a command in ChronoVM sandbox (ADK contract).

    Attributes:
        exit_code: Process exit code.
        stdout: Cleaned stdout output.
        stderr: Stderr output.
        success: True if exit_code == 0.
    """

    exit_code: int
    stdout: str
    stderr: str
    success: bool


class ChronoVMEnvironment:
    """Async ChronoVM sandbox environment for Google ADK.

    Implements the ``BaseEnvironment`` contract for Google ADK toolsets and
    parallel agents. Manages a single ChronoVM microVM from initialization
    through execution, file I/O, checkpointing, forking, and idempotent shutdown.

    Usage::

        async with ChronoVMEnvironment(base_url="...", api_key="...") as env:
            result = await env.execute("echo hello")
            await env.write_file("out.txt", result.stdout)
            data = await env.read_file("out.txt")

    Attributes:
        _base_url: ChronoVM Edge API base URL.
        _api_key: API key for authentication.
        _vcpus: Virtual CPU count.
        _memory_mb: Memory allocation in MB.
        _template: Optional VM template name.
        _working_dir: Sandbox working directory.
        _timeout_seconds: Default command timeout.
        _vm_id: Current VM ID (None if not initialized or closed).
    """

    def __init__(
        self,
        base_url: str = "https://chronovm.com",
        api_key: str = "",
        vcpus: int = 4,
        memory_mb: int = 2048,
        working_dir: str = "/workspace",
        template: str | None = None,
        timeout_seconds: float = 30.0,
    ) -> None:
        """Initialize ChronoVM environment configuration.

        Args:
            base_url: ChronoVM Edge API base URL.
            api_key: API key.
            vcpus: Virtual CPU count (default 4).
            memory_mb: Memory allocation in MB (default 2048).
            working_dir: Working directory inside sandbox (default "/workspace").
            template: Optional VM template name (default None).
            timeout_seconds: Default command timeout (default 30.0).
        """
        self._base_url = base_url.rstrip("/")
        self._api_key = api_key
        self._vcpus = vcpus
        self._memory_mb = memory_mb
        self._working_dir = working_dir
        self._template = template
        self._timeout_seconds = timeout_seconds
        self._vm_id: str | None = None

    @property
    def working_dir(self) -> Path:
        """Return the working directory inside the sandbox.

        Returns:
            Path object for working directory.
        """
        return Path(self._working_dir)

    @property
    def vm_id(self) -> str | None:
        """Return the current VM ID, or None if not initialized.

        Returns:
            VM ID string or None.
        """
        return self._vm_id

    def _validate_path(self, path: str | os.PathLike[str]) -> str:
        """Validate and resolve path strictly inside working_dir.

        Relative paths are joined against working_dir. Rejects both ``..``
        escapes and prefix collisions (e.g., ``/workspace_evil``).

        Args:
            path: File path to validate.

        Returns:
            Resolved absolute path string.

        Raises:
            ValueError: If path is empty or escapes working_dir.
        """
        path_str = os.fspath(path).strip()
        if not path_str:
            raise ValueError("Path must not be empty")

        working = posixpath.normpath(self._working_dir)
        joined = path_str if path_str.startswith("/") else posixpath.join(working, path_str)
        resolved = posixpath.normpath(joined)

        if resolved != working and not resolved.startswith(working + "/"):
            raise ValueError(f"Path {path_str!r} escapes working_dir {working!r}")

        return resolved

    def _post(self, path: str, body: dict[str, Any], timeout: float = 30.0) -> dict[str, Any]:
        """Make synchronous POST request to ChronoVM Edge API.

        Args:
            path: API endpoint path.
            body: JSON request body.
            timeout: Request timeout in seconds.

        Returns:
            JSON response dict.

        Raises:
            urllib.error.URLError: On HTTP failure.
        """
        url = f"{self._base_url}{path}"
        data = json.dumps(body).encode("utf-8")
        req = urllib.request.Request(
            url,
            data=data,
            headers={
                "Authorization": f"Bearer {self._api_key}",
                "Content-Type": "application/json",
            },
            method="POST",
        )

        with urllib.request.urlopen(req, timeout=timeout) as resp:
            raw = resp.read()
            parsed: object = json.loads(raw.decode("utf-8")) if raw else {}
            return parsed if isinstance(parsed, dict) else {"result": parsed}

    def _delete(self, path: str, timeout: float = 10.0) -> None:
        """Make idempotent DELETE request (treats 404 as already deleted).

        Args:
            path: API endpoint path.
            timeout: Request timeout in seconds.
        """
        url = f"{self._base_url}{path}"
        req = urllib.request.Request(
            url,
            headers={"Authorization": f"Bearer {self._api_key}"},
            method="DELETE",
        )

        try:
            with urllib.request.urlopen(req, timeout=timeout) as resp:
                resp.read()
        except urllib.error.HTTPError as exc:
            if exc.code != 404:
                raise

    async def _exec_sync(
        self, cmd: str, timeout: float | None = None
    ) -> ADKExecResult:
        """Execute command synchronously (called from async context).

        Args:
            cmd: Shell command to execute.
            timeout: Optional timeout in seconds (default from config).

        Returns:
            ADKExecResult with exit_code, stdout, stderr.

        Raises:
            RuntimeError: If VM is not initialized.
        """
        if self._vm_id is None:
            raise RuntimeError("Environment not initialized")

        timeout_secs = timeout if timeout is not None else self._timeout_seconds
        resp = await asyncio.to_thread(
            self._post,
            f"/edge/v1/sandboxes/{self._vm_id}/exec",
            {"cmd": cmd, "timeout_ms": int(timeout_secs * 1000)},
            timeout_secs + 5,
        )

        daemon = resp.get("daemon", {})
        if not isinstance(daemon, dict):
            daemon = resp

        exit_code = int(daemon.get("exit_code", 0))
        stdout = str(daemon.get("clean_stdout", daemon.get("stdout", "")))
        stderr = str(daemon.get("stderr", ""))

        return ADKExecResult(
            exit_code=exit_code,
            stdout=stdout,
            stderr=stderr,
            success=(exit_code == 0),
        )

    async def initialize(self, *, ctx: Any = None) -> None:
        """Initialize sandbox via POST /edge/v1/sandboxes.

        Creates a new ChronoVM microVM. Uses asyncio.to_thread to avoid
        blocking the ADK event loop.

        Args:
            ctx: Optional context (unused, for ADK compatibility).

        Raises:
            RuntimeError: If creation fails.
        """

        def _create() -> dict[str, Any]:
            body: dict[str, Any] = {
                "vcpus": self._vcpus,
                "memory_mb": self._memory_mb,
            }
            if self._template is not None:
                body["template"] = self._template
            return self._post("/edge/v1/sandboxes", body, timeout=self._timeout_seconds)

        resp = await asyncio.to_thread(_create)
        vm_id = str(resp.get("vm_id") or resp.get("id") or "")
        if not vm_id:
            raise RuntimeError(f"ChronoVM create did not return vm_id: {resp!r}")

        self._vm_id = vm_id

    async def execute(self, command: str, *, timeout: float | None = None) -> ADKExecResult:
        """Execute shell command in sandbox via POST /exec.

        Args:
            command: Shell command to execute.
            timeout: Optional timeout in seconds.

        Returns:
            ADKExecResult with exit_code, stdout, stderr, success.

        Raises:
            RuntimeError: If environment not initialized.
        """
        return await self._exec_sync(command, timeout)

    async def read_file(self, path: str | os.PathLike[str]) -> bytes:
        """Read file from sandbox (base64-safe transfer, strict boundary check).

        Args:
            path: File path (must be within working_dir).

        Returns:
            File contents as bytes.

        Raises:
            ValueError: If path traversal detected.
            RuntimeError: If read fails.
        """
        validated = self._validate_path(path)
        result = await self._exec_sync(
            f"base64 {shlex.quote(validated)} | tr -d '\\n\\r '"
        )
        if not result.success:
            raise RuntimeError(f"Failed to read {path}: {result.stderr}")

        payload = result.stdout.strip()
        return base64.b64decode(payload) if payload else b""

    async def read_file_stream(
        self, path: str | os.PathLike[str], chunk_size: int = 65536
    ) -> AsyncIterator[bytes]:
        """Stream file contents in chunks.

        Args:
            path: File path (must be within working_dir).
            chunk_size: Size of each chunk in bytes (default 64KB).

        Yields:
            Chunks of file contents.

        Raises:
            ValueError: If path traversal detected.
        """
        data = await self.read_file(path)
        for i in range(0, len(data), chunk_size):
            yield data[i : i + chunk_size]

    async def write_file(self, path: str | os.PathLike[str], content: bytes | str) -> None:
        """Write file to sandbox (base64-safe transfer, strict boundary check).

        Args:
            path: File path (must be within working_dir).
            content: Content to write (bytes or str).

        Raises:
            ValueError: If path traversal detected.
            RuntimeError: If write fails.
        """
        validated = self._validate_path(path)

        if isinstance(content, str):
            raw_bytes = content.encode("utf-8")
        else:
            raw_bytes = content

        encoded = base64.b64encode(raw_bytes).decode("ascii")
        q_path = shlex.quote(validated)
        q_b64 = shlex.quote(encoded)

        cmd = f"mkdir -p \"$(dirname {q_path})\" && printf %s {q_b64} | base64 -d > {q_path}"
        result = await self._exec_sync(cmd)
        if not result.success:
            raise RuntimeError(f"Failed to write {path}: {result.stderr}")

    async def checkpoint(self, ckpt_id: str | None = None) -> str:
        """Create Merkle CoW checkpoint via POST /checkpoint.

        Args:
            ckpt_id: Optional checkpoint ID (auto-generated if None).

        Returns:
            Checkpoint ID.

        Raises:
            RuntimeError: If checkpoint fails or environment not initialized.
        """
        if self._vm_id is None:
            raise RuntimeError("Environment not initialized")

        checkpoint_id = (
            ckpt_id
            if ckpt_id is not None
            else f"adk-{self._vm_id}-{int(time.time() * 1000)}"
        )

        await asyncio.to_thread(
            self._post,
            f"/edge/v1/sandboxes/{self._vm_id}/checkpoint",
            {"ckpt_id": checkpoint_id},
            self._timeout_seconds,
        )

        return checkpoint_id

    async def fork(self, ckpt_id: str | None = None) -> "ChronoVMEnvironment":
        """Fork new environment from checkpoint via POST /sandboxes {"template": ...}.

        If ckpt_id is None, creates a checkpoint first.

        Args:
            ckpt_id: Optional checkpoint ID (auto-generated if None).

        Returns:
            New ChronoVMEnvironment for the forked sandbox.

        Raises:
            RuntimeError: If fork fails or environment not initialized.
        """
        if self._vm_id is None:
            raise RuntimeError("Environment not initialized")

        if ckpt_id is None:
            ckpt_id = await self.checkpoint()

        def _fork() -> dict[str, Any]:
            return self._post("/edge/v1/sandboxes", {"template": ckpt_id}, timeout=self._timeout_seconds)

        resp = await asyncio.to_thread(_fork)
        child_vm_id = str(resp.get("vm_id") or resp.get("id") or "")
        if not child_vm_id:
            raise RuntimeError(f"ChronoVM fork did not return vm_id: {resp!r}")

        child = ChronoVMEnvironment(
            base_url=self._base_url,
            api_key=self._api_key,
            vcpus=self._vcpus,
            memory_mb=self._memory_mb,
            working_dir=self._working_dir,
            template=self._template,
            timeout_seconds=self._timeout_seconds,
        )
        child._vm_id = child_vm_id

        return child

    async def close(self) -> None:
        """Destroy sandbox via DELETE (idempotent, 404-safe).

        Safe to call multiple times.
        """
        if self._vm_id is None:
            return

        def _delete() -> None:
            self._delete(f"/edge/v1/sandboxes/{self._vm_id}", timeout=10.0)

        await asyncio.to_thread(_delete)
        self._vm_id = None

    async def __aenter__(self) -> "ChronoVMEnvironment":
        """Async context manager entry (calls initialize).

        Returns:
            Self.
        """
        await self.initialize()
        return self

    async def __aexit__(
        self,
        exc_type: type[BaseException] | None,
        exc_val: BaseException | None,
        exc_tb: TracebackType | None,
    ) -> None:
        """Async context manager exit (calls close).

        Args:
            exc_type: Exception type (if any).
            exc_val: Exception value (if any).
            exc_tb: Traceback (if any).
        """
        await self.close()