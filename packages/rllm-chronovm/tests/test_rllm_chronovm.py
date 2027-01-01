from __future__ import annotations

import asyncio
from dataclasses import dataclass
import json
from typing import Any

from rllm_chronovm import ChronoVMRemoteRuntime, ChronoVMRuntimeConfig, TaskSubmission


@dataclass
class _FakeHandle:
    vm_id: str

    def stop(self) -> dict[str, Any]:
        return {"ok": True}


class _FakeClient:
    def __init__(self) -> None:
        self.created = 0
        self.stopped: list[str] = []

    def create_sandbox(
        self, *, template: str = "base", vm_id: str | None = None, **extra: Any
    ) -> _FakeHandle:
        self.created += 1
        return _FakeHandle(vm_id=f"sbx-rllm-{self.created}")

    def stop_vm(self, vm_id: str) -> dict[str, Any]:
        self.stopped.append(vm_id)
        return {"ok": True}

    def _post(self, path: str, body: dict[str, Any]) -> dict[str, Any]:
        payload = json.dumps({"reward": 1.0, "passed": True})
        return {"ok": True, "daemon": {"ok": True, "clean_stdout": payload + "\n"}}


def test_rllm_chronovm_parallel_rollouts() -> None:
    fake = _FakeClient()
    rt = ChronoVMRemoteRuntime(
        ChronoVMRuntimeConfig(api_key="cvm_test", max_concurrency=4),
        client=fake,
    )
    subs = [
        TaskSubmission(
            task={"command": "echo ok"},
            session_id=f"sess-{i}",
            task_id="grpo-group-1",
            inference_url="http://127.0.0.1:8000/v1",
        )
        for i in range(3)
    ]
    results = asyncio.run(rt.execute_tasks(subs, timeout=30.0))
    assert len(results) == 3
    assert all(r.finished and r.reward == 1.0 and r.task_id == "grpo-group-1" for r in results)
    assert len(fake.stopped) == 3
    rt.shutdown()
