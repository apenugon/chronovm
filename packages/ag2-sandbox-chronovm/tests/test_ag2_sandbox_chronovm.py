from __future__ import annotations

import asyncio
import base64
from pathlib import PurePosixPath
from typing import Any

import pytest

from ag2_sandbox_chronovm import ChronoVMSandbox, _EdgeHttp


class _FakeHttp(_EdgeHttp):
    def __init__(self) -> None:
        super().__init__(api_key="cvm_test", base_url="https://chronovm.com")
        self.calls: list[tuple[str, str, dict[str, Any] | None]] = []

    def request(
        self,
        method: str,
        path: str,
        payload: dict[str, Any] | None = None,
        *,
        timeout_s: float = 60.0,
    ) -> dict[str, Any]:
        _ = timeout_s
        self.calls.append((method, path, payload))
        if method == "POST" and path == "/edge/v1/sandboxes":
            return {"vm_id": "sbx-ag2-child" if (payload and "template" in payload) else "sbx-ag2-1"}
        if method == "POST" and path.endswith("/checkpoint"):
            return {"checkpoint_id": "ck-ag2-1"}
        if method == "POST" and path.endswith("/exec"):
            cmd = str((payload or {}).get("command", ""))
            if "base64 <" in cmd:
                return {"daemon": {"clean_stdout": base64.b64encode(b"ag2-ok\n").decode("ascii"), "stderr": "", "exit_code": 0}}
            return {"daemon": {"clean_stdout": "AG2_OK\n", "stderr": "", "exit_code": 0}}
        return {"ok": True}


def test_ag2_sandbox_lifecycle_env_files_and_fork() -> None:
    async def run() -> None:
        fake = _FakeHttp()
        async with ChronoVMSandbox(http=fake) as sbx:
            assert sbx.workdir == PurePosixPath("/workspace")
            res = await sbx.exec(["echo", "AG2_OK"], env={"AG2_MODE": "test"})
            assert res.exit_code == 0 and res.output.strip() == "AG2_OK"

            await sbx.put_file(PurePosixPath("sub/a.txt"), b"ag2-ok\n")
            assert await sbx.get_file(PurePosixPath("sub/a.txt")) == b"ag2-ok\n"
            await sbx.remove_file(PurePosixPath("sub/a.txt"))

            with pytest.raises(ValueError):
                await sbx.put_file(PurePosixPath("/etc/passwd"), b"nope")
            with pytest.raises(ValueError):
                await sbx.put_file(PurePosixPath("../escape.txt"), b"nope")
            with pytest.raises(ValueError):
                await sbx.exec(["echo", "hi"], env={"BAD-KEY": "1"})

            ckpt = await sbx.checkpoint("snap")
            assert ckpt == "ck-ag2-1"
            child = await sbx.fork(ckpt)
            assert child.vm_id == "sbx-ag2-child"
            await child.aclose()

            await sbx.pause()
            await sbx.resume()

        routes = [(m, p) for m, p, _ in fake.calls]
        assert ("POST", "/edge/v1/sandboxes/sbx-ag2-1/checkpoint") in routes
        assert ("POST", "/edge/v1/sandboxes/sbx-ag2-1/sleep") in routes
        assert ("POST", "/edge/v1/sandboxes/sbx-ag2-1/wake") in routes
        assert ("DELETE", "/edge/v1/sandboxes/sbx-ag2-child") in routes
        assert ("DELETE", "/edge/v1/sandboxes/sbx-ag2-1") in routes

    asyncio.run(run())
