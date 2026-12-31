"""Unit tests for crewai-chronovm tools."""

from __future__ import annotations

import json
from dataclasses import dataclass
from typing import Any

import pytest
from crewai_chronovm import ChronoVMCodeInterpreterTool, ChronoVMSandboxTool, chronovm_tools


@dataclass
class _FakeSbx:
    vm_id: str = "sbx-crew-1"


class _FakeClient:
    def __init__(self) -> None:
        self.stopped: list[str] = []
        self.scaled: list[tuple[str, int | None, int | None]] = []

    def create_sandbox(
        self,
        *,
        template: str = "coding-agent",
        vm_id: str | None = None,
        **extra: Any,
    ) -> _FakeSbx:
        return _FakeSbx()

    def _post(self, path: str, payload: dict[str, Any]) -> dict[str, Any]:
        if path.endswith("/exec"):
            return {
                "ok": True,
                "daemon": {
                    "ok": True,
                    "exit_code": 0,
                    "clean_stdout": f"ran:{payload['cmd']}\n",
                    "elapsed_ms": 4.5,
                },
            }
        return {"ok": True, "path": path}

    def scale_sandbox(
        self,
        vm_id: str,
        vcpus: int | None = None,
        mem_mib: int | None = None,
        net_mbps: int | None = None,
        disk_iops: int | None = None,
    ) -> dict[str, Any]:
        self.scaled.append((vm_id, vcpus, mem_mib))
        return {"ok": True, "vcpus": vcpus, "mem_mib": mem_mib}

    def stop_vm(self, vm_id: str) -> dict[str, Any]:
        self.stopped.append(vm_id)
        return {"ok": True, "vm_id": vm_id}


def test_code_interpreter_ephemeral_auto_cleanup() -> None:
    fake = _FakeClient()
    tool = ChronoVMCodeInterpreterTool(client=fake)
    out = json.loads(tool.run(cmd="echo hello"))
    assert out["ok"] is True
    assert out["stdout"] == "ran:echo hello\n"
    assert out["ephemeral"] is True
    assert fake.stopped == ["sbx-crew-1"]


def test_sandbox_lifecycle_tool() -> None:
    fake = _FakeClient()
    tool = ChronoVMSandboxTool(client=fake)
    created = json.loads(tool.run(action="create", template="base", vcpus=4, mem_mib=4096))
    vm_id = created["vm_id"]
    execed = json.loads(tool.run(action="exec", vm_id=vm_id, cmd="uname -a"))
    assert execed["exit_code"] == 0
    scaled = json.loads(tool.run(action="scale", vm_id=vm_id, vcpus=8, mem_mib=8192))
    assert scaled["vcpus"] == 8
    assert json.loads(tool.run(action="sleep", vm_id=vm_id))["ok"] is True
    assert json.loads(tool.run(action="wake", vm_id=vm_id))["ok"] is True
    assert json.loads(tool.run(action="delete", vm_id=vm_id))["ok"] is True
    assert fake.stopped == [vm_id]


def test_chronovm_tools_helper_and_missing_key(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.delenv("CHRONOVM_API_KEY", raising=False)
    tools = chronovm_tools()
    assert len(tools) == 2
    with pytest.raises(ValueError, match="ChronoVM API key required"):
        tools[0].run(cmd="echo fail")
