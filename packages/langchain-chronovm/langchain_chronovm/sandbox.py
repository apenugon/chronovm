"""ChronoVM bare-metal KVM microVM sandbox backend for LangChain Deep Agents."""

from __future__ import annotations

import base64
import os
import shlex
from types import TracebackType
from typing import Any, Protocol

from chronovm.client import ChronoVMClient
from deepagents.backends.protocol import (
    ExecuteResponse,
    FileDownloadResponse,
    FileUploadResponse,
)
from deepagents.backends.sandbox import BaseSandbox

_DEFAULT_BASE_URL = "https://chronovm.com"
_DEFAULT_TIMEOUT_SECS = 120
_UPLOAD_CHUNK_BYTES = 48 * 1024


class _ExecResultLike(Protocol):
    @property
    def ok(self) -> bool: ...
    @property
    def stdout(self) -> str: ...
    @property
    def raw(self) -> dict[str, Any]: ...


class _TracksSandboxLike(Protocol):
    @property
    def vm_id(self) -> str: ...
    def exec(
        self,
        cmd: str,
        *,
        idempotency_key: str | None = None,
        timeout_secs: int | None = None,
    ) -> _ExecResultLike: ...
    def scale(
        self,
        vcpus: int | None = None,
        mem_mib: int | None = None,
        net_mbps: int | None = None,
        disk_iops: int | None = None,
    ) -> dict[str, Any]: ...
    def sleep(self) -> dict[str, Any]: ...
    def wake(self) -> dict[str, Any]: ...
    def stop(self) -> dict[str, Any]: ...


def _extract_output_and_exit_code(res: _ExecResultLike) -> tuple[str, int]:
    """Extract clean stdout/stderr and integer exit code from ChronoVM exec response."""
    daemon = res.raw.get("daemon", {})
    if not isinstance(daemon, dict):
        daemon = {}

    clean_stdout = daemon.get("clean_stdout")
    if isinstance(clean_stdout, str):
        output = clean_stdout
    else:
        output = res.stdout or ""

    stderr = daemon.get("stderr")
    if isinstance(stderr, str) and stderr.strip():
        if output and not output.endswith("\n"):
            output += "\n"
        output += stderr

    raw_code = daemon.get("exit_code")
    if isinstance(raw_code, int):
        exit_code = raw_code
    else:
        exit_code = 0 if res.ok else 1

    return output, exit_code


class ChronoVMSandbox(BaseSandbox):
    """ChronoVM bare-metal Linux 6.12 KVM microVM backend for LangChain Deep Agents.

    Conforms to ``deepagents.backends.sandbox.BaseSandbox`` /
    ``SandboxBackendProtocol``. Inherits ``read``, ``write``, ``edit``,
    ``ls_info``, ``grep_raw``, and ``glob_info`` from ``BaseSandbox`` and backs
    command execution and binary file transfers with ChronoVM's Edge API.
    """

    def __init__(
        self,
        *,
        sandbox: _TracksSandboxLike,
        timeout: int = _DEFAULT_TIMEOUT_SECS,
        close_on_exit: bool = True,
    ) -> None:
        self._sandbox = sandbox
        self._default_timeout = timeout
        self._close_on_exit = close_on_exit
        self._closed = False

    @classmethod
    def create(
        cls,
        *,
        api_key: str | None = None,
        base_url: str | None = None,
        template: str = "base",
        vcpus: int = 4,
        mem_mib: int = 4096,
        timeout: int = _DEFAULT_TIMEOUT_SECS,
        close_on_exit: bool = True,
    ) -> ChronoVMSandbox:
        """Provision a new bare-metal Linux 6.12 KVM microVM on ChronoVM.

        Args:
            api_key: ChronoVM API key (``cvm_org_*`` or ``cvm_trk_*``). Defaults to
                ``CHRONOVM_API_KEY`` environment variable.
            base_url: ChronoVM Edge URL. Defaults to ``CHRONOVM_EDGE_URL`` or
                ``https://chronovm.com``.
            template: Sandbox template (e.g. ``"base"``, ``"coding-agent"``,
                ``"smp-4vcpu"``).
            vcpus: Initial vCPU count (1..32).
            mem_mib: Initial RAM in MiB (256..65536).
            timeout: Default command timeout in seconds.
            close_on_exit: Whether ``__exit__`` stops and deletes the microVM.
        """
        resolved_key = api_key or os.environ.get("CHRONOVM_API_KEY", "")
        if not resolved_key:
            raise ValueError(
                "ChronoVM API key required: pass api_key=... or set CHRONOVM_API_KEY "
                "(mint a free $5 key at https://chronovm.com/studio?tab=billing&mode=register or "
                "POST https://chronovm.com/edge/v1/agent/trial)."
            )
        resolved_url = (
            base_url or os.environ.get("CHRONOVM_EDGE_URL") or _DEFAULT_BASE_URL
        )
        client = ChronoVMClient(base_url=resolved_url, api_key=resolved_key)
        sbx = client.create_sandbox(
            template=template,
            vcpus=vcpus,
            memory_mb=mem_mib,
        )
        return cls(sandbox=sbx, timeout=timeout, close_on_exit=close_on_exit)

    @property
    def id(self) -> str:
        """Return the ChronoVM sandbox identifier (``vm_id``)."""
        return self._sandbox.vm_id

    def execute(
        self,
        command: str,
        *,
        timeout: int | None = None,
    ) -> ExecuteResponse:
        """Execute a shell command inside the bare-metal KVM microVM."""
        effective_timeout = timeout if timeout is not None else self._default_timeout
        res = self._sandbox.exec(command, timeout_secs=effective_timeout)
        output, exit_code = _extract_output_and_exit_code(res)
        return ExecuteResponse(
            output=output,
            exit_code=exit_code,
            truncated=False,
        )

    def upload_files(self, files: list[tuple[str, bytes]]) -> list[FileUploadResponse]:
        """Upload raw bytes to absolute paths inside the microVM."""
        responses: list[FileUploadResponse] = []
        for path, content in files:
            if not path.startswith("/"):
                responses.append(FileUploadResponse(path=path, error="invalid_path"))
                continue
            qpath = shlex.quote(path)
            parent = os.path.dirname(path) or "/"
            qparent = shlex.quote(parent)
            # Create parent dirs and truncate target file atomically
            init_res = self.execute(f"mkdir -p {qparent} && : > {qpath}")
            if init_res.exit_code != 0:
                responses.append(
                    FileUploadResponse(path=path, error="permission_denied")
                )
                continue
            upload_failed = False
            for offset in range(0, len(content), _UPLOAD_CHUNK_BYTES):
                chunk_b64 = base64.b64encode(
                    content[offset : offset + _UPLOAD_CHUNK_BYTES]
                ).decode("ascii")
                chunk_res = self.execute(
                    f"printf '%s' {shlex.quote(chunk_b64)} | base64 -d >> {qpath}"
                )
                if chunk_res.exit_code != 0:
                    upload_failed = True
                    break
            if upload_failed:
                responses.append(
                    FileUploadResponse(path=path, error="permission_denied")
                )
            else:
                responses.append(FileUploadResponse(path=path, error=None))
        return responses

    def download_files(self, paths: list[str]) -> list[FileDownloadResponse]:
        """Download raw bytes from absolute paths inside the microVM."""
        responses: list[FileDownloadResponse] = []
        for path in paths:
            if not path.startswith("/"):
                responses.append(
                    FileDownloadResponse(path=path, content=None, error="invalid_path")
                )
                continue
            qpath = shlex.quote(path)
            res = self.execute(
                f"if [ ! -e {qpath} ]; then echo __CVM_ENOENT__; exit 2; "
                f"elif [ -d {qpath} ]; then echo __CVM_EISDIR__; exit 3; "
                f"else base64 -w 0 {qpath}; fi"
            )
            if res.exit_code == 2 or "__CVM_ENOENT__" in res.output:
                responses.append(
                    FileDownloadResponse(
                        path=path, content=None, error="file_not_found"
                    )
                )
                continue
            if res.exit_code == 3 or "__CVM_EISDIR__" in res.output:
                responses.append(
                    FileDownloadResponse(
                        path=path, content=None, error="is_directory"
                    )
                )
                continue
            if res.exit_code != 0:
                responses.append(
                    FileDownloadResponse(
                        path=path, content=None, error="permission_denied"
                    )
                )
                continue
            try:
                raw_bytes = base64.b64decode(res.output.strip(), validate=False)
                responses.append(
                    FileDownloadResponse(path=path, content=raw_bytes, error=None)
                )
            except Exception:
                responses.append(
                    FileDownloadResponse(
                        path=path, content=None, error="permission_denied"
                    )
                )
        return responses

    def scale(
        self,
        *,
        vcpus: int | None = None,
        mem_mib: int | None = None,
        net_mbps: int | None = None,
        disk_iops: int | None = None,
    ) -> dict[str, Any]:
        """Vertically scale CPU, RAM (virtio-balloon), network, or IOPS with zero reboot."""
        return self._sandbox.scale(
            vcpus=vcpus, mem_mib=mem_mib, net_mbps=net_mbps, disk_iops=disk_iops
        )

    def sleep(self) -> dict[str, Any]:
        """Freeze running RAM + disk state at $0.00/hr idle cost."""
        return self._sandbox.sleep()

    def wake(self) -> dict[str, Any]:
        """Resume exact frozen RAM + disk state in milliseconds."""
        return self._sandbox.wake()

    def close(self) -> None:
        """Idempotently stop and destroy the ChronoVM microVM."""
        if not self._closed:
            self._closed = True
            self._sandbox.stop()

    def __enter__(self) -> ChronoVMSandbox:
        return self

    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> None:
        if self._close_on_exit:
            self.close()
