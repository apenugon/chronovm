"""Unit tests for bernstein-sandbox-chronovm (mypy --strict clean)."""

from __future__ import annotations

import asyncio
import base64
from dataclasses import dataclass, field
from typing import Any

import pytest

from bernstein_sandbox_chronovm import (
    ChronoVMSandboxBackend,
    SandboxCapability,
    _EdgeClient,
)


@dataclass
class _FakeManifest:
    workdir: str = "/workspace"
    env: dict[str, str] = field(default_factory=lambda: {"APP_ENV": "test"})
    files: dict[str, bytes] = field(default_factory=lambda: {"seed.txt": b"seed-data"})


class _StubEdgeClient(_EdgeClient):
    def __init__(self) -> None:
        self.api_key = "cvm_test"
        self.base_url = "https://chronovm.com"
        self.timeout_s = 10.0
        self.counter = 0
        self.deleted: list[str] = []
        self.commands: list[tuple[str, str]] = []

    def create_vm(
        self,
        *,
        image: str = "ubuntu-24.04",
        vcpus: int = 2,
        memory_mb: int = 2048,
        from_snapshot: str | None = None,
    ) -> str:
        self.counter += 1
        return f"sbx-bern-{self.counter}"

    def exec_shell(
        self,
        vm_id: str,
        command: str,
        *,
        timeout_s: float | None = None,
    ) -> tuple[int, bytes, bytes]:
        self.commands.append((vm_id, command))
        if "base64 -w0" in command:
            if "missing.bin" in command:
                return 44, b"", b""
            return 0, base64.b64encode(b"\x00\xffhello"), b""
        if "ls -1A" in command:
            return 0, b"b.txt\na.txt\n", b""
        return 0, b"EXEC_OK\n", b""

    def checkpoint_vm(self, vm_id: str) -> str:
        return f"ckpt-{vm_id}"

    def delete_vm(self, vm_id: str) -> None:
        self.deleted.append(vm_id)


def test_backend_capabilities_and_lifecycle() -> None:
    async def _run() -> None:
        stub = _StubEdgeClient()
        backend = ChronoVMSandboxBackend(client=stub)
        assert backend.name == "chronovm"
        assert SandboxCapability.SNAPSHOT in backend.capabilities
        assert SandboxCapability.FILE_RW in backend.capabilities
        assert SandboxCapability.EXEC in backend.capabilities

        session = await backend.create(_FakeManifest(), {"vcpus": 4})
        assert session.backend_name == "chronovm"
        assert session.session_id == "sbx-bern-1"
        assert session.removal_evidence is not None
        assert session.removal_evidence["vm_id"] == "sbx-bern-1"

        raw = await session.read("data.bin")
        assert raw == b"\x00\xffhello"

        entries = await session.ls(".")
        assert entries == ["a.txt", "b.txt"]

        res = await session.exec(["echo", "hi"], env={"EXTRA": "1"})
        assert res.exit_code == 0
        assert res.stdout == b"EXEC_OK\n"

        snap = await session.snapshot()
        assert snap == "ckpt-sbx-bern-1"

        resumed = await backend.resume(snap)
        assert resumed.session_id == "sbx-bern-2"

        await backend.destroy(session)
        await backend.destroy(session)  # idempotent
        await backend.destroy(resumed)
        assert stub.deleted == ["sbx-bern-1", "sbx-bern-2"]

    asyncio.run(_run())


def test_missing_file_and_stdin_guardrails() -> None:
    async def _run() -> None:
        stub = _StubEdgeClient()
        backend = ChronoVMSandboxBackend(client=stub)
        session = await backend.create(_FakeManifest(files={}))
        with pytest.raises(FileNotFoundError):
            await session.read("missing.bin")
        with pytest.raises(NotImplementedError):
            await session.exec(["cat"], stdin=b"abc")
        await backend.destroy(session)

    asyncio.run(_run())
