"""Unit tests for swerex-chronovm (mypy --strict clean)."""

from __future__ import annotations

import asyncio
import base64
from pathlib import Path
from typing import Any

from swerex_chronovm import (
    BashAction,
    ChronoVMDeployment,
    CloseBashSessionRequest,
    Command,
    CreateBashSessionRequest,
    ReadFileRequest,
    UploadRequest,
    WriteFileRequest,
    _EdgeHttp,
)


class _StubHttp(_EdgeHttp):
    def __init__(self) -> None:
        self.api_key = "cvm_test"
        self.base_url = "https://chronovm.com"
        self.deleted: list[str] = []

    def request(
        self,
        method: str,
        path: str,
        payload: dict[str, Any] | None = None,
        *,
        timeout_s: float = 60.0,
    ) -> dict[str, Any]:
        if method == "POST" and path == "/edge/v1/sandboxes":
            return {"ok": True, "vm_id": "sbx-swerex-1"}
        if path.endswith("/exec"):
            cmd = (payload or {}).get("command", "")
            if "echo ALIVE" in cmd:
                return {"daemon": {"clean_stdout": "ALIVE\n", "stderr": "", "exit_code": 0}}
            if "base64 -w0" in cmd:
                return {"daemon": {"clean_stdout": base64.b64encode(b"swerex-content").decode(), "stderr": "", "exit_code": 0}}
            return {"daemon": {"clean_stdout": "REX_OK\n", "stderr": "", "exit_code": 0}}
        if path.endswith("/checkpoint"):
            return {"checkpoint_id": "ck-rex-1"}
        if method == "DELETE":
            self.deleted.append(path)
            return {"ok": True}
        return {"ok": True}


def test_swerex_deployment_and_runtime_contract(tmp_path: Path) -> None:
    async def _run() -> None:
        stub = _StubHttp()
        dep = ChronoVMDeployment(http=stub)
        assert not bool(await dep.is_alive())
        await dep.start()
        assert bool(await dep.is_alive())

        rt = dep.runtime
        await rt.create_session(CreateBashSessionRequest(session="main"))
        obs = await rt.run_in_session(BashAction(command="pytest", session="main"))
        assert obs.exit_code == 0 and obs.output == "REX_OK\n"

        await rt.write_file(WriteFileRequest(path="/testbed/a.txt", content="swerex-content"))
        rd = await rt.read_file(ReadFileRequest(path="/testbed/a.txt"))
        assert rd.content == "swerex-content"

        up = tmp_path / "patch.diff"
        up.write_text("diff --git", encoding="utf-8")
        await rt.upload(UploadRequest(source_path=str(up), target_path="/testbed/patch.diff"))

        res = await rt.execute(Command(command="echo hi"))
        assert res.exit_code == 0

        ckpt = await dep.checkpoint("rex-snap")
        assert ckpt == "ck-rex-1"

        await rt.close_session(CloseBashSessionRequest(session="main"))
        await dep.stop()
        await dep.stop()  # idempotent
        assert len(stub.deleted) == 1

    asyncio.run(_run())
