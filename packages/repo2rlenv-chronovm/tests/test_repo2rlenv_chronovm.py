"""Unit tests for repo2rlenv-chronovm (mypy --strict clean)."""

from __future__ import annotations

import base64
from pathlib import Path
from typing import Any

import pytest

from repo2rlenv_chronovm import ChronoVMWorker, RemoteCommandError, WorkerSpec, _EdgeHttp


class _StubHttp(_EdgeHttp):
    def __init__(self) -> None:
        self.api_key = "cvm_test"
        self.base_url = "https://chronovm.com"
        self.counter = 0
        self.calls: list[tuple[str, str, dict[str, Any] | None]] = []

    def request(
        self,
        method: str,
        path: str,
        payload: dict[str, Any] | None = None,
        *,
        timeout_s: float = 60.0,
    ) -> dict[str, Any]:
        self.calls.append((method, path, payload))
        if method == "POST" and path == "/edge/v1/sandboxes":
            self.counter += 1
            return {"ok": True, "vm_id": f"sbx-r2rl-{self.counter}"}
        if path.endswith("/exec"):
            cmd = (payload or {}).get("command", "")
            if "base64 -w0" in cmd:
                return {"daemon": {"clean_stdout": base64.b64encode(b"artifact-bytes").decode(), "stderr": "", "exit_code": 0}}
            if "fail-cmd" in cmd:
                return {"daemon": {"clean_stdout": "secret-token-value", "stderr": "err", "exit_code": 2}}
            return {"daemon": {"clean_stdout": "R2RL_OK\n", "stderr": "", "exit_code": 0}}
        if path.endswith("/checkpoint"):
            return {"checkpoint_id": "ck-r2rl-1"}
        return {"ok": True}


def test_worker_lifecycle_upload_download_and_redacted_errors(tmp_path: Path) -> None:
    stub = _StubHttp()
    spec = WorkerSpec(name="repo2rl-test", cpus=4, memory_mb=4096)
    worker = ChronoVMWorker.create(spec, http=stub)
    assert worker.id == "sbx-r2rl-1"

    res = worker.exec(["echo", "ok"], env={"RL_TASK": "1"}).checked("echo")
    assert res.stdout == "R2RL_OK\n"

    src = tmp_path / "in.bin"
    dst = tmp_path / "out.bin"
    src.write_bytes(b"hello-bin")
    worker.upload(src, "/work/in.bin")
    worker.download("/work/in.bin", dst)
    assert dst.read_bytes() == b"artifact-bytes"

    snap = worker.snapshot("base-env")
    assert snap == "ck-r2rl-1"

    fork = ChronoVMWorker.create(WorkerSpec(name="fork-1", snapshot_id=snap), http=stub)
    assert fork.id == "sbx-r2rl-2"

    with pytest.raises(RemoteCommandError) as exc_info:
        worker.exec(["fail-cmd"]).checked("build")
    assert "secret-token-value" not in str(exc_info.value)

    worker.terminate()
    worker.terminate()  # idempotent
    fork.terminate()
