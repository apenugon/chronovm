"""Unit tests for harbor-chronovm (mypy --strict clean)."""

from __future__ import annotations

import asyncio
import base64
import io
import tarfile
from pathlib import Path
from typing import Any

from harbor_chronovm import ChronoVMEnvironment, _EdgeHttp


class _StubHttp(_EdgeHttp):
    def __init__(self) -> None:
        self.api_key = "cvm_test"
        self.base_url = "https://chronovm.com"
        self.slept = False
        self.deleted = False

    def request(
        self,
        method: str,
        path: str,
        payload: dict[str, Any] | None = None,
        *,
        timeout_s: float = 60.0,
    ) -> dict[str, Any]:
        if method == "POST" and path == "/edge/v1/sandboxes":
            return {"ok": True, "vm_id": "sbx-harbor-1"}
        if path.endswith("/exec"):
            cmd = (payload or {}).get("command", "")
            if "tar -czf -" in cmd:
                buf = io.BytesIO()
                with tarfile.open(fileobj=buf, mode="w:gz") as tf:
                    info = tarfile.TarInfo("out.txt")
                    data = b"harbor-dir"
                    info.size = len(data)
                    tf.addfile(info, io.BytesIO(data))
                return {"daemon": {"clean_stdout": base64.b64encode(buf.getvalue()).decode(), "stderr": "", "exit_code": 0}}
            if "base64 -w0" in cmd:
                return {"daemon": {"clean_stdout": base64.b64encode(b"harbor-file").decode(), "stderr": "", "exit_code": 0}}
            return {"daemon": {"clean_stdout": "HARBOR_OK\n", "stderr": "", "exit_code": 0}}
        if path.endswith("/checkpoint"):
            return {"checkpoint_id": "ck-harbor-1"}
        if path.endswith("/sleep"):
            self.slept = True
            return {"status": "sleeping"}
        if method == "DELETE":
            self.deleted = True
            return {"ok": True}
        return {"ok": True}


def test_harbor_environment_full_contract(tmp_path: Path) -> None:
    async def _run() -> None:
        stub = _StubHttp()
        env = ChronoVMEnvironment(http=stub)
        assert env.type() == "chronovm"
        await env.start(force_build=False)
        assert env.vm_id == "sbx-harbor-1"

        res = await env.exec("pytest -q", env={"TB_SEED": "1"})
        assert res.return_code == 0 and res.stdout == "HARBOR_OK\n"

        f_in = tmp_path / "in.txt"
        f_out = tmp_path / "out.txt"
        f_in.write_bytes(b"hello")
        await env.upload_file(f_in, "/app/in.txt")
        await env.download_file("/app/in.txt", f_out)
        assert f_out.read_bytes() == b"harbor-file"

        d_in = tmp_path / "src_dir"
        d_out = tmp_path / "dst_dir"
        d_in.mkdir()
        (d_in / "a.txt").write_text("hi", encoding="utf-8")
        await env.upload_dir(d_in, "/app/dir")
        await env.download_dir("/app/dir", d_out)
        assert (d_out / "out.txt").read_bytes() == b"harbor-dir"

        assert await env.is_dir("/app/dir")
        assert await env.is_file("/app/in.txt")
        assert await env.checkpoint("tb-base") == "ck-harbor-1"

        await env.stop(delete=False)
        assert stub.slept
        await env.stop(delete=True)
        assert stub.deleted

    asyncio.run(_run())
