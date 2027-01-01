from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path
import sys
import types
from typing import Any

from omnigent.community.sandbox.chronovm import (
    ChronoVMConfig,
    ChronoVMSandboxLauncher,
    register_provider,
)


@dataclass
class _FakeHandle:
    vm_id: str

    def exec(self, cmd: str, *, timeout_secs: int | None = None) -> Any:
        return {"ok": True}

    def sleep(self) -> dict[str, Any]:
        return {"ok": True}

    def wake(self) -> dict[str, Any]:
        return {"ok": True}

    def stop(self) -> dict[str, Any]:
        return {"ok": True}


class _FakeClient:
    def __init__(self) -> None:
        self.calls: list[tuple[str, Any]] = []

    def create_sandbox(
        self, *, template: str = "base", vm_id: str | None = None, **extra: Any
    ) -> _FakeHandle:
        self.calls.append(("create", (template, vm_id, extra)))
        return _FakeHandle(vm_id=vm_id or "omni-test")

    def get_sandbox(self, vm_id: str) -> dict[str, Any]:
        self.calls.append(("get", vm_id))
        return {"vm_id": vm_id, "status": "running"}

    def stop_vm(self, vm_id: str) -> dict[str, Any]:
        self.calls.append(("stop_vm", vm_id))
        return {"ok": True}

    def _post(self, path: str, body: dict[str, Any]) -> dict[str, Any]:
        self.calls.append(("post", (path, body)))
        return {"ok": True, "daemon": {"ok": True, "clean_stdout": "SMP_OK:32\n"}}


def test_lifecycle_and_put(tmp_path: Path) -> None:
    fake = _FakeClient()
    launcher = ChronoVMSandboxLauncher(
        config=ChronoVMConfig(api_key="cvm_test"),
        client=fake,
    )
    launcher.prepare()
    sbx_id = launcher.provision("My Worker 1")
    assert sbx_id == "omni-my-worker-1"

    res = launcher.run(sbx_id, "echo SMP_OK:32")
    assert res.returncode == 0
    assert "SMP_OK:32" in res.stdout

    sample = tmp_path / "hello.txt"
    sample.write_text("hello chronovm", encoding="utf-8")
    launcher.put(sbx_id, sample, "/workspace/hello.txt")
    assert launcher.is_running(sbx_id) is True

    launcher.stop(sbx_id)
    launcher.resume(sbx_id)
    launcher.terminate(sbx_id)
    actions = [c[0] for c in fake.calls]
    assert actions == ["create", "post", "post", "get", "post", "post", "stop_vm"]


def test_register_provider_namespace_contract(monkeypatch: Any) -> None:
    @dataclass(frozen=True)
    class _Meta:
        name: str
        launcher_class: str
        config_model: type[object] | None = None
        managed_token_ttl_s: int | None = None
        manages_profiles: bool = False

    @dataclass(frozen=True)
    class _Contrib:
        name: str
        providers: dict[str, _Meta]

    mod_reg = types.ModuleType("omnigent.onboarding.sandboxes.registry")
    mod_reg.SandboxProviderMetadata = _Meta  # type: ignore[attr-defined]
    mod_reg.SandboxProviderContribution = _Contrib  # type: ignore[attr-defined]
    monkeypatch.setitem(sys.modules, "omnigent.onboarding", types.ModuleType("omnigent.onboarding"))
    monkeypatch.setitem(
        sys.modules,
        "omnigent.onboarding.sandboxes",
        types.ModuleType("omnigent.onboarding.sandboxes"),
    )
    monkeypatch.setitem(sys.modules, "omnigent.onboarding.sandboxes.registry", mod_reg)

    contrib = register_provider()
    assert contrib.name == "omnigent-chronovm"
    meta = contrib.providers["chronovm"]
    assert meta.name == "chronovm"
    assert meta.launcher_class.startswith("omnigent.community.sandbox.")
