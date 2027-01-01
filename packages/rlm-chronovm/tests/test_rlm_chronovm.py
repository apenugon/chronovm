from __future__ import annotations

from dataclasses import dataclass
import json
from typing import Any

from rlm_chronovm import ChronoVMREPL


@dataclass
class _FakeHandle:
    vm_id: str

    def exec(self, cmd: str, *, timeout_secs: int | None = None) -> Any:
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
        return _FakeHandle(vm_id="sbx-rlm-1")

    def stop_vm(self, vm_id: str) -> dict[str, Any]:
        self.calls.append(("stop_vm", vm_id))
        return {"ok": True}

    def _post(self, path: str, body: dict[str, Any]) -> dict[str, Any]:
        self.calls.append(("post", (path, body)))
        cmd = str(body.get("cmd", ""))
        if "rlm_chronovm_runner.py" in cmd:
            payload = json.dumps({"stdout": "42\n", "stderr": "", "locals": {"x": "42"}})
            return {"ok": True, "daemon": {"ok": True, "clean_stdout": payload + "\n"}}
        return {"ok": True, "daemon": {"ok": True, "clean_stdout": ""}}


def test_rlm_chronovm_lifecycle() -> None:
    fake = _FakeClient()
    with ChronoVMREPL(
        api_key="cvm_test",
        context_payload={"doc": "hello"},
        client=fake,
    ) as env:
        assert env.vm_id == "sbx-rlm-1"
        assert env.get_context_count() == 1
        idx = env.add_history([{"role": "user", "content": "hi"}])
        assert idx == 0
        assert env.get_history_count() == 1
        res = env.execute_code("x = 42\nprint(x)")
        assert res.stdout == "42\n"
        assert res.stderr == ""
        assert res.locals["x"] == "42"

    assert fake.calls[0][0] == "create"
    assert fake.calls[-1] == ("stop_vm", "sbx-rlm-1")
