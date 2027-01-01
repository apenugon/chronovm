"""Pydantic AI FunctionToolset backed by ChronoVM bare-metal Linux 6.12 KVM microVMs."""

from __future__ import annotations

import os
from typing import Any, Protocol

from chronovm.client import ChronoVMClient
from pydantic_ai.toolsets import FunctionToolset

DEFAULT_BASE_URL = "https://chronovm.com"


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


def _resolve_client(
    api_key: str | None,
    base_url: str | None,
    timeout: int,
    client: _ClientLike | None,
) -> _ClientLike:
    if client is not None:
        return client
    resolved_key = api_key or os.environ.get("CHRONOVM_API_KEY", "")
    if not resolved_key:
        raise ValueError(
            "ChronoVM API key required: pass api_key=... or set CHRONOVM_API_KEY "
            "(free $5 key at https://chronovm.com/studio?tab=billing&mode=register&utm_source=pypi_pydantic_ai_chronovm "
            "or POST https://chronovm.com/edge/v1/agent/trial)."
        )
    resolved_url = base_url or os.environ.get("CHRONOVM_EDGE_URL") or DEFAULT_BASE_URL
    return ChronoVMClient(base_url=resolved_url, api_key=resolved_key, timeout=timeout)


def _exec_json(
    client: _ClientLike,
    vm_id: str,
    cmd: str,
    timeout_secs: int,
) -> dict[str, Any]:
    data = client._post(
        f"/edge/v1/sandboxes/{vm_id}/exec",
        {"cmd": cmd, "timeout_secs": timeout_secs},
    )
    daemon = data.get("daemon", {})
    if not isinstance(daemon, dict):
        daemon = {}
    stdout = daemon.get("clean_stdout")
    if not isinstance(stdout, str):
        stdout = str(daemon.get("stdout", ""))
    return {
        "ok": bool(data.get("ok", False)) and bool(daemon.get("ok", True)),
        "vm_id": vm_id,
        "exit_code": int(daemon.get("exit_code", 0)),
        "stdout": stdout,
        "stderr": str(daemon.get("stderr", "")),
        "elapsed_ms": float(daemon.get("elapsed_ms", 0.0) or 0.0),
    }


def chronovm_toolset(
    *,
    api_key: str | None = None,
    base_url: str | None = None,
    default_template: str = "base",
    default_cpus: int = 2,
    default_mem_mb: int = 2048,
    timeout: int = 60,
    id: str = "chronovm",
    client: _ClientLike | None = None,
) -> FunctionToolset[Any]:
    """Create a Pydantic AI ``FunctionToolset`` with 7 ChronoVM KVM microVM tools."""
    toolset: FunctionToolset[Any] = FunctionToolset(id=id)

    def _get_client() -> _ClientLike:
        return _resolve_client(api_key, base_url, timeout, client)

    @toolset.tool_plain
    def chronovm_run_code(
        cmd: str,
        cpus: int = default_cpus,
        mem_mb: int = default_mem_mb,
        template: str = default_template,
        timeout_secs: int = 120,
    ) -> dict[str, Any]:
        """Run a shell or Python command in a fresh ChronoVM Linux 6.12 KVM microVM with automatic teardown.

        Args:
            cmd: Shell command to execute inside the isolated microVM.
            cpus: Number of vCPUs to allocate (1-32 on AMD Zen 5).
            mem_mb: Memory in MiB (256-65536).
            template: Sandbox template name (e.g. 'base', 'coding-agent').
            timeout_secs: Command execution timeout in seconds.
        """
        c = _get_client()
        sbx = c.create_sandbox(template=template, vcpus=cpus, memory_mb=mem_mb)
        vm_id = str(sbx.vm_id)
        try:
            return _exec_json(c, vm_id, cmd, timeout_secs)
        finally:
            c.stop_vm(vm_id)

    @toolset.tool_plain
    def chronovm_create_sandbox(
        template: str = default_template,
        cpus: int = default_cpus,
        mem_mb: int = default_mem_mb,
    ) -> dict[str, Any]:
        """Boot a persistent bare-metal ChronoVM Linux 6.12 KVM microVM and return its vm_id.

        Args:
            template: Sandbox template name (e.g. 'base', 'coding-agent').
            cpus: Number of vCPUs (1-32).
            mem_mb: Memory in MiB (256-65536).
        """
        c = _get_client()
        sbx = c.create_sandbox(template=template, vcpus=cpus, memory_mb=mem_mb)
        return {"ok": True, "vm_id": str(sbx.vm_id), "template": template, "cpus": cpus, "mem_mb": mem_mb}

    @toolset.tool_plain
    def chronovm_exec(
        vm_id: str,
        cmd: str,
        timeout_secs: int = 120,
    ) -> dict[str, Any]:
        """Execute a shell or Python command inside an existing ChronoVM KVM microVM.

        Args:
            vm_id: Target sandbox vm_id returned by chronovm_create_sandbox.
            cmd: Shell command to run.
            timeout_secs: Command execution timeout in seconds.
        """
        return _exec_json(_get_client(), vm_id, cmd, timeout_secs)

    @toolset.tool_plain
    def chronovm_scale(
        vm_id: str,
        cpus: int | None = None,
        mem_mb: int | None = None,
    ) -> dict[str, Any]:
        """Live-scale vCPUs and RAM of a running ChronoVM microVM with zero reboot (up to 32 vCPU / 64 GiB).

        Args:
            vm_id: Target sandbox vm_id.
            cpus: New vCPU count (1-32).
            mem_mb: New memory limit in MiB (256-65536).
        """
        return _get_client().scale_sandbox(vm_id, vcpus=cpus, mem_mib=mem_mb)

    @toolset.tool_plain
    def chronovm_sleep(vm_id: str) -> dict[str, Any]:
        """Freeze a running ChronoVM microVM at $0.00/hr while preserving full RAM + disk state.

        Args:
            vm_id: Target sandbox vm_id.
        """
        return _get_client()._post(f"/edge/v1/sandboxes/{vm_id}/sleep", {})

    @toolset.tool_plain
    def chronovm_wake(vm_id: str) -> dict[str, Any]:
        """Wake a frozen ChronoVM microVM in ~7 ms.

        Args:
            vm_id: Target sandbox vm_id.
        """
        return _get_client()._post(f"/edge/v1/sandboxes/{vm_id}/wake", {})

    @toolset.tool_plain
    def chronovm_delete_sandbox(vm_id: str) -> dict[str, Any]:
        """Destroy a ChronoVM KVM microVM cleanly.

        Args:
            vm_id: Target sandbox vm_id.
        """
        return _get_client().stop_vm(vm_id)

    return toolset


class ChronoVMToolset(FunctionToolset[Any]):
    """Convenience ``FunctionToolset`` subclass preloaded with ChronoVM KVM microVM tools."""

    def __init__(
        self,
        *,
        api_key: str | None = None,
        base_url: str | None = None,
        default_template: str = "base",
        default_cpus: int = 2,
        default_mem_mb: int = 2048,
        timeout: int = 60,
        id: str = "chronovm",
        client: _ClientLike | None = None,
    ) -> None:
        base = chronovm_toolset(
            api_key=api_key,
            base_url=base_url,
            default_template=default_template,
            default_cpus=default_cpus,
            default_mem_mb=default_mem_mb,
            timeout=timeout,
            id=id,
            client=client,
        )
        super().__init__(tools=list(base.tools.values()), id=id)
