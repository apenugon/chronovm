from __future__ import annotations

import asyncio
from typing import Any, Dict, List, Optional, Tuple

from shepherd_sandbox_chronovm import ChronoVMSandbox


def test_checkpoint_revert_and_cleanup() -> None:
    calls: List[Tuple[str, str, Optional[Dict[str, Any]]]] = []
    seq = {"n": 0}

    def fake_transport(
        method: str,
        path: str,
        payload: Optional[Dict[str, Any]],
        _timeout: float,
    ) -> Dict[str, Any]:
        calls.append((method, path, payload))
        if method == "POST" and path == "/edge/v1/sandboxes":
            seq["n"] += 1
            return {"ok": True, "vm_id": f"sbx-sh-{seq['n']}"}
        if method == "POST" and path.endswith("/checkpoint"):
            return {"ok": True, "checkpoint_id": "ck-step1"}
        if method == "POST" and path.endswith("/exec"):
            return {"ok": True, "daemon": {"clean_stdout": "ok\n", "exit_code": 0}}
        return {"ok": True}

    async def scenario() -> None:
        async with ChronoVMSandbox(api_key="test-key", transport=fake_transport) as sbx:
            assert sbx.sandbox_id == "sbx-sh-1"
            r1 = await sbx.exec("echo hi")
            assert r1.exit_code == 0 and r1.stdout == "ok\n"
            cp = await sbx.checkpoint("step1")
            assert cp.checkpoint_id == "ck-step1"
            new_id = await sbx.revert("step1")
            assert new_id == "sbx-sh-2"
            assert sbx.sandbox_id == "sbx-sh-2"
            assert len(sbx.trajectory) == 1

        # Both original VM (on revert) and reverted VM (on __aexit__) deleted
        deleted = [p for m, p, _ in calls if m == "DELETE"]
        assert deleted == ["/edge/v1/sandboxes/sbx-sh-1", "/edge/v1/sandboxes/sbx-sh-2"]

    asyncio.run(scenario())
