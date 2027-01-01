"""Unit tests for nemo-gym-sandbox-chronovm (mypy --strict clean)."""

from __future__ import annotations

import asyncio
import base64
from pathlib import Path
from typing import Any

from nemo_gym_sandbox_chronovm import (
    ChronoVMProvider,
    SandboxResources,
    SandboxSpec,
    SandboxStatus,
    _ChronoVMEdgeTransport,
)


class _StubTransport(_ChronoVMEdgeTransport):
    def __init__(self) -> None:
        self.api_key = "cvm_test"
        self.base_url = "https://chronovm.com"
        self.timeout_s = 10.0
        self.max_retries = 0
        self.counter = 0
        self.requests: list[tuple[str, str, dict[str, Any] | None]] = []

    def request(
        self,
        method: str,
        path: str,
        payload: dict[str, Any] | None = None,
        *,
        timeout_s: float | None = None,
    ) -> dict[str, Any]:
        self.requests.append((method, path, payload))
        if method == "POST" and path == "/edge/v1/sandboxes":
            self.counter += 1
            return {"ok": True, "vm_id": f"sbx-ng-{self.counter}"}
        if path.endswith("/exec"):
            cmd = (payload or {}).get("command", "")
            if "base64 -w0" in cmd:
                return {"daemon": {"clean_stdout": base64.b64encode(b"downloaded-bytes").decode(), "stderr": "", "exit_code": 0}}
            return {"daemon": {"clean_stdout": "NEMO_OK\n", "stderr": "", "exit_code": 0}}
        if path.endswith("/checkpoint"):
            return {"checkpoint_id": "ck-ng-1"}
        if method == "GET" and path.startswith("/edge/v1/sandboxes/"):
            return {"status": "running"}
        return {"ok": True}


def test_nemo_gym_provider_full_contract(tmp_path: Path) -> None:
    async def _run() -> None:
        stub = _StubTransport()
        prov = ChronoVMProvider(transport=stub)
        assert prov.name == "chronovm"

        spec = SandboxSpec(
            image="ubuntu-24.04",
            workdir="/workspace",
            env={"RL_SEED": "42"},
            files={"/workspace/seed.txt": "hello"},
            resources=SandboxResources(cpu=4.0, memory_mib=4096),
        )
        handle = await prov.create(spec)
        assert handle.sandbox_id == "sbx-ng-1"
        assert await prov.status(handle) == SandboxStatus.RUNNING

        src = tmp_path / "in.bin"
        dst = tmp_path / "out.bin"
        src.write_bytes(b"upload-bytes")
        await prov.upload_file(handle, src, "/workspace/in.bin")
        await prov.download_file(handle, "/workspace/in.bin", dst)
        assert dst.read_bytes() == b"downloaded-bytes"

        res = await prov.exec(handle, "echo hi", env={"STEP": "1"})
        assert res.return_code == 0 and res.stdout == "NEMO_OK\n"

        snap = await prov.snapshot(handle, name="ng-base")
        assert snap == "ck-ng-1"
        await prov.wait_snapshot_ready(snap)
        assert len(await prov.list_snapshots("ng-")) == 1

        fork = await prov.create_from_snapshot(snap, spec)
        assert fork.sandbox_id == "sbx-ng-2"

        await prov.pause(handle)
        await prov.resume(handle)
        await prov.close(fork)
        await prov.close(handle)
        await prov.delete_snapshot(snap)
        await prov.aclose()

    asyncio.run(_run())
