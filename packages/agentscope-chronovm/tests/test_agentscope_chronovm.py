from __future__ import annotations

import asyncio
import base64
from dataclasses import dataclass
from typing import Any

import pytest

from agentscope_chronovm import ChronoVMWorkspace


@dataclass
class _FakeHandle:
    vm_id: str

    def stop(self) -> dict[str, Any]:
        return {"ok": True}


class _FakeClient:
    def __init__(self) -> None:
        self.calls: list[tuple[str, Any]] = []
        self.status = "running"

    def create_sandbox(
        self, *, template: str = "base", vm_id: str | None = None, **extra: Any
    ) -> _FakeHandle:
        self.calls.append(("create", (template, vm_id, extra)))
        return _FakeHandle(vm_id="sbx-as-1")

    def get_sandbox(self, vm_id: str) -> dict[str, Any]:
        self.calls.append(("get", vm_id))
        return {"vm_id": vm_id, "status": self.status}

    def stop_vm(self, vm_id: str) -> dict[str, Any]:
        self.calls.append(("stop_vm", vm_id))
        return {"ok": True}

    def _post(self, path: str, body: dict[str, Any]) -> dict[str, Any]:
        self.calls.append(("post", (path, body)))
        if path.endswith("/sleep"):
            self.status = "sleeping"
            return {"ok": True}
        if path.endswith("/wake"):
            self.status = "running"
            return {"ok": True}
        cmd = str(body.get("cmd", ""))
        if "missing.txt" in cmd:
            return {"ok": False, "daemon": {"ok": False, "clean_stdout": "__CHRONOVM_ENOENT__\n", "exit_code": 2}}
        if "base64 -w 0" in cmd:
            b64 = base64.b64encode(b"hello agentscope").decode("ascii")
            return {"ok": True, "daemon": {"ok": True, "clean_stdout": b64 + "\n"}}
        return {"ok": True, "daemon": {"ok": True, "clean_stdout": "AS_OK\n"}}


def test_agentscope_chronovm_lifecycle() -> None:
    async def _run() -> None:
        fake = _FakeClient()
        ws = ChronoVMWorkspace(api_key="cvm_test", client=fake)
        backend = await ws.initialize()
        assert ws.vm_id == "sbx-as-1"

        await backend.write_file("/workspace/a.txt", b"hello agentscope")
        assert await backend.read_file("/workspace/a.txt") == b"hello agentscope"
        with pytest.raises(FileNotFoundError):
            await backend.read_file("/workspace/missing.txt")

        res = await backend.exec_shell(["echo", "AS_OK"])
        assert res.returncode == 0
        assert res.stdout == b"AS_OK\n"

        await ws.close()
        assert fake.status == "sleeping"
        await ws.initialize()
        assert fake.status == "running"
        await ws.destroy()
        assert fake.calls[-1] == ("stop_vm", "sbx-as-1")

    asyncio.run(_run())
