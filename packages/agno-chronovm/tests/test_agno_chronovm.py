"""Unit tests for agno-chronovm (zero-dependency, mypy --strict clean)."""

from __future__ import annotations

from dataclasses import dataclass, field
from typing import Any

import pytest

from agno_chronovm import ChronoVMClient, ChronoVMTools, ExecResult


@dataclass
class _FakeAgent:
    session_state: dict[str, Any] = field(default_factory=dict)


class _StubClient(ChronoVMClient):
    def __init__(self) -> None:
        self.api_key = "cvm_test_key"
        self.base_url = "https://chronovm.com"
        self.timeout_s = 10.0
        self.calls: list[tuple[str, Any]] = []
        self.counter = 0

    def create_sandbox(
        self,
        *,
        image: str = "ubuntu-24.04",
        vcpus: int = 2,
        memory_mb: int = 2048,
        from_snapshot: str | None = None,
    ) -> str:
        self.counter += 1
        vm_id = f"sbx-stub-{self.counter}"
        self.calls.append(("create", {"image": image, "vcpus": vcpus, "memory_mb": memory_mb, "from_snapshot": from_snapshot}))
        return vm_id

    def exec_command(self, vm_id: str, command: str) -> ExecResult:
        self.calls.append(("exec", {"vm_id": vm_id, "command": command}))
        return ExecResult(stdout="OK\n", stderr="", exit_code=0, raw={"ok": True})

    def create_snapshot(self, vm_id: str, name: str | None = None) -> str:
        self.calls.append(("snapshot", {"vm_id": vm_id, "name": name}))
        return "snap-stub-1"

    def sleep_sandbox(self, vm_id: str) -> dict[str, Any]:
        self.calls.append(("sleep", {"vm_id": vm_id}))
        return {"status": "sleeping"}

    def wake_sandbox(self, vm_id: str) -> dict[str, Any]:
        self.calls.append(("wake", {"vm_id": vm_id}))
        return {"status": "running"}

    def delete_sandbox(self, vm_id: str) -> dict[str, Any]:
        self.calls.append(("delete", {"vm_id": vm_id}))
        return {"deleted": True}


def test_toolkit_registers_all_agno_tools() -> None:
    stub = _StubClient()
    tk = ChronoVMTools(client=stub)
    names = {fn.__name__ for fn in tk.tools}
    expected = {
        "run_code",
        "run_shell_command",
        "create_file",
        "read_file",
        "list_files",
        "delete_file",
        "change_directory",
        "snapshot_sandbox",
        "fork_sandbox",
        "pause_sandbox",
        "resume_sandbox",
        "delete_sandbox",
    }
    assert expected.issubset(names)


def test_session_state_lifecycle_and_file_ops() -> None:
    stub = _StubClient()
    agent = _FakeAgent()
    tk = ChronoVMTools(client=stub, workdir="/workspace")

    out = tk.run_code("print(6 * 7)", agent=agent)
    assert out == "OK"
    assert agent.session_state["chronovm_sandbox_id"] == "sbx-stub-1"

    tk.change_directory("app", agent=agent)
    assert agent.session_state["chronovm_workdir"] == "/workspace/app"

    tk.create_file("hello.txt", "hi chronovm", agent=agent)
    tk.read_file("hello.txt", agent=agent)
    tk.list_files(agent=agent)
    tk.delete_file("hello.txt", agent=agent)

    snap_id = tk.snapshot_sandbox(name="base", agent=agent)
    assert snap_id == "snap-stub-1"

    fork_id = tk.fork_sandbox(snap_id, vcpus=8)
    assert fork_id == "sbx-stub-2"

    assert "Paused" in tk.pause_sandbox(agent=agent)
    assert "Resumed" in tk.resume_sandbox(agent=agent)
    assert "Deleted" in tk.delete_sandbox(agent=agent)
    assert "chronovm_sandbox_id" not in agent.session_state


def test_unsupported_language_raises() -> None:
    stub = _StubClient()
    tk = ChronoVMTools(client=stub)
    with pytest.raises(ValueError, match="Unsupported language"):
        tk.run_code("puts 1", language="ruby")


def test_context_manager_cleans_up() -> None:
    stub = _StubClient()
    with ChronoVMTools(client=stub) as tk:
        assert tk.sandbox_id == "sbx-stub-1"
    assert tk.sandbox_id is None
    assert stub.calls[-1] == ("delete", {"vm_id": "sbx-stub-1"})
