"""ChronoVM bare-metal Linux 6.12 KVM microVM BaseTool implementations for CrewAI."""

from __future__ import annotations

import json
import os
from typing import Any, Literal, Protocol, Type

from chronovm.client import ChronoVMClient
from crewai.tools import BaseTool
from pydantic import BaseModel, Field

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


def _resolve_client(
    api_key: str | None,
    base_url: str | None,
    client: _ClientLike | None,
) -> _ClientLike:
    if client is not None:
        return client
    resolved_key = api_key or os.environ.get("CHRONOVM_API_KEY", "")
    if not resolved_key:
        raise ValueError(
            "ChronoVM API key required: pass api_key=... or set CHRONOVM_API_KEY "
            "(free $5 key at https://chronovm.com/studio?tab=billing&mode=register&utm_source=pypi_crewai_chronovm "
            "or POST https://chronovm.com/edge/v1/agent/trial)."
        )
    resolved_url = (
        base_url or os.environ.get("CHRONOVM_EDGE_URL") or _DEFAULT_BASE_URL
    )
    return ChronoVMClient(base_url=resolved_url, api_key=resolved_key)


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


class _CodeInterpreterArgs(BaseModel):
    cmd: str = Field(..., description="Shell or Python command to run inside an isolated Linux 6.12 KVM microVM.")
    vm_id: str | None = Field(default=None, description="Optional existing sandbox vm_id to reuse; if omitted, boots an ephemeral microVM and destroys it automatically.")
    template: str = Field(default="base", description="MicroVM template (e.g. 'base', 'coding-agent', 'smp-4vcpu').")
    vcpus: int = Field(default=4, ge=1, le=32, description="vCPU count (1..32).")
    mem_mib: int = Field(default=4096, ge=256, le=65536, description="RAM in MiB (256..65536).")
    timeout_secs: int = Field(default=120, ge=1, le=600, description="Execution timeout in seconds.")


class ChronoVMCodeInterpreterTool(BaseTool):
    """Run shell or Python code inside a hardware-isolated ChronoVM Linux KVM microVM."""

    name: str = "chronovm_code_interpreter"
    description: str = (
        "Execute shell or Python commands inside a hardware-isolated bare-metal Linux 6.12 KVM microVM. "
        "Pass only 'cmd' for an ephemeral sandbox with automatic teardown, or pass 'vm_id' to reuse a persistent sandbox."
    )
    args_schema: Type[BaseModel] = _CodeInterpreterArgs
    api_key: str | None = None
    base_url: str | None = None
    client: Any = None

    def _run(
        self,
        cmd: str,
        vm_id: str | None = None,
        template: str = "base",
        vcpus: int = 4,
        mem_mib: int = 4096,
        timeout_secs: int = 120,
    ) -> str:
        c = _resolve_client(self.api_key, self.base_url, self.client)
        ephemeral = vm_id is None
        target_id = vm_id
        if target_id is None:
            sbx = c.create_sandbox(template=template, vcpus=vcpus, memory_mb=mem_mib)
            target_id = str(sbx.vm_id)
        try:
            res = _exec_json(c, target_id, cmd, timeout_secs)
            res["ephemeral"] = ephemeral
            return json.dumps(res)
        finally:
            if ephemeral:
                c.stop_vm(target_id)


class _SandboxLifecycleArgs(BaseModel):
    action: Literal["create", "exec", "scale", "sleep", "wake", "delete"] = Field(
        ..., description="Lifecycle action to perform on a ChronoVM microVM sandbox."
    )
    vm_id: str | None = Field(default=None, description="Sandbox vm_id (required for all actions except 'create').")
    cmd: str | None = Field(default=None, description="Shell command (required for 'exec').")
    template: str = Field(default="base", description="MicroVM template (used for 'create').")
    vcpus: int | None = Field(default=None, ge=1, le=32, description="vCPU count (used for 'create' or 'scale').")
    mem_mib: int | None = Field(default=None, ge=256, le=65536, description="RAM in MiB (used for 'create' or 'scale').")
    timeout_secs: int = Field(default=120, ge=1, le=600, description="Execution timeout in seconds (used for 'exec').")


class ChronoVMSandboxTool(BaseTool):
    """Manage persistent ChronoVM Linux 6.12 KVM microVM sandboxes (create, exec, scale, sleep, wake, delete)."""

    name: str = "chronovm_sandbox"
    description: str = (
        "Create, execute commands in, live-scale (up to 32 vCPU / 64 GiB), freeze at $0/hr idle (sleep/wake), "
        "and delete hardware-isolated bare-metal Linux 6.12 KVM microVM sandboxes."
    )
    args_schema: Type[BaseModel] = _SandboxLifecycleArgs
    api_key: str | None = None
    base_url: str | None = None
    client: Any = None

    def _run(
        self,
        action: Literal["create", "exec", "scale", "sleep", "wake", "delete"],
        vm_id: str | None = None,
        cmd: str | None = None,
        template: str = "base",
        vcpus: int | None = None,
        mem_mib: int | None = None,
        timeout_secs: int = 120,
    ) -> str:
        c = _resolve_client(self.api_key, self.base_url, self.client)
        if action == "create":
            v = vcpus if vcpus is not None else 4
            m = mem_mib if mem_mib is not None else 4096
            sbx = c.create_sandbox(template=template, vcpus=v, memory_mb=m)
            return json.dumps({"ok": True, "vm_id": str(sbx.vm_id), "template": template, "vcpus": v, "mem_mib": m})
        if not vm_id:
            raise ValueError(f"vm_id is required for action={action!r}")
        if action == "exec":
            if not cmd:
                raise ValueError("cmd is required for action='exec'")
            return json.dumps(_exec_json(c, vm_id, cmd, timeout_secs))
        if action == "scale":
            return json.dumps(c.scale_sandbox(vm_id, vcpus=vcpus, mem_mib=mem_mib))
        if action == "sleep":
            return json.dumps(c._post(f"/edge/v1/sandboxes/{vm_id}/sleep", {}))
        if action == "wake":
            return json.dumps(c._post(f"/edge/v1/sandboxes/{vm_id}/wake", {}))
        if action == "delete":
            return json.dumps(c.stop_vm(vm_id))
        raise ValueError(f"Unsupported action: {action!r}")


def chronovm_tools(
    *,
    api_key: str | None = None,
    base_url: str | None = None,
) -> list[BaseTool]:
    """Return both ChronoVM CrewAI tools configured with shared credentials."""
    return [
        ChronoVMCodeInterpreterTool(api_key=api_key, base_url=base_url),
        ChronoVMSandboxTool(api_key=api_key, base_url=base_url),
    ]
