from __future__ import annotations

from typing import Any, Dict, List, Optional, Tuple

from miles_openenv_chronovm import ChronoVMMilesProvider, template_alias


def test_template_alias_is_deterministic_and_digest_sensitive() -> None:
    a1 = template_alias("tb2/hello-world", ["echo setup"], image="base")
    a2 = template_alias("tb2/hello-world", ["echo setup"], image="base")
    a3 = template_alias("tb2/hello-world", ["echo changed"], image="base")
    assert a1 == a2
    assert a1 != a3


def test_ensure_template_and_fork_episode_lifecycle() -> None:
    calls: List[Tuple[str, str, Optional[Dict[str, Any]]]] = []
    create_seq = {"n": 0}

    def fake_transport(
        method: str,
        path: str,
        payload: Optional[Dict[str, Any]],
        _timeout: float,
    ) -> Dict[str, Any]:
        calls.append((method, path, payload))
        if method == "POST" and path == "/edge/v1/sandboxes":
            create_seq["n"] += 1
            return {"ok": True, "vm_id": f"sbx-miles-{create_seq['n']}"}
        if method == "POST" and path.endswith("/exec"):
            return {"ok": True, "daemon": {"clean_stdout": "ok\n", "stderr": "", "exit_code": 0}}
        if method == "POST" and path.endswith("/checkpoint"):
            return {"ok": True, "checkpoint_id": "ck-tb2-1"}
        if method == "DELETE":
            return {"ok": True}
        return {"ok": True}

    provider = ChronoVMMilesProvider(api_key="test-key", transport=fake_transport)
    ckpt = provider.ensure_task_template("tb2-task-1", ["mkdir -p /workspace/tb2 && echo 1 > /workspace/tb2/ready"])
    assert ckpt == "ck-tb2-1"
    # Second call hits cache without creating a builder VM
    assert provider.ensure_task_template("tb2-task-1", ["mkdir -p /workspace/tb2 && echo 1 > /workspace/tb2/ready"]) == "ck-tb2-1"
    assert create_seq["n"] == 1

    with provider.create_task_sandbox(ckpt)[0] as sbx:
        res = sbx.exec("cat /workspace/tb2/ready")
        assert res.exit_code == 0 and res.stdout == "ok\n"

    # Both builder VM and episode VM were cleaned up via DELETE
    assert sum(1 for m, _, _ in calls if m == "DELETE") == 2
