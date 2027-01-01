"""ChronoVM bare-metal KVM microVM BaseToolSpec for LlamaIndex agents."""

from __future__ import annotations

import json
import os
from typing import Any, Protocol

from chronovm.client import ChronoVMClient
from llama_index.core.tools.tool_spec.base import BaseToolSpec

_DEFAULT_BASE_URL = "https://chronovm.com"


class _ClientLike(Protocol):
    def create_sandbox(
        self,
        *,
        template: str = "coding-agent",
        vm_id: str | None = None,
        **extra: Any,
    ) -> Any: ...
    def _post(self, path: str, payload: dict[str, Any]) -> dict[str, Any]: ...
    def scale_sandbox(
        self,
        vm_id: str,
        vcpus: int | None = None,
        mem_mib: int | None = None,
        net_mbps: int | None = None,
        disk_iops: int | None = None,
    ) -> dict[str, Any]: ...
    def stop_vm(self, vm_id: str) -> dict[str, Any]: ...


class ChronoVMToolSpec(BaseToolSpec):
    """LlamaIndex ToolSpec for hardware-isolated ChronoVM Linux 6.12 KVM microVMs.

    Exposes ``create_sandbox``, ``exec_command``, ``scale_sandbox``,
    ``sleep_sandbox``, ``wake_sandbox``, and ``delete_sandbox`` to any
    LlamaIndex ``FunctionAgent`` or ``AgentWorkflow``.
    """

    spec_functions = [
        "create_sandbox",
        "exec_command",
        "scale_sandbox",
        "sleep_sandbox",
        "wake_sandbox",
        "delete_sandbox",
    ]

    def __init__(
        self,
        *,
        api_key: str | None = None,
        base_url: str | None = None,
        client: _ClientLike | None = None,
    ) -> None:
        super().__init__()
        if client is not None:
            self._client: _ClientLike = client
            return
        resolved_key = api_key or os.environ.get("CHRONOVM_API_KEY", "")
        if not resolved_key:
            raise ValueError(
                "ChronoVM API key required: pass api_key=... or set CHRONOVM_API_KEY "
                "(free $5 key at https://chronovm.com/studio?tab=billing&mode=register&utm_source=pypi_llamaindex_chronovm "
                "or POST https://chronovm.com/edge/v1/agent/trial)."
            )
        resolved_url = (
            base_url or os.environ.get("CHRONOVM_EDGE_URL") or _DEFAULT_BASE_URL
        )
        self._client = ChronoVMClient(base_url=resolved_url, api_key=resolved_key)

    def create_sandbox(
        self,
        template: str = "base",
        vcpus: int = 4,
        mem_mib: int = 4096,
    ) -> str:
        """Create a hardware-isolated bare-metal Linux 6.12 KVM microVM sandbox.

        Args:
            template: MicroVM template (e.g. "base", "coding-agent", "smp-4vcpu").
            vcpus: Initial vCPU count (1..32).
            mem_mib: Initial RAM in MiB (256..65536).

        Returns:
            JSON string containing the new ``vm_id`` and boot metadata.
        """
        sbx = self._client.create_sandbox(
            template=template, vcpus=vcpus, memory_mb=mem_mib
        )
        return json.dumps(
            {"ok": True, "vm_id": str(sbx.vm_id), "template": template, "vcpus": vcpus, "mem_mib": mem_mib}
        )

    def exec_command(
        self,
        vm_id: str,
        cmd: str,
        timeout_secs: int = 120,
    ) -> str:
        """Execute a shell command inside an existing ChronoVM microVM sandbox.

        Args:
            vm_id: Sandbox identifier returned by ``create_sandbox``.
            cmd: Shell command to run inside the isolated Linux guest.
            timeout_secs: Command timeout in seconds (1..600).

        Returns:
            JSON string with ``exit_code``, ``stdout``, ``stderr``, and ``elapsed_ms``.
        """
        data = self._client._post(
            f"/edge/v1/sandboxes/{vm_id}/exec",
            {"cmd": cmd, "timeout_secs": timeout_secs},
        )
        daemon = data.get("daemon", {})
        if not isinstance(daemon, dict):
            daemon = {}
        stdout = daemon.get("clean_stdout")
        if not isinstance(stdout, str):
            stdout = str(daemon.get("stdout", ""))
        return json.dumps(
            {
                "ok": bool(data.get("ok", False)) and bool(daemon.get("ok", True)),
                "vm_id": vm_id,
                "exit_code": int(daemon.get("exit_code", 0)),
                "stdout": stdout,
                "stderr": str(daemon.get("stderr", "")),
                "elapsed_ms": float(daemon.get("elapsed_ms", 0.0) or 0.0),
            }
        )

    def scale_sandbox(
        self,
        vm_id: str,
        vcpus: int | None = None,
        mem_mib: int | None = None,
    ) -> str:
        """Scale CPU or RAM live with zero reboot (up to 32 vCPU / 64 GiB)."""
        res = self._client.scale_sandbox(vm_id, vcpus=vcpus, mem_mib=mem_mib)
        return json.dumps(res)

    def sleep_sandbox(self, vm_id: str) -> str:
        """Freeze a running sandbox at $0.00/hr idle cost preserving RAM + disk."""
        res = self._client._post(f"/edge/v1/sandboxes/{vm_id}/sleep", {})
        return json.dumps(res)

    def wake_sandbox(self, vm_id: str) -> str:
        """Resume a frozen sandbox with exact RAM + disk state in milliseconds."""
        res = self._client._post(f"/edge/v1/sandboxes/{vm_id}/wake", {})
        return json.dumps(res)

    def delete_sandbox(self, vm_id: str) -> str:
        """Stop and destroy a ChronoVM microVM sandbox."""
        res = self._client.stop_vm(vm_id)
        return json.dumps(res)
