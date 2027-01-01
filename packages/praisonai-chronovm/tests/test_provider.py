from __future__ import annotations

import asyncio
from typing import Any, Dict, List, Optional, Tuple

from praisonai_chronovm import (
    ChronoVMComputeProvider,
    ComputeConfig,
    InstanceStatus,
)


def test_compute_provider_lifecycle_and_capture() -> None:
    calls: List[Tuple[str, str, Optional[Dict[str, Any]]]] = []
    vm_status = {"value": "running"}

    def fake_transport(
        method: str,
        path: str,
        payload: Optional[Dict[str, Any]],
        _timeout: float,
    ) -> Dict[str, Any]:
        calls.append((method, path, payload))
        if method == "POST" and path == "/edge/v1/sandboxes":
            return {"ok": True, "vm_id": "sbx-praison-1"}
        if method == "POST" and path.endswith("/exec"):
            return {"ok": True, "daemon": {"clean_stdout": "42\n", "stderr": "", "exit_code": 0}}
        if method == "POST" and path.endswith("/checkpoint"):
            return {"ok": True, "checkpoint_id": "ck-praison-1"}
        if method == "POST" and path.endswith("/sleep"):
            vm_status["value"] = "sleeping"
            return {"ok": True, "status": "sleeping"}
        if method == "GET" and path.endswith("/sbx-praison-1"):
            return {"ok": True, "vm_id": "sbx-praison-1", "status": vm_status["value"]}
        if method == "POST" and path.endswith("/wake"):
            vm_status["value"] = "running"
            return {"ok": True, "status": "running"}
        if method == "DELETE":
            vm_status["value"] = "stopped"
            return {"ok": True}
        return {"ok": True}

    async def scenario() -> None:
        provider = ChronoVMComputeProvider(api_key="test-key", transport=fake_transport)
        assert provider.provider_name == "chronovm"
        assert provider.is_available is True

        info = await provider.provision(ComputeConfig(cpu=4, memory_mb=4096, idle_timeout_s=120))
        assert info.instance_id == "sbx-praison-1"
        assert info.status == InstanceStatus.RUNNING

        res = await provider.execute(info.instance_id, "echo 42")
        assert res == {"stdout": "42\n", "stderr": "", "exit_code": 0}

        ckpt = await provider.capture(info.instance_id, "def-v1")
        assert ckpt == "ck-praison-1"
        assert provider.has_capture("def-v1") is True

        # Wake on already-running VM must NOT call /wake
        await provider.wake(info.instance_id)
        assert sum(1 for _, p, _ in calls if p.endswith("/wake")) == 0

        # Sleep -> Idle -> Wake calls /wake -> Shutdown
        await provider.sleep(info.instance_id)
        st = await provider.get_status(info.instance_id)
        assert st.status == InstanceStatus.IDLE
        woke = await provider.wake(info.instance_id)
        assert woke.status == InstanceStatus.RUNNING
        assert sum(1 for _, p, _ in calls if p.endswith("/wake")) == 1

        await provider.shutdown(info.instance_id)
        assert sum(1 for m, _, _ in calls if m == "DELETE") == 1

    asyncio.run(scenario())
