from __future__ import annotations

from dataclasses import dataclass
from typing import Any

from hermes_chronovm import ChronoVMTerminalProvider, register


@dataclass
class _FakeHandle:
    vm_id: str

    def stop(self) -> dict[str, Any]:
        return {"ok": True}


class _FakeClient:
    def __init__(self) -> None:
        self.calls: list[tuple[str, Any]] = []

    def create_sandbox(
        self, *, template: str = "base", vm_id: str | None = None, **extra: Any
    ) -> _FakeHandle:
        self.calls.append(("create", (template, vm_id, extra)))
        return _FakeHandle(vm_id=vm_id or "sbx-hermes-1")

    def stop_vm(self, vm_id: str) -> dict[str, Any]:
        self.calls.append(("stop_vm", vm_id))
        return {"ok": True}

    def _post(self, path: str, body: dict[str, Any]) -> dict[str, Any]:
        self.calls.append(("post", (path, body)))
        return {"ok": True, "daemon": {"ok": True, "clean_stdout": "HERMES_OK\n"}}


class _FakePluginContext:
    def __init__(self) -> None:
        self.registered: list[Any] = []

    def register_terminal_environment_provider(self, provider: Any) -> None:
        self.registered.append(provider)


def test_hermes_chronovm_provider_and_register() -> None:
    ctx = _FakePluginContext()
    p = register(ctx)
    assert len(ctx.registered) == 1
    assert p.name == "chronovm"
    assert "CHRONOVM_API_KEY" in p.strip_env_keys
    assert p.is_remote is True and p.is_container is True

    fake = _FakeClient()
    provider = ChronoVMTerminalProvider(client=fake)
    assert provider.is_available() is True
    env = provider.create_environment(
        cwd="/workspace",
        timeout=60,
        task_id="Session 1",
        container_config={"container_cpu": 4, "container_memory": 4},
        unknown_future_kwarg="ignored",
    )
    assert env.cwd == "/workspace"
    assert env.get_temp_dir() == "/tmp"
    res = env.execute("echo HERMES_OK")
    assert res["returncode"] == 0
    assert res["output"] == "HERMES_OK\n"
    env.cleanup()
    assert fake.calls[-1][0] == "stop_vm"
