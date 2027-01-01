"""Unit tests for minisweagent-chronovm (mypy --strict clean)."""

from __future__ import annotations

from typing import Any

from minisweagent_chronovm import ChronoVMEnvironment, _EdgeHttp


class _StubHttp(_EdgeHttp):
    def __init__(self) -> None:
        self.api_key = "cvm_test"
        self.base_url = "https://chronovm.com"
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
            return {"ok": True, "vm_id": "sbx-mswe-1"}
        if path.endswith("/exec"):
            return {"daemon": {"clean_stdout": "MSWE_OK\n", "stderr": "", "exit_code": 0}}
        if path.endswith("/checkpoint"):
            return {"checkpoint_id": "ck-mswe-1"}
        return {"ok": True}


def test_environment_lifecycle_and_serialization() -> None:
    stub = _StubHttp()
    with ChronoVMEnvironment(
        http_client=stub,
        image="ubuntu-24.04",
        vcpus=4,
        mem_mib=4096,
        cwd="/testbed",
        env={"SWE_ENV": "1"},
        api_key="secret-must-be-redacted",
    ) as env:
        assert env.vm_id == "sbx-mswe-1"
        res = env.execute({"command": "pytest -q"})
        assert res["returncode"] == 0
        assert res["output"] == "MSWE_OK\n"
        assert res["exception_info"] == ""

        ckpt = env.checkpoint("repo-ready")
        assert ckpt == "ck-mswe-1"

        tv = env.get_template_vars()
        assert "api_key" not in tv
        assert tv["vm_id"] == "sbx-mswe-1"

        ser = env.serialize()
        assert "api_key" not in ser["info"]["config"]["environment"]

    assert env.vm_id is None
    assert stub.calls[-1][0] == "DELETE"
