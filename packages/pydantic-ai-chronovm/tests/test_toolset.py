"""Unit tests for pydantic-ai-chronovm."""

from __future__ import annotations

from dataclasses import dataclass
from typing import Any

from pydantic_ai import Agent
from pydantic_ai.models.test import TestModel

from pydantic_ai_chronovm import ChronoVMToolset, chronovm_toolset


@dataclass
class _FakeSandbox:
    vm_id: str


class _FakeClient:
    def __init__(self) -> None:
        self.stopped: list[str] = []
        self.scaled: list[dict[str, Any]] = []
        self.posts: list[str] = []

    def create_sandbox(
        self,
        *,
        template: str = "coding-agent",
        vm_id: str | None = None,
        **extra: Any,
    ) -> _FakeSandbox:
        return _FakeSandbox(vm_id=vm_id or "vm-pai-1")

    def _post(self, path: str, payload: dict[str, Any]) -> dict[str, Any]:
        self.posts.append(path)
        if path.endswith("/sleep") or path.endswith("/wake"):
            return {"ok": True}
        cmd = str(payload.get("cmd", ""))
        return {
            "ok": True,
            "daemon": {
                "ok": True,
                "clean_stdout": f"ran:{cmd}\n",
                "stderr": "",
                "exit_code": 0,
                "elapsed_ms": 5.5,
            },
        }

    def scale_sandbox(
        self,
        vm_id: str,
        vcpus: int | None = None,
        mem_mib: int | None = None,
        net_mbps: int | None = None,
        disk_iops: int | None = None,
    ) -> dict[str, Any]:
        entry = {"vm_id": vm_id, "vcpus": vcpus, "mem_mib": mem_mib}
        self.scaled.append(entry)
        return entry

    def stop_vm(self, vm_id: str) -> dict[str, Any]:
        self.stopped.append(vm_id)
        return {"ok": True}


def test_toolset_registers_all_seven_tools() -> None:
    ts = chronovm_toolset(client=_FakeClient())
    assert set(ts.tools.keys()) == {
        "chronovm_run_code",
        "chronovm_create_sandbox",
        "chronovm_exec",
        "chronovm_scale",
        "chronovm_sleep",
        "chronovm_wake",
        "chronovm_delete_sandbox",
    }


def test_agent_runs_chronovm_run_code_via_test_model() -> None:
    client = _FakeClient()
    agent = Agent(
        TestModel(call_tools=["chronovm_run_code"]),
        toolsets=[ChronoVMToolset(client=client)],
    )
    res = agent.run_sync("Run a check in ChronoVM")
    assert "chronovm_run_code" in res.output
    assert client.stopped == ["vm-pai-1"]


def test_lifecycle_tools_directly() -> None:
    client = _FakeClient()
    ts = ChronoVMToolset(client=client)

    def call(name: str, **kwargs: Any) -> Any:
        fn: Any = ts.tools[name].function
        return fn(**kwargs)

    created = call("chronovm_create_sandbox", template="base", cpus=4, mem_mb=4096)
    assert created["vm_id"] == "vm-pai-1"
    exec_res = call("chronovm_exec", vm_id="vm-pai-1", cmd="uname -a")
    assert exec_res["stdout"] == "ran:uname -a\n"
    call("chronovm_scale", vm_id="vm-pai-1", cpus=8, mem_mb=8192)
    call("chronovm_sleep", vm_id="vm-pai-1")
    call("chronovm_wake", vm_id="vm-pai-1")
    call("chronovm_delete_sandbox", vm_id="vm-pai-1")
    assert client.scaled == [{"vm_id": "vm-pai-1", "vcpus": 8, "mem_mib": 8192}]
    assert any(p.endswith("/sleep") for p in client.posts)
    assert any(p.endswith("/wake") for p in client.posts)
    assert client.stopped == ["vm-pai-1"]
