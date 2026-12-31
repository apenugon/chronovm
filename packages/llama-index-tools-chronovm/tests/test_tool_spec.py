"""Unit tests for llama-index-tools-chronovm."""

from __future__ import annotations

import json
from dataclasses import dataclass
from typing import Any

import pytest
from llama_index_tools_chronovm import ChronoVMToolSpec


@dataclass
class _FakeSbx:
    vm_id: str = "sbx-li-1"


class _FakeClient:
    def __init__(self) -> None:
        self.calls: list[tuple[str, Any]] = []

    def create_sandbox(
        self,
        *,
        template: str = "coding-agent",
        vm_id: str | None = None,
        **extra: Any,
    ) -> _FakeSbx:
        self.calls.append(("create", (template, extra)))
        return _FakeSbx()

    def _post(self, path: str, payload: dict[str, Any]) -> dict[str, Any]:
        self.calls.append(("post", (path, payload)))
        if path.endswith("/exec"):
            return {
                "ok": True,
                "daemon": {
                    "ok": True,
                    "exit_code": 0,
                    "clean_stdout": "LI_OK\n",
                    "elapsed_ms": 5.2,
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
        self.calls.append(("scale", (vm_id, vcpus, mem_mib)))
        return {"ok": True, "vcpus": vcpus, "mem_mib": mem_mib}

    def stop_vm(self, vm_id: str) -> dict[str, Any]:
        self.calls.append(("stop", vm_id))
        return {"ok": True, "vm_id": vm_id}


def test_tool_spec_generates_six_llamaindex_tools() -> None:
    fake = _FakeClient()
    spec = ChronoVMToolSpec(client=fake)
    tools = spec.to_tool_list()
    names = [t.metadata.name for t in tools]
    assert names == [
        "create_sandbox",
        "exec_command",
        "scale_sandbox",
        "sleep_sandbox",
        "wake_sandbox",
        "delete_sandbox",
    ]


def test_tool_spec_roundtrip() -> None:
    fake = _FakeClient()
    spec = ChronoVMToolSpec(client=fake)
    created = json.loads(spec.create_sandbox(template="base", vcpus=4, mem_mib=4096))
    assert created["vm_id"] == "sbx-li-1"
    execed = json.loads(spec.exec_command("sbx-li-1", "echo hi"))
    assert execed["exit_code"] == 0 and execed["stdout"] == "LI_OK\n"
    scaled = json.loads(spec.scale_sandbox("sbx-li-1", vcpus=8, mem_mib=8192))
    assert scaled["vcpus"] == 8
    assert json.loads(spec.sleep_sandbox("sbx-li-1"))["ok"] is True
    assert json.loads(spec.wake_sandbox("sbx-li-1"))["ok"] is True
    assert json.loads(spec.delete_sandbox("sbx-li-1"))["ok"] is True


def test_requires_api_key(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.delenv("CHRONOVM_API_KEY", raising=False)
    with pytest.raises(ValueError, match="ChronoVM API key required"):
        ChronoVMToolSpec()
