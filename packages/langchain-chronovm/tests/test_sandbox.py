"""Unit tests for langchain-chronovm ChronoVMSandbox."""

from __future__ import annotations

import base64
from dataclasses import dataclass, field
from typing import Any

import pytest
from langchain_chronovm import ChronoVMSandbox


@dataclass
class _FakeExecResult:
    ok: bool = True
    stdout: str = ""
    raw: dict[str, Any] = field(default_factory=dict)


class _FakeSandbox:
    def __init__(self, vm_id: str = "sbx-unit-1") -> None:
        self.vm_id = vm_id
        self.commands: list[tuple[str, int | None]] = []
        self.files: dict[str, bytearray] = {}
        self.stopped = False
        self.slept = False
        self.scaled: dict[str, int | None] = {}

    def exec(
        self,
        cmd: str,
        *,
        idempotency_key: str | None = None,
        timeout_secs: int | None = None,
    ) -> _FakeExecResult:
        self.commands.append((cmd, timeout_secs))
        if cmd.startswith("mkdir -p "):
            path = cmd.split(": > ")[-1].strip("'")
            self.files[path] = bytearray()
            return _FakeExecResult(raw={"daemon": {"exit_code": 0, "clean_stdout": ""}})
        if "| base64 -d >> " in cmd:
            b64_part = cmd.split("printf '%s' ")[1].split(" | base64")[0].strip("'")
            path = cmd.split(">> ")[-1].strip("'")
            self.files.setdefault(path, bytearray()).extend(base64.b64decode(b64_part))
            return _FakeExecResult(raw={"daemon": {"exit_code": 0, "clean_stdout": ""}})
        if "__CVM_ENOENT__" in cmd:
            path = cmd.split("if [ ! -e ")[1].split(" ];")[0].strip("'")
            if path not in self.files:
                return _FakeExecResult(
                    ok=False,
                    raw={"daemon": {"exit_code": 2, "clean_stdout": "__CVM_ENOENT__\n"}},
                )
            encoded = base64.b64encode(bytes(self.files[path])).decode("ascii")
            return _FakeExecResult(
                raw={"daemon": {"exit_code": 0, "clean_stdout": encoded}}
            )
        if cmd == "fail":
            return _FakeExecResult(
                ok=False,
                raw={"daemon": {"exit_code": 42, "clean_stdout": "", "stderr": "boom"}},
            )
        return _FakeExecResult(
            raw={"daemon": {"exit_code": 0, "clean_stdout": f"ran:{cmd}\n"}}
        )

    def scale(
        self,
        vcpus: int | None = None,
        mem_mib: int | None = None,
        net_mbps: int | None = None,
        disk_iops: int | None = None,
    ) -> dict[str, Any]:
        self.scaled = {"vcpus": vcpus, "mem_mib": mem_mib}
        return {"ok": True}

    def sleep(self) -> dict[str, Any]:
        self.slept = True
        return {"ok": True}

    def wake(self) -> dict[str, Any]:
        self.slept = False
        return {"ok": True}

    def stop(self) -> dict[str, Any]:
        self.stopped = True
        return {"ok": True}


def test_execute_and_exit_code() -> None:
    fake = _FakeSandbox("sbx-42")
    with ChronoVMSandbox(sandbox=fake, timeout=30) as sb:
        assert sb.id == "sbx-42"
        ok = sb.execute("echo hi")
        assert ok.exit_code == 0
        assert ok.output == "ran:echo hi\n"
        bad = sb.execute("fail", timeout=5)
        assert bad.exit_code == 42
        assert "boom" in bad.output
    assert fake.stopped is True


def test_upload_and_download_roundtrip_and_validation() -> None:
    fake = _FakeSandbox()
    sb = ChronoVMSandbox(sandbox=fake)
    payload = b"\x00\x01hello chronovm\xff"
    up = sb.upload_files([("relative.txt", b"x"), ("/workspace/bin.dat", payload)])
    assert up[0].error == "invalid_path"
    assert up[1].error is None

    dl = sb.download_files(["relative.txt", "/workspace/missing.dat", "/workspace/bin.dat"])
    assert dl[0].error == "invalid_path"
    assert dl[1].error == "file_not_found"
    assert dl[2].error is None
    assert dl[2].content == payload


def test_scale_and_sleep_helpers() -> None:
    fake = _FakeSandbox()
    sb = ChronoVMSandbox(sandbox=fake)
    sb.scale(vcpus=8, mem_mib=8192)
    assert fake.scaled == {"vcpus": 8, "mem_mib": 8192}
    sb.sleep()
    assert fake.slept is True
    sb.wake()
    assert fake.slept is False
    sb.close()
    sb.close()  # idempotent
    assert fake.stopped is True


def test_create_requires_api_key(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.delenv("CHRONOVM_API_KEY", raising=False)
    with pytest.raises(ValueError, match="ChronoVM API key required"):
        ChronoVMSandbox.create()
