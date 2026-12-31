"""Unit tests for smolagents-chronovm."""

from __future__ import annotations

import base64
import contextlib
import io
import json
from dataclasses import dataclass
from typing import Any

import pytest
from smolagents import FinalAnswerTool
from smolagents.utils import AgentError

from smolagents_chronovm import ChronoVMExecutor, ChronoVMSandboxTool


@dataclass
class _FakeSandbox:
    vm_id: str


class _FakeClient:
    def __init__(self) -> None:
        self.ns: dict[str, Any] = {}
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
        return _FakeSandbox(vm_id=vm_id or "vm-smol-1")

    def _post(self, path: str, payload: dict[str, Any]) -> dict[str, Any]:
        self.posts.append(path)
        if path.endswith("/sleep") or path.endswith("/wake"):
            return {"ok": True}
        cmd = str(payload.get("cmd", ""))
        if "REPL_READY" in cmd:
            return {"ok": True, "daemon": {"ok": True, "clean_stdout": "REPL_READY\n", "exit_code": 0}}
        if "_cvm_smol_cli.py" in cmd:
            b64 = cmd.split()[-1].strip("'\"")
            code = base64.b64decode(b64).decode("utf-8")
            if "importlib.util" in code and "pip" in code:
                body = json.dumps(
                    {
                        "output": None,
                        "logs": "",
                        "is_final": False,
                        "final_encoded": None,
                        "error": None,
                    }
                )
                return {"ok": True, "daemon": {"ok": True, "clean_stdout": body, "exit_code": 0}}
            buf = io.StringIO()
            try:
                with contextlib.redirect_stdout(buf):
                    exec(code, self.ns, self.ns)
                body = json.dumps(
                    {
                        "output": None,
                        "logs": buf.getvalue(),
                        "is_final": False,
                        "final_encoded": None,
                        "error": None,
                    }
                )
            except BaseException as exc:
                if type(exc).__name__ == "FinalAnswerException":
                    body = json.dumps(
                        {
                            "output": None,
                            "logs": buf.getvalue(),
                            "is_final": True,
                            "final_encoded": getattr(exc, "value", None),
                            "error": None,
                        }
                    )
                else:
                    body = json.dumps(
                        {
                            "output": None,
                            "logs": buf.getvalue(),
                            "is_final": False,
                            "final_encoded": None,
                            "error": {
                                "name": type(exc).__name__,
                                "value": str(exc),
                                "traceback": "",
                            },
                        }
                    )
            return {"ok": True, "daemon": {"ok": True, "clean_stdout": body, "exit_code": 0}}
        return {"ok": True, "daemon": {"ok": True, "clean_stdout": f"ran:{cmd}\n", "exit_code": 0}}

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


def test_executor_state_variables_and_final_answer() -> None:
    client = _FakeClient()
    with ChronoVMExecutor(client=client) as ex:
        ex.send_tools({"final_answer": FinalAnswerTool()})
        ex.send_variables({"x": 7})
        out1 = ex("y = x * 6\nprint(y)")
        assert out1.is_final_answer is False
        assert out1.logs.strip() == "42"
        out2 = ex("final_answer(y)")
        assert out2.is_final_answer is True
        assert out2.output == 42
        ex.scale(cpus=8, mem_mb=8192)
        ex.sleep()
        ex.wake()
    assert client.stopped == ["vm-smol-1"]
    assert client.scaled == [{"vm_id": "vm-smol-1", "vcpus": 8, "mem_mib": 8192}]
    assert any(p.endswith("/sleep") for p in client.posts)
    assert any(p.endswith("/wake") for p in client.posts)


def test_executor_raises_agent_error() -> None:
    client = _FakeClient()
    with ChronoVMExecutor(client=client) as ex:
        with pytest.raises(AgentError, match="ZeroDivisionError"):
            ex("1 / 0")


def test_sandbox_tool_exec_and_teardown() -> None:
    client = _FakeClient()
    tool = ChronoVMSandboxTool(client=client)
    out = tool.forward(command="echo hi", cpus=4)
    assert out == "ran:echo hi"
    assert client.stopped == ["vm-smol-1"]
