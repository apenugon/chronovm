from __future__ import annotations

import base64
from pathlib import Path
from typing import Any

from openhands_workspace_chronovm import ChronoVMWorkspace, _EdgeHttp


class _FakeHttp(_EdgeHttp):
    def __init__(self) -> None:
        super().__init__(api_key="cvm_test_key", base_url="https://chronovm.com")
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
            vm_id = "sbx-oh-child" if (payload and "template" in payload) else "sbx-oh-1"
            return {"vm_id": vm_id}
        if method == "POST" and path.endswith("/exec"):
            cmd = str((payload or {}).get("command", ""))
            if "base64 -w0" in cmd:
                return {"daemon": {"clean_stdout": base64.b64encode(b"hello-oh\n").decode("ascii"), "stderr": "", "exit_code": 0}}
            if "git status --porcelain" in cmd:
                return {"daemon": {"clean_stdout": " M app.py\n?? new.py\n", "stderr": "", "exit_code": 0}}
            if "git show HEAD:" in cmd:
                return {"daemon": {"clean_stdout": "old\n", "stderr": "", "exit_code": 0}}
            if "cat " in cmd:
                return {"daemon": {"clean_stdout": "new\n", "stderr": "", "exit_code": 0}}
            return {"daemon": {"clean_stdout": "ok\n", "stderr": "", "exit_code": 0}}
        if method == "POST" and path.endswith("/checkpoint"):
            return {"checkpoint_id": "ck-oh-1"}
        return {"ok": True}


def test_workspace_lifecycle_files_git_pause_and_fork(tmp_path: Path) -> None:
    fake = _FakeHttp()
    src = tmp_path / "in.txt"
    src.write_text("hello-oh\n")
    dst = tmp_path / "out.txt"

    with ChronoVMWorkspace(working_dir="/workspace", http=fake) as ws:
        assert ws.vm_id == "sbx-oh-1"
        res = ws.execute_command("echo hi")
        assert res.exit_code == 0 and res.stdout == "ok\n" and not res.timeout_occurred

        up = ws.file_upload(src, "/workspace/in.txt")
        assert up.success and up.file_size == 9
        dn = ws.file_download("/workspace/in.txt", dst)
        assert dn.success and dst.read_text() == "hello-oh\n"

        changes = ws.git_changes("/workspace")
        assert [(c.status, c.path) for c in changes] == [("UPDATED", "app.py"), ("ADDED", "new.py")]
        diff = ws.git_diff("/workspace/app.py")
        assert diff.original == "old\n" and diff.modified == "new\n"

        ckpt = ws.checkpoint("pre-patch")
        assert ckpt == "ck-oh-1"
        with ws.fork(ckpt) as child:
            assert child.vm_id == "sbx-oh-child"

        ws.pause()
        ws.resume()

    paths = [(m, p) for m, p, _ in fake.calls]
    assert ("POST", "/edge/v1/sandboxes/sbx-oh-1/checkpoint") in paths
    assert ("POST", "/edge/v1/sandboxes/sbx-oh-1/sleep") in paths
    assert ("POST", "/edge/v1/sandboxes/sbx-oh-1/wake") in paths
    assert ("DELETE", "/edge/v1/sandboxes/sbx-oh-child") in paths
    assert ("DELETE", "/edge/v1/sandboxes/sbx-oh-1") in paths
