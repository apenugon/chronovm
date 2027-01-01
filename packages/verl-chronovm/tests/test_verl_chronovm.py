"""Unit tests for verl-chronovm (mypy --strict clean)."""

from __future__ import annotations

import asyncio
from typing import Any

from verl_chronovm import ChronoVMSandboxTool, _EdgeHttp


class _StubHttp(_EdgeHttp):
    def __init__(self) -> None:
        self.api_key = "cvm_test"
        self.base_url = "https://chronovm.com"
        self.counter = 0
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
            self.counter += 1
            return {"ok": True, "vm_id": f"sbx-verl-{self.counter}"}
        if path.endswith("/exec"):
            return {"daemon": {"clean_stdout": "VERL_OK\n", "stderr": "", "exit_code": 0}}
        if path.endswith("/checkpoint"):
            return {"checkpoint_id": "ck-verl-1"}
        if method == "DELETE":
            self.deleted.append(path)
            return {"ok": True}
        return {"ok": True}


def test_verl_basetool_lifecycle_and_grpo_fork() -> None:
    async def _run() -> None:
        stub = _StubHttp()
        tool = ChronoVMSandboxTool(config={"vcpus": 4, "mem_mib": 2048}, http=stub)
        schema = tool.get_openai_tool_schema()
        assert schema["function"]["name"] == "chronovm_sandbox"

        iid, create_resp = await tool.create()
        assert "sbx-verl-1" in create_resp.text

        out, step_reward, metrics = await tool.execute(iid, {"code": "print(1 + 1)"})
        assert out.text == "VERL_OK"
        assert step_reward == 0.0
        assert metrics["exit_code"] == 0
        assert await tool.calc_reward(iid) == 1.0

        ckpt = await tool.checkpoint(iid, "grpo-root")
        assert ckpt == "ck-verl-1"

        fork_id, _ = await tool.create(template=ckpt)
        await tool.release(fork_id)
        await tool.release(iid)
        await tool.release(iid)  # idempotent
        assert len(stub.deleted) == 2

    asyncio.run(_run())
