from __future__ import annotations

from typing import Any, Dict, List, Optional, Tuple

from camel_chronovm import ChronoVMInterpreter, InterpreterError


def test_camel_interpreter_run_sleep_wake_close() -> None:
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
            return {"ok": True, "vm_id": "sbx-camel-1"}
        if method == "POST" and path.endswith("/exec"):
            return {"ok": True, "daemon": {"clean_stdout": "hello-camel\n", "stderr": "", "exit_code": 0}}
        if method == "POST" and path.endswith("/sleep"):
            vm_status["value"] = "sleeping"
            return {"ok": True, "status": "sleeping"}
        if method == "GET" and path.endswith("/sbx-camel-1"):
            return {"ok": True, "vm_id": "sbx-camel-1", "status": vm_status["value"]}
        if method == "POST" and path.endswith("/wake"):
            vm_status["value"] = "running"
            return {"ok": True, "status": "running"}
        return {"ok": True}

    with ChronoVMInterpreter(api_key="test-key", transport=fake_transport) as interp:
        assert "python" in interp.supported_code_types()
        assert "bash" in interp.supported_code_types()
        out = interp.run("print('hello-camel')", "python")
        assert out == "hello-camel\n"
        # Status-aware wake on already-running VM must not call /wake
        interp.wake()
        assert sum(1 for _, p, _ in calls if p.endswith("/wake")) == 0
        interp.sleep()
        interp.wake()
        assert sum(1 for _, p, _ in calls if p.endswith("/wake")) == 1

    assert sum(1 for m, _, _ in calls if m == "DELETE") == 1


def test_unsupported_code_type_raises() -> None:
    interp = ChronoVMInterpreter(api_key="test-key", transport=lambda *_: {"ok": True})
    try:
        interp.run("1+1", "cobol")
    except InterpreterError:
        return
    raise AssertionError("Expected InterpreterError")
